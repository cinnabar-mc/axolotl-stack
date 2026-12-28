//! What a client may not do, tried the way a hostile one would: every test
//! routes packets of players who have no operator rights, or have lost them,
//! and looks at who may do what afterwards. The ways in and what closes each
//! one are listed in `docs/research/privilege-audit.md`.
//!
//! The server of these tests has everything open that a configuration can open
//! (`crate::protection`): no tier and no exception gives a right.

use bevy_ecs::prelude::*;
use bytes::BytesMut;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    ActorRuntimeId, ActorUniqueId, BlockPos, CommandBlockUpdatePacketPayloadBlockCommandData,
    CommandBlockUpdatePacketTarget, CommandOriginData, EnumsCommandPermissionLevel, EnumsGameType,
    EnumsNpcRequestPacketPayloadRequestType, EnumsPlayerActionType, EnumsPlayerPermissionLevel,
    EnumsRequestAbilityPacketPayloadType, EnumsStructureBlockType, EnumsTextPacketType, GameRule,
    GameRuleRuleValue, GameRulesChangedPacketData, SerializedAbilitiesData, StructureEditorData,
    TextPacketBody, TextPacketPayloadAuthorAndMessage,
    TextPacketPayloadAuthorAndMessageMessageType, TextPacketPayloadMessageOnly,
};
use jolyne::valentine::{
    BorrowedMcpePacket, CommandBlockUpdatePacket, CommandRequestPacket, GameRulesChangedPacket,
    McpePacket, McpePacketArgs, McpePacketData, NpcRequestPacket, PlayerActionPacket,
    RequestAbilityPacket, RequestPermissionsPacket, ScriptMessagePacket, SetDifficultyPacket,
    SetPlayerGameTypePacket, SettingsCommandPacket, StructureBlockUpdatePacket,
    SubClientLoginPacket, TextPacket, UpdateAbilitiesPacket, UpdateAdventureSettingsPacket,
    UpdatePlayerGameTypePacket,
};
use tokio::sync::mpsc::Receiver;
use unastar_data::commands::CommandPermission;

use super::client_packets::limits::RelayBudget;
use super::client_packets::permissions::{Access, MEMBER_ABILITIES, access_of, set_access};
use super::plugins::queue_actions;
use super::test_support::tick_until_loaded;
use super::{GameServer, PlayerSpawnData, ServerConfig};
use crate::command::exec::{FunctionRegistry, PermissionLevel, StopRequested, give_level};
use crate::command::parser::parse;
use crate::command::parser::tests::every_overload;
use crate::command::{CommandOutput, CommandSchema, CommandSource, Operator, execute};
use crate::ecs::events::PluginAction;
use crate::entity::components::{GameMode, Player, RuntimeId};
use crate::entity::mob::MobKind;
use crate::entity::player_life::Dead;
use crate::world::rules::{Difficulty, GameRules};

mod house;
mod npc;

/// The account the config lists as operator.
const OWNER: Option<&str> = Some("2535400000000001");
/// An account nobody gave anything.
const MALLORY: Option<&str> = Some("2535400000000002");

const OWNER_SESSION: u64 = 1;
const MALLORY_SESSION: u64 = 2;

struct Client {
    entity: Entity,
    session: u64,
    rx: Receiver<McpePacket>,
}

fn join(server: &mut GameServer, session: u64, name: &str, xuid: Option<&str>) -> Client {
    let (outbound_tx, rx) = tokio::sync::mpsc::channel(1 << 16);
    let entity = server
        .spawn_player(PlayerSpawnData {
            session_id: session,
            display_name: name.into(),
            xuid: xuid.map(str::to_owned),
            uuid: Some(format!("00000000-0000-0000-0000-{session:012}")),
            runtime_id: session as i64,
            position: DVec3::new(0.5, 17.62, 0.5),
            outbound_tx,
            saved_data: None,
            chunk_radius: 2,
        })
        .expect("a fresh player spawns");
    Client {
        entity,
        session,
        rx,
    }
}

/// A server with its operator and a player without rights, both online on
/// the loaded platform.
fn server() -> (GameServer, Client, Client) {
    server_with(ServerConfig::default())
}

