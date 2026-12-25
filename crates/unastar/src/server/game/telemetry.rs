//! `LegacyTelemetryEvent`: what BDS tells a player's client about the player's
//! own acts, for the client's telemetry. Nothing on the screen depends on it.
//!
//! Recorded from BDS 1.26.51:
//!
//! - One for every command a player asked for, straight before its
//!   `CommandOutput`, or after the chat line of a command that has no other answer
//!   (`/say`): 514 for 521 requests (the timelines under
//!   `crates/bds-extractor/captures/1.26.51/protocol`). The seven without are five
//!   requests BDS closed the connection for, and `/summon painting` and `/summon
//!   item`, which name no actor the command knows.
//! - One for a death, straight before `DeathInfo`
//!   (`dimension/travel/testdata/bds-deaths.jsonl`: seven of `/kill`).
//! - One for a lead put on a mob (`entity/mob/interaction/leash.rs`).
//!
//! What a command's event says is not in the committed recordings: the name is the
//! word that was typed, the counts those of the answer. Provisional.

use bevy_ecs::prelude::{Entity, World};
use jolyne::valentine::types::{
    ActorUniqueId, EnumsLegacyTelemetryEventPacketPayloadType as EventType,
    LegacyTelemetryEventPacketEventData as EventData,
    LegacyTelemetryEventPacketPayloadPlayerDied as PlayerDied,
    LegacyTelemetryEventPacketPayloadSlashCommand as SlashCommand,
};
use jolyne::valentine::{LegacyTelemetryEventPacket, McpePacket};
use unastar_data::actor_components::body::ActorDamageCause;

use crate::command::CommandOutput;
use crate::entity::components::{PlayerSession, RuntimeEntityId};

/// The answers of a line that is no command: it never ran.
const NOT_RUN: [&str; 2] = ["commands.generic.syntax", "commands.generic.unknown"];
/// The killer's kind of a death nobody caused, and its variant.
const NOBODY: i32 = 1;
const NO_VARIANT: i32 = -1;

/// Tells `player`'s client what the player did.
pub(crate) fn send(world: &World, player: Entity, event_type: EventType, event_data: EventData) {
    let (Some(id), Some(session)) = (
        world.get::<RuntimeEntityId>(player),
        world.get::<PlayerSession>(player),
    ) else {
        return;
    };
    let _ = session.send(McpePacket::from(LegacyTelemetryEventPacket {
        target_actor_id: ActorUniqueId {
            actor_unique_id: id.0,
        },
        event_type,
        use_player_id: true,
        event_data,
    }));
}

/// `player` ran the command `line`, which answered `output`.
pub(crate) fn command(world: &World, player: Entity, line: &str, output: &CommandOutput) {
    let failed = || output.messages.iter().filter(|message| !message.success);
    if failed().any(|message| NOT_RUN.contains(&message.key.as_str())) {
        return;
    }
    let line = line.trim_start().trim_start_matches('/');
    let name = line.split_whitespace().next().unwrap_or_default();
    let errors: Vec<&str> = failed().map(|message| message.key.as_str()).collect();
    let count = |count: usize| i32::try_from(count).unwrap_or(i32::MAX);
    let data = SlashCommand {
        success_count: i32::try_from(output.success_count).unwrap_or(i32::MAX),
        error_count: count(errors.len()),
        command_name: name.into(),
        error_list: errors.join(",").as_str().into(),
    };
    send(
        world,
        player,
        EventType::Slashcommand,
        EventData::SlashCommand(data),
    );
}

/// `player` died of `cause`, with nobody to blame. What the event says of a
/// killer is not recorded, so none is sent then.
pub(crate) fn died(world: &World, player: Entity, cause: ActorDamageCause) {
    // `/kill` deals override damage here; BDS calls it self-destruction. A
    // `/damage … override` cannot be told from it, and says the same.
    let cause = match cause {
        ActorDamageCause::Override => ActorDamageCause::SelfDestruct,
        cause => cause,
    };
    let data = PlayerDied {
        instigator_actor_id: NOBODY,
        instigator_mob_variant: NO_VARIANT,
        // The causes are declared in the order of their numbers, `None` at -1.
        damage_source: cause as i32 - 1,
        diedin_raid: false,
    };
    send(
        world,
        player,
        EventType::Playerdied,
        EventData::PlayerDied(data),
    );
}

