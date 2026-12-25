//! NPCs: who may edit one, and what a client's answers make it run. Every
//! packet goes through the router, as the client of a player would send it.

use jolyne::valentine::types::{
    DataItemEntryPayload, EnumsInteractPacketPayloadAction,
    EnumsNpcDialoguePacketPayloadNpcDialogueActionType as Screen,
    EnumsNpcRequestPacketPayloadRequestType as Ask,
};
use jolyne::valentine::{InteractPacket, NpcDialoguePacket, actor_data_i_ds as ids};

use super::*;
use crate::entity::components::{Experience, Position, RuntimeId};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::npc::Npc;
use crate::entity::mob::npc::actions::{MAX_ACTIONS_BYTES, NpcActions};
use crate::entity::mob::npc::scenes::DialogueScenes;
use crate::entity::mob::{SpawnCause, spawn_mob};

/// One entry of an NPC's list: `mode` 0 is a button, 1 closing, 2 opening.
fn entry(mode: u8, command: &str) -> String {
    format!(
        r#"{{"button_name":"b","data":[{{"cmd_line":"{command}","cmd_ver":1}}],"mode":{mode},"text":"","type":1}}"#
    )
}

fn list(entries: &[String]) -> String {
    format!("[{}]", entries.join(","))
}

/// Two buttons, then what runs on opening and on closing. The levels a player
/// got say which of them ran, and how often.
fn actions() -> String {
    list(&[
        entry(0, "xp 10L @initiator"),
        entry(0, "op Mallory"),
        entry(2, "xp 1L @initiator"),
        entry(1, "xp 100L @initiator"),
    ])
}

fn spawn(server: &mut GameServer, identifier: &str, feet: DVec3) -> (Entity, u64) {
    let world = server.ecs.world_mut();
    let mob = spawn_mob(world, identifier, feet, 0.0, SpawnCause::Spawned).unwrap();
    crate::entity::definition::apply_pending_definitions(world);
    (mob, world.get::<RuntimeId>(mob).unwrap().0 as u64)
}

fn npc(server: &mut GameServer) -> (Entity, u64) {
    spawn(server, "minecraft:npc", DVec3::new(2.5, 16.0, 0.5))
}

fn ask(id: u64, request_type: Ask, text: &str, action_index: u8) -> NpcRequestPacket {
    NpcRequestPacket {
        npc_runtime_id: ActorRuntimeId {
            actor_runtime_id: id,
        },
        request_type,
        actions: text.into(),
        action_index,
        scene_name: "".into(),
    }
}

fn open(id: u64) -> InteractPacket {
    InteractPacket {
        action: EnumsInteractPacketPayloadAction::Npcopen,
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: id,
        },
        position: None,
    }
}

fn state_of(server: &GameServer, npc: Entity) -> Npc {
    server.ecs.world().get::<Npc>(npc).unwrap().clone()
}

/// Gives `npc` what an operator's client would.
fn write(server: &mut GameServer, npc: Entity, actions: &str) {
    let actions = actions.parse().unwrap();
    server.ecs.world_mut().get_mut::<Npc>(npc).unwrap().actions = actions;
}

/// The levels `player` got since the last look.
fn levels(server: &mut GameServer, player: &Client) -> i32 {
    let mut experience = server
        .ecs
        .world_mut()
        .get_mut::<Experience>(player.entity)
        .unwrap();
    std::mem::take(&mut experience.level)
}

fn screens(client: &mut Client) -> Vec<NpcDialoguePacket> {
    client
        .drain()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::NpcDialoguePacket(packet) => Some(packet),
            _ => None,
        })
        .collect()
}

/// Quiet ticks, in which a player's relay budget fills up.
fn rest(server: &mut GameServer) {
    for _ in 0..25 {
        server.tick();
    }
}

#[test]
fn an_answer_counts_once_and_only_for_an_open_dialogue() {
    let (mut server, _owner, mallory) = server();
    let (npc, id) = npc(&mut server);
    write(&mut server, npc, &actions());
    let parts = [
        Ask::Executeopeningcommands,
        Ask::Executeaction,
        Ask::Executeclosingcommands,
    ];
    for part in parts {
        mallory.send(&mut server, ask(id, part, "", 0));
    }
    server.tick();
    assert_eq!(levels(&mut server, &mallory), 0, "no dialogue is open");

    mallory.send(&mut server, open(id));
    for part in parts {
        for _ in 0..3 {
            mallory.send(&mut server, ask(id, part, "", 0));
        }
    }
    server.tick();
    assert_eq!(levels(&mut server, &mallory), 111, "each part once");
    for part in parts {
        mallory.send(&mut server, ask(id, part, "", 0));
    }
    server.tick();
    assert_eq!(levels(&mut server, &mallory), 0, "it is closed");
    rest(&mut server);

    // What is no button does not count as the answer.
    mallory.send(&mut server, open(id));
    for index in [2, 3, 4, 255] {
        mallory.send(&mut server, ask(id, Ask::Executeaction, "", index));
    }
    mallory.send(&mut server, ask(id, Ask::Executeaction, &actions(), 0));
    server.tick();
    assert_eq!(levels(&mut server, &mallory), 10);
}