fn server_with(config: ServerConfig) -> (GameServer, Client, Client) {
    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        operators: OWNER.map(str::to_owned).into_iter().collect(),
        protection: crate::protection::Protection::loosest(),
        ..config
    });
    let mut owner = join(&mut server, OWNER_SESSION, "Owner", OWNER);
    let mut mallory = join(&mut server, MALLORY_SESSION, "Mallory", MALLORY);
    tick_until_loaded(&mut server, &[IVec3::new(0, 15, 0)], GameServer::tick);
    // The mobs are the tests' own.
    assert!(console(&mut server, "gamerule domobspawning false").is_success());
    owner.drain();
    mallory.drain();
    (server, owner, mallory)
}

impl Client {
    fn drain(&mut self) -> Vec<McpePacketData> {
        std::iter::from_fn(|| self.rx.try_recv().ok().map(|packet| packet.data)).collect()
    }

    /// Routes a packet of this client as the network task does: encoded,
    /// then decoded borrowed.
    fn send(&self, server: &mut GameServer, packet: impl Into<McpePacket>) {
        let packet: McpePacket = packet.into();
        let mut buf = BytesMut::new();
        packet.data.encode_inner(&mut buf, 0, 0).unwrap();
        let borrowed = BorrowedMcpePacket::decode_inner(&mut buf.freeze()).unwrap();
        server.route_packet(self.session, McpePacketArgs, borrowed);
    }

    fn command(&self, server: &mut GameServer, line: &str) {
        self.send(server, request(line));
    }

    /// The messages of each command answer since the last look.
    fn answers(&mut self) -> Vec<Vec<(String, Vec<String>)>> {
        self.drain()
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::CommandOutputPacket(answer) => Some(
                    answer
                        .output
                        .output_messages
                        .iter()
                        .map(|m| {
                            (
                                m.message_id.to_string(),
                                m.parameters.iter().map(ToString::to_string).collect(),
                            )
                        })
                        .collect(),
                ),
                _ => None,
            })
            .collect()
    }
}

fn request(line: &str) -> CommandRequestPacket {
    CommandRequestPacket {
        command: line.into(),
        ..Default::default()
    }
}

/// BDS's answer to a command above the player's level.
fn refused(command: &str) -> (String, Vec<String>) {
    (
        "commands.generic.error.permissions".into(),
        vec![command.into()],
    )
}

fn console(server: &mut GameServer, line: &str) -> CommandOutput {
    execute(server.ecs.world_mut(), CommandSource::server(), line)
}

fn is_operator(server: &GameServer, player: &Client) -> bool {
    server.ecs.world().get::<Operator>(player.entity).is_some()
}

/// Everything operator rights could have changed.
#[derive(Debug, PartialEq)]
struct State {
    players: Vec<(Entity, Access, GameMode)>,
    difficulty: Difficulty,
    rules: GameRules,
    mobs: usize,
    stopping: bool,
}

fn state(server: &mut GameServer) -> State {
    let world = server.ecs.world_mut();
    let mut players: Vec<Entity> = world
        .query_filtered::<Entity, With<Player>>()
        .iter(world)
        .collect();
    players.sort();
    State {
        players: players
            .into_iter()
            .map(|player| {
                (
                    player,
                    access_of(world, player),
                    world.get::<GameMode>(player).copied().unwrap(),
                )
            })
            .collect(),
        difficulty: *world.resource::<Difficulty>(),
        rules: world.resource::<GameRules>().clone(),
        mobs: world.query::<&MobKind>().iter(world).count(),
        stopping: world.contains_resource::<StopRequested>(),
    }
}

/// The levels a player without operator rights can have.
fn powerless() -> [Access; 3] {
    [
        PermissionLevel::Member.into(),
        PermissionLevel::Visitor.into(),
        Access::custom(MEMBER_ABILITIES),
    ]
}

