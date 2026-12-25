//! What an owner forbids holds whatever a client sends: cheats and chat.

use jolyne::valentine::SetDefaultGameTypePacket;
use jolyne::valentine::types::SetDefaultGameTypePacketDefaultGameType;

use super::*;
use crate::command::exec::default_game_mode;
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::server::house_rules::{ChatRestriction, HouseRules};

fn server_of(house: HouseRules) -> (GameServer, Client, Client) {
    server_with(ServerConfig {
        house,
        ..ServerConfig::default()
    })
}

fn answer(server: &mut GameServer, client: &mut Client, line: &str) -> String {
    client.drain();
    client.command(server, line);
    server.tick();
    let answers = client.answers();
    assert_eq!(answers.len(), 1, "{line}: {answers:?}");
    answers[0][0].0.clone()
}

fn say(server: &mut GameServer, client: &Client) {
    client.send(
        server,
        TextPacket {
            body: TextPacketBody::AuthorAndMessage(TextPacketPayloadAuthorAndMessage {
                message_type: TextPacketPayloadAuthorAndMessageMessageType::Chat,
                player_name: "Owner".into(),
                message: "hello there".into(),
            }),
            ..Default::default()
        },
    );
    server.tick();
}

/// How often "hello there" went on to the plugins since the last look: they come before
/// everybody else, and what gets to them is delivered.
fn chats(server: &mut GameServer) -> usize {
    let mut events = server.ecs.world_mut().resource_mut::<EventBuffer>();
    let events = events.drain();
    let said = events.iter().filter(|event| {
        matches!(event, ServerEvent::PlayerChat { message, .. } if message == "hello there")
    });
    said.count()
}

/// How many texts with `part` in them the client got since the last look.
fn texts(client: &mut Client, part: &str) -> usize {
    let packets = client.drain();
    let texts = packets.iter().filter_map(|packet| match packet {
        McpePacketData::TextPacket(text) => Some(format!("{:?}", text.body)),
        _ => None,
    });
    texts.filter(|text| text.contains(part)).count()
}

/// The three packets of the settings screen, each with something new.
fn set_by_screen(server: &mut GameServer, client: &Client) {
    client.send(server, SetDifficultyPacket { difficulty: 0 });
    client.send(
        server,
        SetPlayerGameTypePacket {
            player_game_type: EnumsGameType::Creative,
        },
    );
    client.send(
        server,
        SetDefaultGameTypePacket {
            default_game_type: SetDefaultGameTypePacketDefaultGameType::Adventure,
        },
    );
    server.tick();
}

/// Without cheats an operator keeps the commands BDS marks as none, and the
/// console everything; `/changesetting` turns them on at once.
#[test]
fn without_cheats_only_the_console_cheats() {
    let (mut server, mut owner, mut mallory) = server_of(HouseRules {
        allow_cheats: false,
        ..Default::default()
    });
    const DISABLED: &str = "commands.generic.disabled";
    let before = state(&mut server);
    for line in ["difficulty hard", "gamemode creative", "summon pig"] {
        assert_eq!(answer(&mut server, &mut owner, line), DISABLED, "{line}");
    }
    assert_eq!(state(&mut server), before);
    // The settings screen is no way around it.
    set_by_screen(&mut server, &owner);
    assert_eq!(state(&mut server), before);
    assert_eq!(default_game_mode(server.ecs.world()), GameMode::Survival);
    assert_ne!(answer(&mut server, &mut owner, "list"), DISABLED);
    // As on BDS who may not use the command at all is told that too.
    let error = answer(&mut server, &mut mallory, "difficulty hard");
    assert_eq!(error, DISABLED);
    assert!(console(&mut server, "difficulty hard").is_success());

    assert!(console(&mut server, "changesetting allow-cheats true").is_success());
    assert_ne!(answer(&mut server, &mut owner, "difficulty easy"), DISABLED);
    assert_eq!(state(&mut server).difficulty, Difficulty::Easy);
    set_by_screen(&mut server, &owner);
    let after = state(&mut server);
    assert_eq!(after.difficulty, Difficulty::Peaceful);
    assert!(after.players.contains(&(
        owner.entity,
        access_of(server.ecs.world(), owner.entity),
        GameMode::Creative
    )));
    assert_eq!(default_game_mode(server.ecs.world()), GameMode::Adventure);
    let error = answer(&mut server, &mut mallory, "difficulty hard");
    assert_eq!(error, "commands.generic.error.permissions");
}

/// A changed difficulty holds in the running world.
#[test]
fn a_changed_difficulty_is_the_worlds() {
    let (mut server, _owner, _mallory) = server();
    for (name, difficulty) in [
        ("peaceful", Difficulty::Peaceful),
        ("hard", Difficulty::Hard),
    ] {
        let line = format!("changesetting difficulty {name}");
        assert!(console(&mut server, &line).is_success());
        assert_eq!(state(&mut server).difficulty, difficulty);
    }
}