/// The commands have the level `/dialogue` needs, whoever answers: no player's
/// rights are raised and none is the console's.
#[test]
fn an_npcs_commands_never_make_an_operator() {
    let (mut server, _owner, mallory) = server();
    let (npc, id) = npc(&mut server);
    write(&mut server, npc, &actions());
    mallory.send(&mut server, open(id));
    mallory.send(&mut server, ask(id, Ask::Executeaction, "", 1));
    server.tick();
    assert!(!is_operator(&server, &mallory));
    // The same command by the console works: it was the level, not the line.
    assert!(console(&mut server, "op Mallory").is_success());
    assert!(is_operator(&server, &mallory));
}

/// Spectators, the dead, whoever stands too far away and whoever was kicked
/// open nothing, and a dialogue open before does not outlive those rights.
#[test]
fn who_may_answer_is_asked_when_the_answer_arrives() {
    let (mut server, _owner, mallory) = server();
    let (npc, id) = npc(&mut server);
    write(&mut server, npc, &actions());
    let press = |server: &mut GameServer| {
        mallory.send(server, ask(id, Ask::Executeaction, "", 0));
        server.tick();
        levels(server, &mallory)
    };
    let place = |server: &mut GameServer, x: f64| {
        let mut player = server.ecs.world_mut().entity_mut(mallory.entity);
        player.insert(Position(DVec3::new(x, 17.62, 0.5)));
    };
    place(&mut server, -14.5);
    mallory.send(&mut server, open(id));
    assert_eq!(press(&mut server), 0, "out of reach");
    place(&mut server, 0.5);
    mallory.send(&mut server, open(id));
    assert_eq!(press(&mut server), 10);

    mallory.send(&mut server, open(id));
    server.tick();
    assert!(console(&mut server, "gamemode spectator Mallory").is_success());
    assert_eq!(press(&mut server), 0, "a spectator by now");
    assert!(console(&mut server, "gamemode survival Mallory").is_success());
    mallory.send(&mut server, open(id));
    server.tick();
    assert!(console(&mut server, "kick Mallory").is_success());
    assert_eq!(press(&mut server), 0, "kicked by now");
}

/// The NPC has to be near when the answer comes: within reach if the player
/// used it, in ticking range if a command opened it. Then it still counts.
#[test]
fn an_answer_from_far_away_does_not_count() {
    let (mut server, _owner, mallory) = server();
    let (npc, id) = npc(&mut server);
    write(&mut server, npc, &actions());
    let press_at = |server: &mut GameServer, x: f64| {
        let mut player = server.ecs.world_mut().entity_mut(mallory.entity);
        player.insert(Position(DVec3::new(x, 17.62, 0.5)));
        mallory.send(server, ask(id, Ask::Executeaction, "", 0));
        server.tick();
        levels(server, &mallory)
    };
    mallory.send(&mut server, open(id));
    server.tick();
    assert_eq!(press_at(&mut server, -14.5), 0, "out of reach");
    assert_eq!(press_at(&mut server, 0.5), 10);

    let line = "dialogue open @e[type=npc] Mallory";
    assert!(console(&mut server, line).is_success());
    assert_eq!(press_at(&mut server, 200.5), 0, "out of ticking range");
    assert_eq!(press_at(&mut server, -14.5), 10, "beyond reach, by command");

    assert!(console(&mut server, line).is_success());
    server.ecs.world_mut().despawn(npc);
    assert_eq!(press_at(&mut server, 0.5), 0, "it is gone");
}

/// Opening the dialogue again and again does not let a client press more than
/// one button in a tick.
#[test]
fn a_player_presses_one_button_a_tick() {
    let (mut server, _owner, mallory) = server();
    let (npc, id) = npc(&mut server);
    write(&mut server, npc, &actions());
    for _ in 0..5 {
        mallory.send(&mut server, open(id));
        for part in [
            Ask::Executeopeningcommands,
            Ask::Executeaction,
            Ask::Executeclosingcommands,
        ] {
            mallory.send(&mut server, ask(id, part, "", 0));
        }
    }
    server.tick();
    assert_eq!(levels(&mut server, &mallory), 111);
}