/// Every permission request a client can make, of every sender without
/// operator level, about itself, the operator and nobody: none changes
/// anybody. A custom player who may run operator commands is one of them.
#[test]
fn no_permission_request_of_a_player_changes_anybody() {
    let (mut server, _owner, mallory) = server();
    let senders = powerless()
        .into_iter()
        .chain([Access::custom(u32::from(u16::MAX))]);
    for access in senders {
        set_access(server.ecs.world_mut(), mallory.entity, access);
        let before = state(&mut server);
        for target in [MALLORY_SESSION as i64, OWNER_SESSION as i64, 77, 0, -1] {
            for level in -1..=5 {
                for flags in [0, 0x40, 0x80, 0xFF, u16::MAX] {
                    // Every request is read, none dropped for coming too fast.
                    server
                        .ecs
                        .world_mut()
                        .entity_mut(mallory.entity)
                        .remove::<RelayBudget>();
                    mallory.send(
                        &mut server,
                        RequestPermissionsPacket {
                            target_player_ids_raw_id: target,
                            player_permission_level: level,
                            custom_permission_flags: flags,
                        },
                    );
                }
            }
        }
        server.tick();
        assert_eq!(state(&mut server), before, "sent with {access:?}");
    }
}

/// An operator's client makes no other operator either, in any of its
/// sessions: `/op` is the console's.
#[test]
fn an_operators_client_makes_no_operator() {
    let (mut server, owner, mallory) = server();
    let second = join(&mut server, 3, "Owner", OWNER);
    for target in [OWNER_SESSION, second.session, MALLORY_SESSION] {
        for level in -1..=5 {
            for flags in [0, 0x40, 0x80, 0xFF, u16::MAX] {
                server
                    .ecs
                    .world_mut()
                    .entity_mut(owner.entity)
                    .remove::<RelayBudget>();
                owner.send(
                    &mut server,
                    RequestPermissionsPacket {
                        target_player_ids_raw_id: target as i64,
                        player_permission_level: level,
                        custom_permission_flags: flags,
                    },
                );
                assert!(!is_operator(&server, &mallory), "{level} {flags:#x}");
                assert!(is_operator(&server, &owner) && is_operator(&server, &second));
            }
        }
    }
}

/// The runtime id of an NPC next to the players, for the packets only an NPC
/// answers.
fn npc(server: &mut GameServer) -> u64 {
    assert!(console(server, "summon npc 2 16 1").is_success());
    let world = server.ecs.world_mut();
    let mut mobs = world.query_filtered::<&RuntimeId, With<MobKind>>();
    mobs.single(world).expect("the NPC is the only mob").0 as u64
}

