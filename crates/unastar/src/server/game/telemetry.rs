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
//! - One for what a player does to a mob: a lead, food, a try to tame it that worked,
//!   an order to sit, a trade, and the young it bred, which has an event of its own too.
//! - A mob it killed, the dragon, a portal it lit or went through, each wave of a raid it
//!   is near and the raid's end, an omen that comes over it and a piglin's trade.
//!
//! `testdata/bds-telemetry.jsonl` has the ones of BDS's sweeps (4,652 in 198
//! recordings) that this server sends, one of each content. BDS also tells the client
//! which achievements the player earned. This server has none.
//!
//! What a command's event says is as BDS says it: the name as typed, the counts of the
//! answer and the keys of its errors.

use std::sync::LazyLock;

use bevy_ecs::prelude::{Entity, World};
use jolyne::valentine::types::{
    ActorUniqueId, EnumsLegacyTelemetryEventPacketPayloadType as EventType,
    LegacyTelemetryEventPacketEventData as EventData,
    LegacyTelemetryEventPacketPayloadActorDefinition as ActorDefinition,
    LegacyTelemetryEventPacketPayloadBossKilled as BossKilled,
    LegacyTelemetryEventPacketPayloadMobBorn as MobBorn,
    LegacyTelemetryEventPacketPayloadMobKilled as MobKilled,
    LegacyTelemetryEventPacketPayloadPiglinBarter as PiglinBarter,
    LegacyTelemetryEventPacketPayloadPlayerDied as PlayerDied,
    LegacyTelemetryEventPacketPayloadPortalCreated as PortalCreated,
    LegacyTelemetryEventPacketPayloadPortalUsed as PortalUsed,
    LegacyTelemetryEventPacketPayloadRaidUpdate as RaidUpdate,
    LegacyTelemetryEventPacketPayloadSlashCommand as SlashCommand,
};
use jolyne::valentine::{LegacyTelemetryEventPacket, McpePacket};
use unastar_data::actor_components::body::ActorDamageCause;

use crate::command::CommandOutput;
use crate::dimension::Dimension;
use crate::entity::components::{PlayerSession, RuntimeEntityId, RuntimeId};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::village::EconomyTradeConfig;
use crate::entity::mob::trade::Trades;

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

/// The bits BDS adds to an actor's number for each family it belongs to. A killer is
/// named with them, everybody else without.
const FAMILIES: [i32; 21] = [
    0, 0x100, 0x300, 0xb00, 0x1300, 0x2300, 0x5300, 0x8100, 0x1_0b00, 0x1_1300, 0x1_2300, 0x3_0b00,
    0x4_0b00, 0x8_0000, 0x11_0b00, 0x20_5300, 0x21_5300, 0x40_0000, 0x80_0000, 0xc0_0000,
    0x100_0300,
];

/// The numbers of the actors with their families, by the number without.
static WITH_FAMILY: LazyLock<Vec<i32>> = LazyLock::new(|| {
    use jolyne::valentine::bedrock::codec::{BedrockCodec, ZigZag32};
    use jolyne::valentine::types::EnumsActorType;
    let exists = |number: i32| {
        let mut bytes = Vec::new();
        ZigZag32(number).encode(&mut bytes).is_ok()
            && EnumsActorType::decode(&mut bytes.as_slice(), ())
                .is_ok_and(|actor| !matches!(actor, EnumsActorType::Unknown(_)))
    };
    let of = |low: i32| {
        let numbers = FAMILIES.iter().map(|family| family | low);
        numbers.rev().find(|number| exists(*number)).unwrap_or(low)
    };
    (0..0x100).map(of).collect()
});

/// The number of the actor `identifier`, without its families.
pub(crate) fn number_of(identifier: &str) -> i32 {
    unastar_data::actor_identifiers::vanilla()
        .iter()
        .find(|row| row.id == *identifier)
        .map_or(0, |row| row.rid as i32)
}