#[test]
fn only_an_operator_in_creative_beside_it_edits_an_npc() {
    let (mut server, owner, mallory) = server();
    let (npc, id) = npc(&mut server);
    let (cow, cow_id) = spawn(&mut server, "minecraft:cow", DVec3::new(2.5, 16.0, 1.5));
    let before = state_of(&server, npc);
    let edit = |server: &mut GameServer, client: &Client, id: u64| {
        let actions = actions();
        for (request, text, index) in [
            (Ask::Setname, "Guide", 0),
            (Ask::Setinteracttext, "Hello", 0),
            (Ask::Setskin, "", 7),
            (Ask::Setactions, actions.as_str(), 0),
        ] {
            client.send(server, ask(id, request, text, index));
        }
        server.tick();
    };
    for player in ["Mallory", "Owner"] {
        let mode = if player == "Mallory" {
            "creative"
        } else {
            "survival"
        };
        assert!(console(&mut server, &format!("gamemode {mode} {player}")).is_success());
    }
    edit(&mut server, &mallory, id);
    assert_eq!(state_of(&server, npc), before, "creative, but no operator");
    edit(&mut server, &owner, id);
    assert_eq!(state_of(&server, npc), before, "an operator in survival");
    assert!(console(&mut server, "gamemode creative Owner").is_success());
    let place = |server: &mut GameServer, x: f64| {
        let mut player = server.ecs.world_mut().entity_mut(owner.entity);
        player.insert(Position(DVec3::new(x, 17.62, 0.5)));
    };
    place(&mut server, -15.5);
    edit(&mut server, &owner, id);
    assert_eq!(state_of(&server, npc), before, "out of reach");
    place(&mut server, 0.5);
    rest(&mut server);
    edit(&mut server, &owner, cow_id);
    assert!(server.ecs.world().get::<Npc>(cow).is_none());

    edit(&mut server, &owner, id);
    let after = state_of(&server, npc);
    assert_eq!((&*after.name, &*after.text), ("Guide", "Hello"));
    assert_eq!(after.actions, actions().parse::<NpcActions>().unwrap());
    let metadata = server.ecs.world().get::<EntityMetadata>(npc).unwrap();
    let shown = |key| match metadata.get(key) {
        Some(DataItemEntryPayload::DataItemStringPayload(text)) => text.value.to_string(),
        Some(DataItemEntryPayload::DataItemIntPayload(int)) => int.value.to_string(),
        other => panic!("{other:?}"),
    };
    assert_eq!(shown(ids::NAME), "Guide");
    assert_eq!(shown(ids::NAME_RAW_TEXT), "Guide");
    assert_eq!(shown(ids::INTERACT_TEXT), "Hello");
    assert_eq!(shown(ids::VARIANT), "7");
    assert_eq!(shown(ids::ACTIONS), after.actions.to_string());

    // In the same tick as the kick, and after it.
    rest(&mut server);
    assert!(console(&mut server, "kick Owner").is_success());
    owner.send(&mut server, ask(id, Ask::Setname, "Hacked", 0));
    server.tick();
    assert_eq!(state_of(&server, npc), after, "kicked");
}

#[test]
fn an_npc_takes_nothing_too_long_or_unknown() {
    let (mut server, owner, _mallory) = server();
    let (npc, id) = npc(&mut server);
    assert!(console(&mut server, "gamemode creative Owner").is_success());
    let before = state_of(&server, npc);
    let buttons = |count: usize| list(&vec![entry(0, "say hi"); count]);
    let link =
        r#"[{"button_name":"b","data":null,"mode":0,"text":"https://example.com","type":0}]"#;
    let deep = "[".repeat(20_000);
    let refused: [(Ask, String, u8); 10] = [
        (Ask::Setname, String::new(), 0),
        (Ask::Setname, "x".repeat(257), 0),
        (Ask::Setinteracttext, "x".repeat(4097), 0),
        (Ask::Setskin, String::new(), 200),
        (Ask::Setactions, buttons(7), 0),
        (Ask::Setactions, list(&[entry(3, "say hi")]), 0),
        (Ask::Setactions, link.to_owned(), 0),
        (Ask::Setactions, "{".to_owned(), 0),
        (Ask::Setactions, deep, 0),
        (
            Ask::Setactions,
            format!("[{}]", " ".repeat(MAX_ACTIONS_BYTES)),
            0,
        ),
    ];
    for (request, text, index) in refused {
        owner.send(&mut server, ask(id, request, &text, index));
        server.tick();
        let what = format!("{request:?} of {} bytes", text.len());
        assert_eq!(state_of(&server, npc), before, "{what}");
    }
    owner.send(&mut server, ask(id, Ask::Setactions, &buttons(6), 0));
    server.tick();
    assert_ne!(state_of(&server, npc), before);
}

