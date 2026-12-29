//! Small signs of what mobs do: seen or heard, and nothing else follows from them.
//! Recorded from BDS 1.26.51 (`tools/bds-sweep/technical/scenarios`).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::EnumsActorEvent;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use unastar_data::actor_identifiers::ActorType;

use super::network::MobNetState;
use super::sound::{body_centre, level_event, play_level_sound};
use crate::entity::components::{Health, PhysicsBody, Position, Rotation};
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::send_actor_event;
use crate::entity::mob::constants::MOB_EYE_HEIGHT_RATIO;
use crate::entity::mob::state::Dead;

/// The chance of a witch's magic in a tick. BDS sent 12 in the 1,020 seconds nine
/// recorded raids had witches in, with no pattern in when; Java Edition's chance makes
/// it 15.
const MAGIC_CHANCE: f64 = 7.5e-4;
/// `LevelEvent` of the bubbles a mob under water breathes out, and its data.
const BUBBLES: i32 = 2015;
const BUBBLE_COUNT: i32 = 8;
/// The most mobs of a dimension whose bubbles are shown in a tick. A limit of ours: the
/// others take turns.
const MOST_BUBBLING: usize = 16;
/// How far before a mob's middle its bubbles rise, in widths of its body. Recorded for
/// a cow: 0.76 blocks.
const MOUTH: f64 = 0.85;

/// Random numbers nothing in the game depends on.
#[derive(Resource)]
pub struct Flair(pub(crate) StdRng);

impl Default for Flair {
    fn default() -> Self {
        Self(StdRng::from_entropy())
    }
}

impl Flair {
    pub(crate) fn seeded(seed: u64) -> Self {
        Self(StdRng::seed_from_u64(seed))
    }
}

/// System (exclusive): now and then magic glitters over a witch.
pub fn glitter(
    world: &mut World,
    witches: &mut QueryState<(Entity, &MobKind, Option<&MobNetState>), Without<Dead>>,
) {
    let mut due = Vec::new();
    world.get_resource_or_init::<Flair>();
    world.resource_scope(|world, mut random: Mut<Flair>| {
        for (witch, kind, net) in witches.iter(world) {
            if kind.0.actor_type == Some(ActorType::Witch)
                && !net.is_some_and(MobNetState::in_spawn_tick)
                && random.0.gen_bool(MAGIC_CHANCE)
            {
                due.push(witch);
            }
        }
    });
    for witch in due {
        send_actor_event(world, witch, EnumsActorEvent::WitchHatMagic, 0);
    }
}

/// How cracked an iron golem with this share of its health looks.
fn cracks(share: f32) -> u8 {
    match share {
        share if share > 0.75 => 0,
        share if share > 0.5 => 1,
        share if share > 0.25 => 2,
        _ => 3,
    }
}

/// `target` had `before` health and was hurt: an iron golem is heard as it cracks. A
/// golem killed at once cracked once. The shares are Java Edition's: provisional.
pub fn cracked(world: &World, target: Entity, before: f32) {
    let golem = world
        .get::<MobKind>(target)
        .is_some_and(|kind| kind.0.actor_type == Some(ActorType::IronGolem));
    let Some(health) = world.get::<Health>(target).filter(|_| golem) else {
        return;
    };
    if cracks(health.current / health.max) > cracks(before / health.max)
        && let Some(middle) = body_centre(world, target)
    {
        play_level_sound(world, Some(target), middle, "irongolem.crack", -1);
    }
}

/// Whether the mob at `place` among the `bubbling` ones shows its bubbles in `tick`.
pub fn bubbles_now(place: usize, bubbling: usize, tick: u64) -> bool {
    if bubbling <= MOST_BUBBLING {
        return true;
    }
    let (all, most) = (bubbling as u64, MOST_BUBBLING as u64);
    let first = (tick % all) * most % all;
    (place as u64 + all - first) % all < most
}