/// `player` died of `cause`; `killer` is the mob to blame. A player that killed it is
/// not recorded, so none is sent then.
pub(crate) fn died(world: &World, player: Entity, cause: ActorDamageCause, killer: Option<Entity>) {
    // `/kill` deals override damage here; BDS calls it self-destruction. A
    // `/damage … override` cannot be told from it, and says the same.
    let cause = match cause {
        ActorDamageCause::Override => ActorDamageCause::SelfDestruct,
        cause => cause,
    };
    let (instigator, variant) = match killer {
        None => (NOBODY, NO_VARIANT),
        Some(killer) => {
            let Some(kind) = world.get::<MobKind>(killer) else {
                return;
            };
            // What flew is named, not who shot it: a trident of a drowned. The arrow is
            // provisional.
            let low = match (cause, &*kind.0.identifier) {
                (ActorDamageCause::Projectile, "minecraft:drowned") => {
                    number_of("minecraft:thrown_trident")
                }
                (ActorDamageCause::Projectile, _) => number_of("minecraft:arrow"),
                (_, own) => number_of(own),
            };
            let full = WITH_FAMILY.get(low as usize).copied().unwrap_or(low);
            (full, 0)
        }
    };
    let data = PlayerDied {
        instigator_actor_id: instigator,
        instigator_mob_variant: variant,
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

fn unique_id(world: &World, actor: Entity) -> Option<i64> {
    let mob = world.get::<RuntimeId>(actor).map(|id| id.0);
    mob.or_else(|| world.get::<RuntimeEntityId>(actor).map(|id| id.0))
}

/// `player` killed `mob` with damage of `cause`. A trader is named with its profession
/// and tier.
pub(crate) fn killed(world: &World, player: Entity, mob: Entity, cause: ActorDamageCause) {
    let (Some(killer), Some(killed)) = (unique_id(world, player), unique_id(world, mob)) else {
        return;
    };
    let trader = world.get::<EconomyTradeConfig>(mob);
    let tier = world.get::<Trades>(mob).map_or(0, |trades| trades.tier);
    let data = MobKilled {
        instigator_actor_id: killer,
        target_actor_id: killed,
        // Nothing the player shot, in every recording.
        instigators_child_actor_type: jolyne::valentine::types::EnumsActorType::Undefined,
        damage_source: cause as i32 - 1,
        trade_tier: trader.map_or(-1, |_| i32::try_from(tier).unwrap_or(0)),
        trader_name: trader.map_or("", |trader| &*trader.display_name).into(),
    };
    send(
        world,
        player,
        EventType::Mobkilled,
        EventData::MobKilled(data),
    );
}

/// `player` brought the dragon `boss` down.
pub(crate) fn boss_killed(world: &World, player: Entity, boss: Entity) {
    let Some(boss_actor_id) = unique_id(world, boss) else {
        return;
    };
    let data = BossKilled {
        boss_actor_id,
        party_size: 1,
        boss_type: number_of("minecraft:ender_dragon"),
    };
    send(
        world,
        player,
        EventType::Bosskilled,
        EventData::BossKilled(data),
    );
}

/// `player` bred `baby`.
pub(crate) fn born(world: &World, player: Entity, baby: Entity) {
    let Some(kind) = world.get::<MobKind>(baby) else {
        return;
    };
    let data = MobBorn {
        born_baby_entity_type: number_of(&kind.0.identifier),
        born_baby_entity_variant: 0,
        born_baby_color: crate::entity::mob::components::color::color_of(world, baby).unwrap_or(0),
    };
    send(world, player, EventType::Mobborn, EventData::MobBorn(data));
}

/// `player` lit a portal of the dimension it is in.
pub(crate) fn portal_lit(world: &World, player: Entity) {
    let data = PortalCreated {
        dimension_id: Dimension::of(world).wire(),
    };
    send(
        world,
        player,
        EventType::Portalcreated,
        EventData::PortalCreated(data),
    );
}

/// `player` leaves for `target` through a portal. BDS says so before anything else of the
/// change, and never of one by a command (none in 358) or by a respawn.
pub(crate) fn used_portal(world: &World, player: Entity, target: Dimension) {
    let data = PortalUsed {
        source_dimension_id: Dimension::of(world).wire(),
        target_dimension_id: target.wire(),
    };
    send(
        world,
        player,
        EventType::Portalused,
        EventData::PortalUsed(data),
    );
}

/// The raid `player` is near sends wave `wave` of `waves`, from 0 on, or is `won`.
pub(crate) fn raid(world: &World, player: Entity, wave: usize, waves: usize, won: bool) {
    let data = RaidUpdate {
        current_wave: i32::try_from(wave).unwrap_or(i32::MAX),
        total_waves: i32::try_from(waves).unwrap_or(i32::MAX),
        success: won,
    };
    send(
        world,
        player,
        EventType::Raidupdate,
        EventData::RaidUpdate(data),
    );
}

/// The event `name` of its definition came over `player`.
pub(crate) fn definition_event(world: &World, player: Entity, name: &str) {
    let data = ActorDefinition {
        event_name: name.into(),
    };
    send(
        world,
        player,
        EventType::Actordefinition,
        EventData::ActorDefinition(data),
    );
}

/// A piglin trades with `player` for the item with the network id `item_id`.
pub(crate) fn bartered(world: &World, player: Entity, item_id: i32) {
    let data = PiglinBarter {
        item_id,
        was_targeting_bartering_player: false,
    };
    send(
        world,
        player,
        EventType::Piglinbarter,
        EventData::PiglinBarter(data),
    );
}

#[cfg(test)]
pub(crate) mod tests {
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

    /// The events of BDS's sweeps, the acting player and the other actors with the ids
    /// this server gave them.
    fn recorded(kind: EventType) -> Vec<LegacyTelemetryEventPacket> {
        include_str!("testdata/bds-telemetry.jsonl")
            .lines()
            .map(|line| {
                let row: serde_json::Value = serde_json::from_str(line).unwrap();
                match decode(row["hex"].as_str().unwrap()) {
                    McpePacketData::LegacyTelemetryEventPacket(event) => event,
                    other => panic!("{other:?}"),
                }
            })
            .filter(|event| event.event_type == kind)
            .collect()
    }

    /// What `act` has the player's client told, one event.
    fn told(h: &mut Replay, act: impl FnOnce(&mut World, Entity)) -> LegacyTelemetryEventPacket {
        h.drain();
        let player = h.player;
        act(h.world(), player);
        let mut events = h.drain().into_iter().filter_map(|packet| match packet {
            McpePacketData::LegacyTelemetryEventPacket(event) => Some(event),
            _ => None,
        });
        let event = events.next().expect("an event");
        assert!(events.next().is_none());
        event
    }

    /// Whether BDS sent `ours`, all ids but those of the actors compared.
    fn as_bds(ours: &LegacyTelemetryEventPacket) -> bool {
        let blank = |event: &LegacyTelemetryEventPacket| {
            let mut event = event.clone();
            event.target_actor_id = ActorUniqueId { actor_unique_id: 0 };
            match &mut event.event_data {
                EventData::MobKilled(data) => {
                    assert_ne!(data.instigator_actor_id, data.target_actor_id);
                    (data.instigator_actor_id, data.target_actor_id) = (0, 0);
                }
                EventData::BossKilled(data) => data.boss_actor_id = 0,
                EventData::Interaction(data) => data.interacted_entity_id = 0,
                _ => {}
            }
            encode(&event)
        };
        let ours_blank = blank(ours);
        recorded(ours.event_type)
            .iter()
            .any(|bds| blank(bds) == ours_blank)
    }

    /// What a player's client was told in `packets`, commands left out, by the kind of the
    /// event or of what the player did to a mob. BDS sent each with the same content.
    pub(crate) fn told_as_bds(packets: &[McpePacketData]) -> Vec<String> {
        packets
            .iter()
            .filter_map(|packet| match packet {
                McpePacketData::LegacyTelemetryEventPacket(event)
                    if event.event_type != EventType::Slashcommand =>
                {
                    assert!(as_bds(event), "{event:?}");
                    Some(match &event.event_data {
                        EventData::Interaction(data) => format!("{:?}", data.interaction_type),
                        _ => format!("{:?}", event.event_type),
                    })
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn raids_omens_and_portals_have_the_events_of_bds() {
        let mut h = Replay::new();
        for (wave, waves, won) in [(0, 5, false), (4, 5, false), (5, 5, true), (7, 7, true)] {
            let event = told(&mut h, |world, player| {
                raid(world, player, wave, waves, won)
            });
            assert!(as_bds(&event), "{event:?}");
        }
        for name in [
            "minecraft:gain_raid_omen",
            "minecraft:clear_add_raid_omen",
            "minecraft:trigger_raid",
            "minecraft:remove_raid_trigger",
        ] {
            let event = told(&mut h, |world, player| {
                definition_event(world, player, name)
            });
            assert!(as_bds(&event), "{event:?}");
        }
        let event = told(&mut h, |world, player| portal_lit(world, player));
        assert!(as_bds(&event), "{event:?}");
        let event = told(&mut h, |world, player| {
            used_portal(world, player, Dimension::Nether);
        });
        assert!(as_bds(&event), "{event:?}");
    }

    /// A player's blow that kills a cow, and one that kills a trader, are told as BDS
    /// tells them; a cow that dies by itself is not told.
    #[test]
    fn a_kill_has_the_event_of_bds() {
        use crate::entity::mob::combat::{Hit, hurt_mob};
        use crate::entity::mob::{SpawnCause, spawn_mob};
        let mut h = Replay::new();
        let blow = |player: Option<Entity>| Hit {
            damage: 1_000.0,
            cause: ActorDamageCause::EntityAttack,
            attacker: player,
            by_player: player.is_some(),
            ..Hit::kill(1_000.0)
        };
        for mob in ["minecraft:cow", "minecraft:wandering_trader"] {
            let event = told(&mut h, |world, player| {
                let at = glam::DVec3::new(3.5, -60.0, 3.5);
                let mob = spawn_mob(world, mob, at, 0.0, SpawnCause::Spawned).unwrap();
                hurt_mob(world, mob, blow(Some(player)));
            });
            assert!(as_bds(&event), "{event:?}");
        }
        h.drain();
        let at = glam::DVec3::new(3.5, -60.0, 3.5);
        let cow = spawn_mob(h.world(), "minecraft:cow", at, 0.0, SpawnCause::Spawned).unwrap();
        hurt_mob(h.world(), cow, blow(None));
        let sent = h.drain();
        let is_event = |packet: &McpePacketData| {
            matches!(packet, McpePacketData::LegacyTelemetryEventPacket(_))
        };
        assert!(!sent.iter().any(is_event));
    }

    /// A killer is named with the families of its kind: the guardian and the trident of
    /// the recordings have theirs.
    #[test]
    fn a_killers_number_has_its_families() {
        let full = |name: &str| WITH_FAMILY[number_of(name) as usize];
        assert_eq!(full("minecraft:guardian"), 2865);
        assert_eq!(full("minecraft:thrown_trident"), 12_582_985);
        let died = recorded(EventType::Playerdied);
        let killers: Vec<i32> = died
            .iter()
            .filter_map(|event| match &event.event_data {
                EventData::PlayerDied(data) => Some(data.instigator_actor_id),
                _ => None,
            })
            .collect();
        assert!(killers.contains(&full("minecraft:guardian")));
        assert!(killers.contains(&full("minecraft:thrown_trident")));
        assert_eq!(full("minecraft:zombie"), 0x3_0b20);
    }
}