/// Packets that carry a command, a permission or a rule, most of which a
/// server only sends: from a client they change nothing.
#[test]
fn packets_that_claim_rights_change_nothing() {
    const OP: &str = "op Mallory";
    const NPC_ACTIONS: &str = r#"[{"button_name":"","data":[{"cmd_line":"op Mallory","cmd_ver":1}],"mode":0,"text":"op Mallory","type":1}]"#;
    let (mut server, _owner, mut mallory) = server();
    let block = BlockPos { x: 1, y: 15, z: 1 };
    let structure_block = BlockPos { x: 2, y: 15, z: 1 };
    for line in [
        "setblock 1 15 1 command_block",
        "setblock 2 15 1 structure_block",
    ] {
        assert!(console(&mut server, line).is_success(), "{line}");
    }
    let npc_runtime_id = ActorRuntimeId {
        actor_runtime_id: npc(&mut server),
    };
    // What an NPC's button does: first stored, then pressed.
    let npc_request = |request_type| -> McpePacket {
        NpcRequestPacket {
            npc_runtime_id: npc_runtime_id.clone(),
            request_type,
            actions: NPC_ACTIONS.into(),
            ..Default::default()
        }
        .into()
    };
    let packets = || -> Vec<McpePacket> {
        vec![
            SettingsCommandPacket {
                command: "gamerule pvp false".into(),
                suppress_output: true,
            }
            .into(),
            CommandBlockUpdatePacket {
                target: CommandBlockUpdatePacketTarget::BlockCommandData(
                    CommandBlockUpdatePacketPayloadBlockCommandData {
                        block_position: block.clone(),
                        // Repeating, and always active.
                        command_block_mode: 1,
                        redstone_mode: false,
                        is_conditional: false,
                    },
                ),
                command: OP.into(),
                execute_on_first_tick: true,
                ..Default::default()
            }
            .into(),
            npc_request(EnumsNpcRequestPacketPayloadRequestType::SetActions),
            npc_request(EnumsNpcRequestPacketPayloadRequestType::ExecuteAction),
            StructureBlockUpdatePacket {
                block_position: structure_block.clone(),
                structure_data: StructureEditorData {
                    structure_name: jolyne::valentine::types::BedrockSafetyRedactableString {
                        unredacted: "mystructure:lend".into(),
                        redacted: None,
                    },
                    structure_block_type: EnumsStructureBlockType::Save,
                    ..Default::default()
                },
                trigger: true,
                ..Default::default()
            }
            .into(),
            ScriptMessagePacket {
                message_id: "server:command".into(),
                message_value: OP.as_bytes().into(),
            }
            .into(),
            SubClientLoginPacket::default().into(),
            UpdateAbilitiesPacket {
                data: SerializedAbilitiesData {
                    target_player_raw_id: MALLORY_SESSION as i64,
                    player_permissions: EnumsPlayerPermissionLevel::Operator,
                    command_permissions: EnumsCommandPermissionLevel::GameDirectors,
                    ..Default::default()
                },
            }
            .into(),
            UpdateAdventureSettingsPacket::default().into(),
            GameRulesChangedPacket {
                rule_data: GameRulesChangedPacketData {
                    rules_list: vec![GameRule {
                        rule_name: "pvp".into(),
                        rule_can_be_modified: true,
                        rule_value: GameRuleRuleValue::Bool(false),
                    }],
                },
            }
            .into(),
            UpdatePlayerGameTypePacket {
                player_game_type: EnumsGameType::Creative,
                targetplayer: ActorUniqueId {
                    actor_unique_id: MALLORY_SESSION as i64,
                },
                ..Default::default()
            }
            .into(),
            SetPlayerGameTypePacket {
                player_game_type: EnumsGameType::Creative,
            }
            .into(),
            SetDifficultyPacket { difficulty: 3 }.into(),
        ]
    };
    for access in powerless() {
        set_access(server.ecs.world_mut(), mallory.entity, access);
        let before = state(&mut server);
        for packet in packets() {
            let sent = format!("{:?}", packet.data);
            mallory.send(&mut server, packet);
            server.tick();
            server.tick();
            assert_eq!(state(&mut server), before, "{access:?} sent {sent}");
        }
        for ability in 0..32 {
            mallory.send(
                &mut server,
                RequestAbilityPacket {
                    ability,
                    value_type: EnumsRequestAbilityPacketPayloadType::Bool,
                    bool: true,
                    float: 1.0,
                },
            );
            server.tick();
            assert_eq!(state(&mut server), before, "{access:?} asked for {ability}");
        }
        assert!(mallory.answers().is_empty(), "no command ran");
    }
}

/// A request runs as the session it came from: the origin it names, the
/// player id in it and the internal flag give nothing.
#[test]
fn a_command_request_runs_with_its_senders_rights() {
    let (mut server, _owner, mut mallory) = server();
    let before = state(&mut server);
    for origin in ["player", "dedicatedserver", "commandblock", "script", ""] {
        for player_id in [OWNER_SESSION as i64, 0, -1] {
            for is_internal in [false, true] {
                for (command, line) in [("op", "/op Mallory"), ("summon", "/summon cow")] {
                    mallory.send(
                        &mut server,
                        CommandRequestPacket {
                            command: line.into(),
                            origin: CommandOriginData {
                                type_: origin.into(),
                                player_id,
                                ..Default::default()
                            },
                            is_internal,
                            version: "latest".into(),
                        },
                    );
                    server.tick();
                    let expected = if is_internal {
                        vec![]
                    } else {
                        vec![vec![refused(command)]]
                    };
                    assert_eq!(mallory.answers(), expected, "{origin} {player_id} {line}");
                }
            }
        }
    }
    assert_eq!(state(&mut server), before);
}