/// `mob` lost air under water: bubbles before its mouth.
pub fn bubble(world: &World, mob: Entity) {
    let (Some(feet), Some(body)) = (world.get::<Position>(mob), world.get::<PhysicsBody>(mob))
    else {
        return;
    };
    let yaw = world
        .get::<Rotation>(mob)
        .map_or(0.0, |rotation| f64::from(rotation.yaw))
        .to_radians();
    let ahead = DVec3::new(-yaw.sin(), 0.0, yaw.cos()) * body.width * MOUTH;
    let mouth = feet.0 + DVec3::Y * body.height * MOB_EYE_HEIGHT_RATIO + ahead;
    level_event(world, mouth, BUBBLES, BUBBLE_COUNT);
}

/// `mob` came down on a block that throws it up again.
pub fn bounced(world: &World, mob: Entity) {
    if let Some(middle) = body_centre(world, mob) {
        play_level_sound(world, Some(mob), middle, "bounce", -1);
    }
}

#[cfg(test)]
mod tests {
    use jolyne::valentine::McpePacketData;
    use unastar_data::actor_components::body::ActorDamageCause;

    use super::*;
    use crate::entity::mob::combat::{Hit, hurt_mob};
    use crate::entity::mob::{SpawnCause, spawn_mob};
    use crate::server::game::capture_replay::Replay;

    const AT: DVec3 = DVec3::new(3.5, -60.0, 3.5);

    fn mob(h: &mut Replay, name: &str) -> Entity {
        let mob = spawn_mob(h.world(), name, AT, 0.0, SpawnCause::Spawned).unwrap();
        h.tick();
        h.drain();
        mob
    }

    #[test]
    fn a_golem_cracks_three_times() {
        let shares = [1.0, 0.76, 0.75, 0.51, 0.5, 0.26, 0.25, 0.0];
        assert_eq!(shares.map(cracks), [0, 0, 1, 1, 2, 2, 3, 3]);
    }