/// `/dialogue` with a behaviour pack's scenes: the screen the server sends, whose
/// answers it takes, and who sees which scene.
#[test]
fn dialogue_scenes_are_shown_and_answered() {
    let (mut server, mut owner, mut mallory) = server();
    let mut scenes = DialogueScenes::default();
    scenes
        .add(
            "shop.json",
            br#"{"format_version": "1.17", "minecraft:npc_dialogue": {"scenes": [
                {"scene_tag": "shop", "npc_name": "Trader", "text": "Buy?",
                 "on_open_commands": ["/xp 1L @initiator"],
                 "on_close_commands": ["/xp 100L @initiator"],
                 "buttons": [{"name": "Yes", "commands": ["/xp 10L @initiator"]}]},
                {"scene_tag": "shut", "text": {"rawtext": [{"text": "Closed"}]}}
            ]}}"#,
        )
        .unwrap();
    server.ecs.world_mut().insert_resource(scenes);
    let failure =
        |server: &mut GameServer, line: &str| console(server, line).messages[0].key.clone();
    let no_npc = failure(&mut server, "dialogue open @a[name=Owner] Mallory shop");
    assert_eq!(no_npc, "commands.dialogue.noNpcComponent");
    let (npc, id) = npc(&mut server);
    let unknown = failure(&mut server, "dialogue open @e[type=npc] Mallory nowhere");
    assert_eq!(unknown, "commands.dialogue.invalidScene");
    // The players see the actor first.
    server.tick();
    owner.drain();
    mallory.drain();

    let output = console(&mut server, "dialogue open @e[type=npc] Mallory shop");
    assert_eq!(output.messages[0].key, "commands.dialogue.success");
    assert_eq!(output.messages[0].params, ["Mallory"]);
    let shown = screens(&mut mallory);
    let [screen] = &shown[..] else {
        panic!("one screen expected: {shown:?}");
    };
    assert_eq!(screen.npc_id_raw_id, id);
    assert_eq!(screen.npc_dialogue_action_type, Screen::Open);
    let texts = [&screen.npc_name, &screen.dialogue, &screen.scene_name].map(ToString::to_string);
    assert_eq!(texts, ["Trader", "Buy?", "shop"]);
    assert!(screen.action_json.contains(r#""button_name":"Yes""#));
    assert!(screens(&mut owner).is_empty(), "nobody else");

    let answer = |part: Ask, scene: &str| NpcRequestPacket {
        scene_name: scene.into(),
        ..ask(id, part, "", 0)
    };
    owner.send(&mut server, answer(Ask::Executeaction, "shop"));
    mallory.send(&mut server, answer(Ask::Executeaction, "shut"));
    server.tick();
    assert_eq!(
        levels(&mut server, &owner),
        0,
        "it was not sent this screen"
    );
    assert_eq!(levels(&mut server, &mallory), 0, "nor her that scene");
    mallory.send(&mut server, answer(Ask::Executeopeningcommands, "shop"));
    mallory.send(&mut server, answer(Ask::Executeaction, "shop"));
    mallory.send(&mut server, answer(Ask::Executeaction, "shop"));
    mallory.send(&mut server, answer(Ask::Executeclosingcommands, "shop"));
    server.tick();
    assert_eq!(levels(&mut server, &mallory), 111);
    let closed = screens(&mut mallory);
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].npc_dialogue_action_type, Screen::Close);

    // A scene for one player, then one for everybody.
    let output = console(&mut server, "dialogue change @e[type=npc] shut Mallory");
    let key = &output.messages[0].key;
    assert_eq!(key, "commands.dialogue.changePerPlayerSuccess");
    for client in [&owner, &mallory] {
        client.send(&mut server, open(id));
    }
    server.tick();
    let seen = screens(&mut mallory);
    assert_eq!(seen.len(), 1);
    assert_eq!(&*seen[0].dialogue, r#"{"rawtext":[{"text":"Closed"}]}"#);
    assert!(
        screens(&mut owner).is_empty(),
        "its client draws the NPC's own"
    );
    let output = console(&mut server, "dialogue change @e[type=npc] shop");
    assert_eq!(output.messages[0].key, "commands.dialogue.changeSuccess");
    let state = state_of(&server, npc);
    assert_eq!((&*state.name, &*state.text), ("Trader", "Buy?"));

    spawn(&mut server, "minecraft:npc", DVec3::new(1.5, 16.0, 0.5));
    let two = failure(&mut server, "dialogue change @e[type=npc] shop");
    assert_eq!(two, "commands.dialogue.tooManyNPCs");
}