#[test]
fn restricted_chat_reaches_nobody() {
    for restriction in [ChatRestriction::Dropped, ChatRestriction::Disabled] {
        let (mut server, mut owner, mut mallory) = server_of(HouseRules {
            chat_restriction: restriction,
            ..Default::default()
        });
        chats(&mut server);
        mallory.drain();
        say(&mut server, &mallory);
        assert_eq!(chats(&mut server), 0, "{restriction:?}");
        // Nobody is told.
        assert_eq!(texts(&mut mallory, ""), 0, "{restriction:?}");
        // Nor by a command that shows a text.
        for line in ["me waves", "tell Owner psst", "w Owner psst"] {
            let error = answer(&mut server, &mut mallory, line);
            assert_eq!(error, "permissions.chatmute", "{line}");
        }
        let read = owner.drain();
        let read = read
            .iter()
            .filter(|p| matches!(p, McpePacketData::TextPacket(_)));
        assert_eq!(read.count(), 0);
        mallory.drain();
        say(&mut server, &owner);
        assert_eq!(chats(&mut server), 0, "{restriction:?}");
        assert_eq!(
            answer(&mut server, &mut owner, "say hello"),
            "permissions.chatmute"
        );
        let error = answer(&mut server, &mut mallory, "say hello");
        assert_eq!(error, "commands.generic.error.permissions");
        // The console speaks to everybody.
        mallory.drain();
        // It answers nothing, as on BDS.
        let answer = console(&mut server, "say closing soon");
        assert_eq!(answer, CommandOutput::default());
        server.tick();
        assert_eq!(texts(&mut mallory, "closing soon"), 1);
    }
}

/// `/execute … run` takes the same way as a typed line: an operator whose chat is
/// restricted says nothing through it, and no command it may not use runs.
#[test]
fn execute_runs_nothing_that_is_refused_by_itself() {
    let (mut server, mut owner, mut mallory) = server_of(HouseRules {
        chat_restriction: ChatRestriction::Dropped,
        ..Default::default()
    });
    let before = state(&mut server);
    for line in [
        "execute run say psst",
        "execute as Mallory run me waves",
        "execute run execute run tell Mallory psst",
        "execute as @a run op Mallory",
        "execute run execute as @a run changesetting allow-cheats false",
    ] {
        mallory.drain();
        owner.drain();
        owner.command(&mut server, line);
        server.tick();
        let refusals = owner.answers();
        let text = format!("{refusals:?}");
        assert!(
            text.contains("permissions.chatmute")
                || text.contains("commands.generic.error.permissions"),
            "{line}: {text}"
        );
        assert_eq!(texts(&mut mallory, ""), 0, "{line}");
    }
    assert_eq!(state(&mut server), before);
    assert!(crate::server::house_rules::cheats_allowed(
        server.ecs.world()
    ));
    mallory.drain();
    let answer = console(&mut server, "execute as @a run say hello");
    assert_eq!(answer, CommandOutput::default());
    // Once for each of the two.
    assert_eq!(texts(&mut mallory, "hello"), 2);
}

#[test]
fn free_chat_reaches_everybody() {
    let (mut server, _owner, mut mallory) = server();
    chats(&mut server);
    say(&mut server, &mallory);
    assert_eq!(chats(&mut server), 1);
    assert_eq!(texts(&mut mallory, "permissions.chatmute"), 0);
}

/// What an operator and a member were answered on BDS 1.26.51 without cheats and
/// with restricted chat (`unastar-data/data/measured/packs.json`).
#[test]
fn refusals_are_those_of_bds() {
    let text = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/packs.json"
    ));
    let table: serde_json::Value = serde_json::from_str(text).unwrap();
    let mut wrong = Vec::new();
    for (session, players) in table["commands"].as_object().unwrap() {
        let house = match session.as_str() {
            "nocheats" => HouseRules {
                allow_cheats: false,
                ..Default::default()
            },
            "chat-dropped" => HouseRules {
                chat_restriction: ChatRestriction::Dropped,
                ..Default::default()
            },
            _ => HouseRules {
                chat_restriction: ChatRestriction::Disabled,
                ..Default::default()
            },
        };
        let (mut server, mut owner, mut mallory) = server_of(house);
        for (who, lines) in players.as_object().unwrap() {
            let client = if who == "Boss" {
                &mut owner
            } else {
                &mut mallory
            };
            for (line, expected) in lines.as_object().unwrap() {
                let line = line.replace("Guest", "Mallory").replace("Boss", "Owner");
                client.drain();
                client.command(&mut server, &line);
                server.tick();
                let answers = client.answers();
                let last = answers.first().and_then(|messages| messages.last());
                let ours = last.map(|(id, _)| id.as_str());
                if ours != expected.as_str() {
                    wrong.push(format!(
                        "{session}, {who}: {line}: {ours:?}, not {expected}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