#[cfg(test)]
mod tests {
    use jolyne::valentine::McpePacketData;

    use super::*;
    use crate::entity::player_life::kill_player;
    use crate::server::game::capture_replay::{Replay, decode};
    use crate::server::game::client_packets::tests::encode;

    /// The names of the packets a player gets for a command it asks for, and
    /// what its event says.
    fn asked(h: &mut Replay, line: &str) -> (Vec<&'static str>, Vec<SlashCommand>) {
        h.drain();
        h.route(McpePacket::from(jolyne::valentine::CommandRequestPacket {
            command: line.into(),
            ..Default::default()
        }));
        h.tick();
        let mut events = Vec::new();
        let names = h
            .drain()
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::LegacyTelemetryEventPacket(event) => {
                    assert_eq!(event.event_type, EventType::Slashcommand);
                    assert!(event.use_player_id);
                    let EventData::SlashCommand(command) = event.event_data else {
                        panic!("{event:?}");
                    };
                    events.push(command);
                    Some("event")
                }
                McpePacketData::CommandOutputPacket(_) => Some("answer"),
                McpePacketData::TextPacket(_) => Some("text"),
                _ => None,
            })
            .collect();
        (names, events)
    }

    /// Every command that runs has its event before its answer, and a line that
    /// is none has no event (`pick` and `size` runs).
    #[test]
    fn a_command_has_its_event_where_bds_sends_it() {
        let mut h = Replay::new();
        let (order, events) = asked(&mut h, "/gamerule domobspawning false");
        assert_eq!(order, ["event", "answer"]);
        assert_eq!(&*events[0].command_name, "gamerule");
        assert_eq!((events[0].success_count, events[0].error_count), (1, 0));
        let (order, _) = asked(&mut h, "/say hello");
        assert_eq!(order, ["text", "event"]);
        for line in [
            "/summon painting ~ ~ ~3",
            "/summon item ~ ~ ~3",
            "/nonsense",
        ] {
            assert_eq!(asked(&mut h, line).0, ["answer"], "{line}");
        }
        let (order, events) = asked(&mut h, "/kill @e[type=cow]");
        assert_eq!(order, ["event", "answer"]);
        assert_eq!((events[0].success_count, events[0].error_count), (0, 1));
        assert_eq!(&*events[0].error_list, "commands.generic.noTargetMatch");
    }

    /// The event of a killed player is the one of the recording, straight before
    /// `DeathInfo`.
    #[test]
    fn a_killed_player_has_the_event_bds_sends() {
        const BDS: &str = include_str!("../../dimension/travel/testdata/bds-deaths.jsonl");
        let recorded: Vec<serde_json::Value> = BDS
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .filter(|row: &serde_json::Value| row["name"] == "LegacyTelemetryEvent")
            .collect();
        assert_eq!(recorded.len(), 7);
        let mut h = Replay::new();
        let player = h.player;
        h.drain();
        assert!(kill_player(h.world(), player));
        let sent = h.drain();
        let place = sent
            .iter()
            .position(|packet| matches!(packet, McpePacketData::LegacyTelemetryEventPacket(_)))
            .expect("an event");
        assert!(matches!(
            sent[place + 1],
            McpePacketData::DeathInfoPacket(_)
        ));
        let McpePacketData::LegacyTelemetryEventPacket(mut ours) = sent[place].clone() else {
            unreachable!()
        };
        for row in &recorded {
            let McpePacketData::LegacyTelemetryEventPacket(bds) =
                decode(row["hex"].as_str().unwrap())
            else {
                panic!("{row}");
            };
            // Each server numbers its own actors.
            ours.target_actor_id = bds.target_actor_id.clone();
            assert_eq!(encode(&ours), encode(&bds));
        }
    }
}
