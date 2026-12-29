//! `minecraft:boss`: the bar with a boss's name and health that every player
//! within `hud_range` sees. Any actor with the component has one.
//!
//! BDS 1.26.51 (`mob/testdata/bds-1.26.51-boss-bar.json`, the ender dragon's
//! fight, made by `tools/bds-sweep/screen_fixture.py`):
//!
//! - Once a second each boss sends its whole bar, always as `BossEvent` `Add`,
//!   to every player whose eyes are within `hud_range` of its feet. Nothing
//!   goes out between, whatever changes.
//! - It never sends `Remove`: not when the player goes out of range or to
//!   another dimension, nor when the boss dies, whose bar stays at 0 until the
//!   actor is gone. The client drops the bar itself.
//! - The name is the actor's translation key, the filtered name empty; the bar
//!   is purple without notches.
//!
//! BDS waits a second of real time, which is 20 or 21 ticks; here it is
//! [`BEAT_TICKS`]. Provisional: a boss with a name tag shows that name, and one
//! whose component has a `name` that. A player that is not sent the boss gets no
//! bar: the client could not say whose it is. `should_darken_sky` is not sent,
//! the packet has no field for it.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::{
    ActorUniqueId, EnumsBossBarColor, EnumsBossBarOverlay, EnumsBossEventUpdateType,
};
use jolyne::valentine::{BossEventPacket, McpePacket};
use unastar_data::actor_components::body;

use crate::ecs::resources::TickCounter;
use crate::entity::components::{ActorViewers, Health, Player, PlayerSession, Position, RuntimeId};
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::insert_infallible;
use crate::entity::mob::interaction::naming::CustomName;
use crate::network::outbound::SharedPacket;

/// Ticks between two sends of a boss's bar.
pub const BEAT_TICKS: u64 = 20;

/// `minecraft:boss`.
#[derive(Component, Debug, Clone, PartialEq)]
#[require(NextBeat)]
pub struct BossConfig {
    /// Blocks within which players see the bar.
    pub hud_range: f64,
    /// Shown instead of the actor's name, unless empty.
    pub name: String,
}

/// The tick a boss sends its bar in next; a new boss does at once.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct NextBeat(u64);

type Boss = (
    &'static BossConfig,
    &'static mut NextBeat,
    &'static MobKind,
    &'static RuntimeId,
    &'static Position,
    &'static Health,
    &'static ActorViewers,
    Option<&'static CustomName>,
);

/// Send `viewer` the whole bar of a raid (`mob::raid`), in the form BDS 1.26.51
/// sends a boss's: always `Add`, with an empty filtered name. Provisional: that
/// it is red and hangs on the viewer's own id, as a raid is no actor.
pub fn send_raid_bar(world: &World, viewer: Entity, name: &str, share: f32) {
    let Some(session) = world.get::<PlayerSession>(viewer) else {
        return;
    };
    let _ = session.send(McpePacket::from(BossEventPacket {
        target_actor_id: ActorUniqueId {
            actor_unique_id: crate::entity::mob::ai::wire_actor_id(world, viewer),
        },
        event_type: EnumsBossEventUpdateType::Add,
        name: name.into(),
        filtered_name: "".into(),
        health_percent: share,
        color: EnumsBossBarColor::Red,
        overlay: EnumsBossBarOverlay::Progress,
    }));
}

fn shown_name(config: &BossConfig, kind: &MobKind, custom: Option<&CustomName>) -> String {
    if !config.name.is_empty() {
        return config.name.clone();
    }
    custom.map_or_else(
        || {
            let identifier: &str = &kind.0.identifier;
            let name = identifier
                .split_once(':')
                .map_or(identifier, |(_, name)| name);
            format!("entity.{name}.name")
        },
        |name| name.0.clone(),
    )
}

/// System (`NetworkSendSet`, after the mobs' viewers): send the bars that are
/// due.
pub fn sync_boss_bars(
    tick: Res<TickCounter>,
    mut bosses: Query<Boss>,
    players: Query<(&Position, &PlayerSession), With<Player>>,
) {
    for (config, mut next, kind, id, feet, health, viewers, custom) in &mut bosses {
        if tick.current < next.0 {
            continue;
        }
        next.0 = tick.current + BEAT_TICKS;
        let bar = SharedPacket::new(BossEventPacket {
            target_actor_id: ActorUniqueId {
                actor_unique_id: id.0,
            },
            event_type: EnumsBossEventUpdateType::Add,
            name: shown_name(config, kind, custom).into(),
            filtered_name: "".into(),
            health_percent: (health.current / health.max.max(f32::MIN_POSITIVE)).clamp(0.0, 1.0),
            color: EnumsBossBarColor::Purple,
            overlay: EnumsBossBarOverlay::Progress,
        });
        for (eyes, session) in viewers
            .viewers
            .iter()
            .filter_map(|viewer| players.get(*viewer).ok())
        {
            if eyes.0.distance(feet.0) <= config.hud_range {
                let _ = session.share(&bar);
            }
        }
    }
}