    /// Each blow that opens new cracks is heard from the middle of the golem, as recorded
    /// for one that was killed.
    #[test]
    fn a_golem_is_heard_as_it_cracks() {
        let mut h = Replay::new();
        let golem = mob(&mut h, "minecraft:iron_golem");
        let mut heard = Vec::new();
        for damage in [10.0, 20.0, 1.0, 69.0] {
            let blow = Hit {
                damage,
                cause: ActorDamageCause::Override,
                ..Hit::kill(damage)
            };
            hurt_mob(h.world(), golem, blow);
            let cracks = h.drain().into_iter().filter(|packet| {
                matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                    if sound.sound_event == "irongolem.crack"
                        && (f64::from(sound.position.y) - (AT.y + 1.45)).abs() < 1e-3)
            });
            heard.push(cracks.count());
        }
        assert_eq!(heard, [0, 1, 0, 1]);
    }

    /// BDS sends a drowning cow's bubbles 1.1 blocks over its feet and 0.76 before it.
    #[test]
    fn a_cows_bubbles_rise_before_its_mouth() {
        let mut h = Replay::new();
        let cow = mob(&mut h, "minecraft:cow");
        h.world().get_mut::<Rotation>(cow).unwrap().yaw = 0.0;
        let feet = h.world().get::<Position>(cow).unwrap().0;
        bubble(h.world(), cow);
        let sent = h.drain();
        let [McpePacketData::LevelEventPacket(event)] = &sent[..] else {
            panic!("{sent:?}");
        };
        assert_eq!((event.event_id, event.data), (2015, 8));
        let at = &event.position;
        let from_feet = DVec3::new(at.x.into(), at.y.into(), at.z.into()) - feet;
        assert!(
            (from_feet - DVec3::new(0.0, 1.1, 0.76)).length() < 0.02,
            "{from_feet}"
        );
    }

    /// However many mobs drown, 16 show it in a tick, and each has its turn.
    #[test]
    fn drowning_mobs_take_turns_to_bubble() {
        for bubbling in [1, 16, 17, 40, 1_000] {
            let mut shown = vec![0; bubbling];
            for tick in 0..bubbling as u64 {
                let now = (0..bubbling).filter(|place| bubbles_now(*place, bubbling, tick));
                let mut count = 0;
                for place in now {
                    shown[place] += 1;
                    count += 1;
                }
                assert_eq!(count, bubbling.min(16));
            }
            assert!(shown.iter().all(|turns| *turns == bubbling.min(16)));
        }
    }

    /// A cow that comes down on slime is heard from its middle; on stone it is not.
    #[test]
    fn a_mob_is_heard_as_it_bounces() {
        for (floor, bounces) in [("minecraft:slime", true), ("minecraft:stone", false)] {
            let mut h = Replay::new();
            for (x, z) in (2..=5).flat_map(|x| (2..=4).map(move |z| (x, z))) {
                h.set(glam::IVec3::new(x, -61, z), floor);
            }
            let high = AT + DVec3::Y * 3.0;
            let cow =
                spawn_mob(h.world(), "minecraft:cow", high, 0.0, SpawnCause::Spawned).unwrap();
            h.world()
                .entity_mut(cow)
                .remove::<crate::entity::mob::ai::MobBrain>();
            h.drain();
            let mut heard = Vec::new();
            for _ in 0..25 {
                h.tick();
                heard.extend(h.drain().into_iter().filter_map(|packet| match packet {
                    McpePacketData::LevelSoundEventPacket(sound)
                        if sound.sound_event == "bounce" =>
                    {
                        Some((f64::from(sound.position.y) - AT.y, sound.data))
                    }
                    _ => None,
                }));
            }
            assert_eq!(!heard.is_empty(), bounces, "{floor}: {heard:?}");
            for (up, data) in heard {
                assert!((0.6..0.8).contains(&up) && data == -1, "{up}, {data}");
            }
        }
    }

    /// Magic glitters over a witch at random and over nobody else.
    #[test]
    fn magic_glitters_over_a_witch() {
        let mut h = Replay::new();
        h.world().insert_resource(Flair::seeded(1));
        let witch = mob(&mut h, "minecraft:witch");
        mob(&mut h, "minecraft:cow");
        let world = h.world();
        let id = world
            .get::<crate::entity::components::RuntimeId>(witch)
            .unwrap()
            .0;
        let mut witches = world.query_filtered();
        for _ in 0..40_000 {
            glitter(world, &mut witches);
        }
        let mut glitters = 0;
        for packet in h.drain() {
            if let McpePacketData::ActorEventPacket(event) = packet {
                assert_eq!(event.event_id, EnumsActorEvent::WitchHatMagic);
                assert_eq!(event.target_runtime_id.actor_runtime_id, id as u64);
                glitters += 1;
            }
        }
        // 30 are expected.
        assert!((12..=55).contains(&glitters), "{glitters}");
    }

    /// A blow that breaks an armor stand: the hit, the splinters and the break, at its
    /// feet and in that order, as recorded.
    #[test]
    fn a_stand_breaks_as_bds_shows_it() {
        use crate::entity::components::GameMode;
        let mut h = Replay::new();
        let player = h.player;
        *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
        let stand = mob(&mut h, "minecraft:armor_stand");
        let blow = Hit {
            damage: 1.0,
            cause: ActorDamageCause::EntityAttack,
            attacker: Some(player),
            by_player: true,
            ..Hit::kill(1.0)
        };
        hurt_mob(h.world(), stand, blow);
        let shown: Vec<_> = h
            .drain()
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::LevelEventPacket(event) => {
                    assert_eq!(f64::from(event.position.y), AT.y);
                    Some((event.event_id, event.data))
                }
                _ => None,
            })
            .collect();
        assert_eq!(shown, [(1061, 0), (2017, 1), (1060, 0)]);
    }

    /// A golem's viewers are told for how long it offers its flower, and when it stops.
    #[test]
    fn offers_are_told_with_their_time() {
        let mut h = Replay::new();
        let golem = mob(&mut h, "minecraft:iron_golem");
        crate::entity::mob::ai::flower::show(h.world(), golem, true);
        crate::entity::mob::ai::flower::show(h.world(), golem, false);
        let told: Vec<_> = h
            .drain()
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::ActorEventPacket(event) => Some((event.event_id, event.data)),
                _ => None,
            })
            .collect();
        let (starts, stops) = (
            EnumsActorEvent::StartOfferFlower,
            EnumsActorEvent::StopOfferFlower,
        );
        assert_eq!(told, [(starts, 400), (stops, 0)]);
    }
}