/// Every overload of every command above `any`, by its name and by its
/// aliases, is refused to a member, a visitor and a custom player.
#[test]
fn players_run_no_overload_above_their_level() {
    let (mut server, _owner, mut mallory) = server();
    let schema = CommandSchema::vanilla();
    for access in powerless() {
        set_access(server.ecs.world_mut(), mallory.entity, access);
        let before = state(&mut server);
        let mut lines = Vec::new();
        for line in every_overload(&schema) {
            let command = line.command;
            if command.permission == CommandPermission::Any {
                continue;
            }
            let arguments = &line.text[command.name.len()..];
            for name in std::iter::once(command.name.as_str()).chain(schema.names(command)) {
                lines.push((command.name.as_str(), format!("/{name}{arguments}")));
            }
        }
        for (_, line) in &lines {
            mallory.command(&mut server, line);
        }
        server.tick();
        let answers = mallory.answers();
        assert_eq!(answers.len(), lines.len());
        for ((command, line), answer) in lines.iter().zip(answers) {
            let selects = parse(&schema, &line[1..]).is_ok_and(|args| args.selects());
            let expected = if selects {
                ("commands.generic.permission.selector".into(), vec![])
            } else {
                refused(command)
            };
            assert_eq!(answer, [expected], "{access:?} typed {line}");
        }
        assert_eq!(state(&mut server), before);
    }
}

/// An operator reaches no command above its own level by running it as
/// somebody else, through `/execute` or from a function.
#[test]
fn operators_borrow_no_rights_above_their_own() {
    let (mut server, mut owner, _mallory) = server();
    let schema = CommandSchema::vanilla();
    let before = state(&mut server);
    let mut lines = Vec::new();
    for line in every_overload(&schema) {
        if line.command.permission <= CommandPermission::GameDirectors {
            continue;
        }
        let name = line.command.name.as_str();
        lines.push((name, line.text.clone()));
        lines.push((name, format!("execute run {}", line.text)));
        lines.push((name, format!("execute as Mallory at @s run {}", line.text)));
    }
    for (_, line) in &lines {
        owner.command(&mut server, line);
    }
    server.tick();
    let answers = owner.answers();
    assert_eq!(answers.len(), lines.len());
    for ((command, line), answer) in lines.iter().zip(answers) {
        assert_eq!(answer[0], refused(command), "{line}");
    }
    assert_eq!(state(&mut server), before);

    let mut functions = FunctionRegistry::default();
    functions.insert(
        "lend",
        "op Mallory\npermission set Mallory operator\nexecute as @a run op Mallory\nstop\n",
    );
    server.ecs.world_mut().insert_resource(functions);
    owner.command(&mut server, "/function lend");
    server.tick();
    assert_eq!(owner.answers()[0][0].0, "commands.function.success");
    assert_eq!(state(&mut server), before);
}

/// The operator queues a function with `line`, `meanwhile` happens, and the
/// function comes due. The difficulty then (the function sets it to hard,
/// which takes an operator) and whether Mallory is an operator (the
/// function's `/op`, which takes the console).
fn scheduled(line: &str, meanwhile: impl FnOnce(&mut GameServer, &Client)) -> (Difficulty, bool) {
    let (mut server, mut owner, mallory) = server();
    let mut functions = FunctionRegistry::default();
    functions.insert("lend", "op Mallory\ndifficulty hard\n");
    server.ecs.world_mut().insert_resource(functions);
    assert!(console(&mut server, "summon cow 2 16 2").is_success());
    owner.command(&mut server, line);
    server.tick();
    assert_eq!(
        owner.answers()[0][0].0,
        "commands.schedule.delay.functionQueued"
    );
    meanwhile(&mut server, &owner);
    for _ in 0..10 {
        server.tick();
    }
    let difficulty = *server.ecs.world().resource::<Difficulty>();
    (difficulty, is_operator(&server, &mallory))
}