/// Register the boss kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |b: body::Boss| BossConfig {
        hud_range: f64::from(b.hud_range.max(0)),
        name: b.name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::mob::MobRegistry;
    use crate::network::outbound;
    use crate::server::game::{GameServer, ServerConfig};
    use glam::DVec3;
    use jolyne::valentine::McpePacketData;
    use serde::Deserialize;
    use valentine::bedrock::codec::BedrockCodec;

    #[derive(Deserialize)]
    struct Fixture {
        packets: Packets,
        /// Milliseconds between two bars in a row.
        gaps_ms: Vec<u32>,
        beats: Vec<Beat>,
    }

    /// The dragon's bar, as hex.
    #[derive(Deserialize)]
    struct Packets {
        alive: String,
        dead: String,
    }

    /// Where the dragon's feet and the player's eyes were at a beat, and
    /// whether the player got the bar.
    #[derive(Deserialize)]
    struct Beat {
        boss: [f64; 3],
        eyes: [f64; 3],
        sent: bool,
    }

    fn fixture() -> Fixture {
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-boss-bar.json")).unwrap()
    }

    fn native(hex: &str) -> BossEventPacket {
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect();
        assert_eq!(bytes[0], 74, "one byte of packet id");
        let mut payload = &bytes[1..];
        let packet = BossEventPacket::decode(&mut payload, ()).unwrap();
        assert!(payload.is_empty());
        packet
    }

    struct Stage {
        world: World,
        schedule: Schedule,
        boss: Entity,
        player: Entity,
        rx: outbound::Receiver,
    }

    impl Stage {
        /// A boss of the vanilla wither's kind with the dragon's range, seen by
        /// one player.
        fn new() -> Self {
            let server = GameServer::with_config(ServerConfig {
                world: crate::world::WorldConfig::void_spawn_platform(1),
                ..ServerConfig::default()
            });
            let kind = server
                .ecs
                .world()
                .resource::<MobRegistry>()
                .get("minecraft:wither")
                .cloned()
                .expect("the wither is spawnable");
            let mut world = World::new();
            world.insert_resource(TickCounter::default());
            let (tx, rx) = outbound::channel(1024);
            let player = world
                .spawn((
                    Player,
                    PlayerSession::new(1, "steve".into(), None, None, tx),
                    Position(DVec3::ZERO),
                ))
                .id();
            let boss = world
                .spawn((
                    BossConfig {
                        hud_range: 125.0,
                        name: String::new(),
                    },
                    MobKind(kind),
                    RuntimeId(7),
                    Position(DVec3::ZERO),
                    Health::new(200.0),
                    ActorViewers {
                        viewers: vec![player],
                        ..ActorViewers::default()
                    },
                ))
                .id();
            let mut schedule = Schedule::default();
            schedule.add_systems(sync_boss_bars);
            Self {
                world,
                schedule,
                boss,
                player,
                rx,
            }
        }

        fn ticks(&mut self, count: u64) -> Vec<BossEventPacket> {
            for _ in 0..count {
                self.world.resource_mut::<TickCounter>().increment();
                self.schedule.run(&mut self.world);
            }
            let mut bars = Vec::new();
            while let Ok(packet) = self.rx.try_recv() {
                // A boss that goes also sends its `RemoveActor`.
                if let McpePacketData::BossEventPacket(bar) = packet.data {
                    bars.push(bar);
                }
            }
            bars
        }
    }

    /// BDS's bar of the dragon, for our boss: the actor and its name differ.
    fn as_ours(native: BossEventPacket) -> BossEventPacket {
        assert_eq!(&*native.name, "entity.ender_dragon.name");
        BossEventPacket {
            target_actor_id: ActorUniqueId { actor_unique_id: 7 },
            name: "entity.wither.name".into(),
            ..native
        }
    }

    #[test]
    fn a_boss_sends_its_whole_bar_every_second_like_bds() {
        let fixture = fixture();
        assert!(fixture.gaps_ms.len() > 30);
        assert!(fixture.gaps_ms.iter().all(|gap| (990..=1070).contains(gap)));
        let mut stage = Stage::new();
        let alive = as_ours(native(&fixture.packets.alive));
        assert_eq!(stage.ticks(1), std::slice::from_ref(&alive), "at once");
        assert!(stage.ticks(BEAT_TICKS - 1).is_empty());
        assert_eq!(
            stage.ticks(1),
            std::slice::from_ref(&alive),
            "again, unchanged"
        );
        // The boss dies: the next bar is empty, and nothing takes it away.
        let boss = stage.boss;
        stage.world.get_mut::<Health>(boss).unwrap().current = 0.0;
        assert!(stage.ticks(BEAT_TICKS - 1).is_empty());
        let dead = as_ours(native(&fixture.packets.dead));
        assert_eq!(stage.ticks(1), [dead]);
        stage.world.despawn(boss);
        assert!(stage.ticks(BEAT_TICKS * 2).is_empty());
    }

    #[test]
    fn the_bar_reaches_as_far_as_in_the_dragon_fight() {
        let fixture = fixture();
        assert!(fixture.beats.iter().any(|beat| !beat.sent));
        let mut stage = Stage::new();
        let (boss, player) = (stage.boss, stage.player);
        for Beat {
            boss: feet,
            eyes,
            sent,
        } in fixture.beats
        {
            let mut place = |entity: Entity, at: [f64; 3]| {
                stage.world.entity_mut(entity).insert(Position(at.into()));
            };
            place(boss, feet);
            place(player, eyes);
            let bars = stage.ticks(BEAT_TICKS).len();
            assert_eq!(bars, usize::from(sent), "{feet:?} from {eyes:?}");
        }
    }

    #[test]
    fn a_name_tag_names_the_bar_and_a_player_without_the_boss_gets_none() {
        let mut stage = Stage::new();
        let boss = stage.boss;
        stage
            .world
            .entity_mut(boss)
            .insert(CustomName("Bob".to_owned()));
        assert_eq!(&*stage.ticks(1)[0].name, "Bob");
        stage.world.entity_mut(boss).insert(ActorViewers::default());
        assert!(stage.ticks(BEAT_TICKS * 2).is_empty());
    }
}
