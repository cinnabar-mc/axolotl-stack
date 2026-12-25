//! What an owner forbids holds whatever a client sends: cheats and chat.

use super::*;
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

/// How many texts with `part` in them the client got since the last look.
fn texts(client: &mut Client, part: &str) -> usize {
    let packets = client.drain();
    let texts = packets.iter().filter_map(|packet| match packet {
        McpePacketData::TextPacket(text) => Some(format!("{:?}", text.body)),
        _ => None,
    });
    texts.filter(|text| text.contains(part)).count()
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
    assert_ne!(answer(&mut server, &mut owner, "list"), DISABLED);
    // Who may not use the command at all is told that, as with cheats.
    let error = answer(&mut server, &mut mallory, "difficulty hard");
    assert_eq!(error, "commands.generic.error.permissions");
    assert!(console(&mut server, "difficulty hard").is_success());

    assert!(console(&mut server, "changesetting allow-cheats true").is_success());
    assert_ne!(answer(&mut server, &mut owner, "difficulty easy"), DISABLED);
    assert_eq!(state(&mut server).difficulty, Difficulty::Easy);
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
    for (restriction, owner_writes) in [
        (ChatRestriction::Dropped, false),
        (ChatRestriction::Disabled, true),
    ] {
        let (mut server, mut owner, mut mallory) = server_of(HouseRules {
            chat_restriction: restriction,
            ..Default::default()
        });
        say(&mut server, &mallory);
        assert_eq!(texts(&mut owner, "hello there"), 0, "{restriction:?}");
        assert_eq!(texts(&mut mallory, "permissions.chatmute"), 1);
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
        let heard = texts(&mut mallory, "hello there");
        assert_eq!(heard, usize::from(owner_writes), "{restriction:?}");
        // The console speaks to everybody.
        assert!(console(&mut server, "say closing soon").is_success());
        server.tick();
        assert_eq!(texts(&mut mallory, "closing soon"), 1);
    }
}

#[test]
fn free_chat_reaches_everybody() {
    let (mut server, mut owner, mut mallory) = server();
    say(&mut server, &mallory);
    assert_eq!(texts(&mut owner, "hello there"), 1);
    assert_eq!(texts(&mut mallory, "permissions.chatmute"), 0);
}