/// A scheduled function has the rights its operator has when it runs: none
/// after a `/deop`, a kick or once the operator left, and never the
/// console's.
#[test]
fn a_scheduled_function_keeps_no_rights_its_operator_lost() {
    const AS_OWNER: &str = "/schedule delay add lend 5";
    const AS_COW: &str = "/execute as @e[type=cow] run schedule delay add lend 5";
    let easy = (Difficulty::Easy, false);
    let hard = (Difficulty::Hard, false);
    let deop = |server: &mut GameServer, _: &Client| {
        assert!(console(server, "deop Owner").is_success());
    };
    // Kicked and not yet gone: the connection closes after a tick or more.
    let kick = |server: &mut GameServer, _: &Client| {
        assert!(console(server, "kick Owner bye").is_success());
    };
    let leave = |server: &mut GameServer, owner: &Client| server.despawn_player(owner.session);
    let cow_goes = |server: &mut GameServer, _: &Client| {
        let world = server.ecs.world_mut();
        let cow = world
            .query_filtered::<Entity, With<MobKind>>()
            .iter(world)
            .next()
            .expect("the cow");
        world.despawn(cow);
    };
    for line in [AS_OWNER, AS_COW] {
        assert_eq!(scheduled(line, |_, _| ()), hard, "{line}");
        assert_eq!(scheduled(line, deop), easy, "{line}, then /deop");
        assert_eq!(scheduled(line, kick), easy, "{line}, then a kick");
        assert_eq!(
            scheduled(line, leave),
            easy,
            "{line}, then the operator leaves"
        );
    }
    assert_eq!(
        scheduled(AS_COW, cow_goes),
        hard,
        "without its actor it still has the operator's rights only"
    );
}

/// A request that waits for its tick runs with the rights of that tick,
/// whether it runs ahead of the player's inputs or after them.
#[test]
fn a_queued_command_loses_the_rights_its_sender_lost() {
    let (mut server, mut owner, _mallory) = server();
    for after_an_input in [false, true] {
        give_level(
            server.ecs.world_mut(),
            owner.entity,
            PermissionLevel::Operator,
        );
        if after_an_input {
            // Means nothing for a living player.
            owner.send(
                &mut server,
                PlayerActionPacket {
                    action: EnumsPlayerActionType::Respawn,
                    ..Default::default()
                },
            );
        }
        owner.command(&mut server, "/difficulty hard");
        assert!(console(&mut server, "deop Owner").is_success());
        server.tick();
        assert_eq!(owner.answers(), [[refused("difficulty")]]);
    }
    assert_eq!(
        *server.ecs.world().resource::<Difficulty>(),
        Difficulty::Easy
    );
}

/// A kicked player is gone: what it had queued does not run, and nothing it
/// still sends until its connection closes counts, commands or not.
#[test]
fn a_kicked_operator_runs_nothing_more() {
    let (mut server, mut owner, _mallory) = server();
    let before = state(&mut server);
    owner.command(&mut server, "/difficulty hard");
    assert!(console(&mut server, "kick Owner bye").is_success());
    server.tick();
    owner.command(&mut server, "/difficulty hard");
    owner.send(&mut server, SetDifficultyPacket { difficulty: 3 });
    owner.send(
        &mut server,
        SetPlayerGameTypePacket {
            player_game_type: EnumsGameType::Creative,
        },
    );
    owner.send(
        &mut server,
        RequestPermissionsPacket {
            target_player_ids_raw_id: MALLORY_SESSION as i64,
            player_permission_level: 0,
            custom_permission_flags: 0,
        },
    );
    server.tick();
    assert!(owner.answers().is_empty());
    assert_eq!(state(&mut server), before);
}

/// A plugin's kick is a kick from the moment the plugin asks for it, although
/// the server works off what plugins ask for after the tick's commands.
#[test]
fn an_operator_a_plugin_kicks_runs_nothing_more() {
    let (mut server, mut owner, _mallory) = server();
    let before = state(&mut server);
    owner.command(&mut server, "/difficulty hard");
    let kick = PluginAction::Kick {
        entity: owner.entity,
        reason: "bye".into(),
    };
    queue_actions(server.ecs.world_mut(), vec![kick]);
    owner.send(&mut server, SetDifficultyPacket { difficulty: 3 });
    server.tick();
    let sent = owner.drain();
    let count = |is: fn(&McpePacketData) -> bool| sent.iter().filter(|p| is(p)).count();
    let answers = count(|p| matches!(p, McpePacketData::CommandOutputPacket(_)));
    let goodbyes = count(|p| matches!(p, McpePacketData::DisconnectPacket(_)));
    assert_eq!((answers, goodbyes), (0, 1));
    assert_eq!(state(&mut server), before);
}

/// The level is there before the first packet: a member's command in the
/// tick it joins is refused, and a visitor comes back a visitor.
#[test]
fn a_joining_player_has_its_level_before_its_first_packet() {
    let (mut server, _owner, _mallory) = server();
    let mut late = join(&mut server, 5, "Owner", Some("2535400000000005"));
    late.command(&mut server, "/difficulty hard");
    server.tick();
    assert_eq!(late.answers(), [[refused("difficulty")]]);

    give_level(
        server.ecs.world_mut(),
        late.entity,
        PermissionLevel::Visitor,
    );
    server.despawn_player(late.session);
    let back = join(&mut server, 6, "Renamed", Some("2535400000000005"));
    assert_eq!(
        access_of(server.ecs.world(), back.entity),
        Access::from(PermissionLevel::Visitor)
    );

    let mut other = join(&mut server, 7, "Owner", OWNER);
    other.command(&mut server, "/difficulty hard");
    server.tick();
    assert_eq!(other.answers()[0][0].0, "commands.difficulty.success");
}

/// Dying and respawning give nobody a right, and none back that was taken
/// while the player was dead.
#[test]
fn respawning_changes_no_rights() {
    let (mut server, owner, mallory) = server();
    for name in ["Owner", "Mallory"] {
        assert!(console(&mut server, &format!("kill {name}")).is_success());
    }
    assert!(console(&mut server, "deop Owner").is_success());
    for player in [&owner, &mallory] {
        assert!(server.ecs.world().get::<Dead>(player.entity).is_some());
        player.send(
            &mut server,
            PlayerActionPacket {
                player_runtime_id: ActorRuntimeId {
                    actor_runtime_id: player.session,
                },
                action: EnumsPlayerActionType::Respawn,
                ..Default::default()
            },
        );
    }
    server.tick();
    server.tick();
    for player in [&owner, &mallory] {
        assert!(server.ecs.world().get::<Dead>(player.entity).is_none());
        assert!(!is_operator(&server, player));
    }
}

/// Text is text: a command line in a chat packet of any kind does not run,
/// not even an operator's.
#[test]
fn chat_is_never_a_command() {
    let (mut server, mut owner, mut mallory) = server();
    let before = state(&mut server);
    let bodies = [
        TextPacketBody::AuthorAndMessage(TextPacketPayloadAuthorAndMessage {
            message_type: TextPacketPayloadAuthorAndMessageMessageType::Chat,
            player_name: "Owner".into(),
            message: "/difficulty hard".into(),
        }),
        TextPacketBody::MessageOnly(TextPacketPayloadMessageOnly {
            message_type: EnumsTextPacketType::Raw,
            message: "/difficulty hard".into(),
        }),
    ];
    for body in bodies {
        for client in [&mut owner, &mut mallory] {
            client.send(
                &mut server,
                TextPacket {
                    body: body.clone(),
                    ..Default::default()
                },
            );
            server.tick();
            assert!(client.answers().is_empty());
        }
    }
    assert_eq!(state(&mut server), before);
}

/// The creative inventory, which every creative player may take from, has no
/// item that carries or runs commands.
#[test]
fn the_creative_inventory_has_nothing_that_runs_commands() {
    const OPERATOR_ITEMS: [&str; 6] = [
        "minecraft:chain_command_block",
        "minecraft:command_block",
        "minecraft:command_block_minecart",
        "minecraft:jigsaw",
        "minecraft:repeating_command_block",
        "minecraft:structure_block",
    ];
    let inventory = unastar_data::creative::CreativeInventoryData::load();
    let mut items = 0;
    for (tab, groups) in inventory.all_groups_ordered() {
        for item in groups.iter().flat_map(|group| group.items) {
            items += 1;
            assert!(
                !OPERATOR_ITEMS.contains(&item.name),
                "{} in {tab}",
                item.name
            );
        }
    }
    assert!(items > 1000, "{items}");
}
