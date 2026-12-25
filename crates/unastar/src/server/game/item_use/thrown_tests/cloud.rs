//! Lingering potions and their clouds (`entity::projectile::cloud`).

use glam::DVec3;
use jolyne::valentine::McpePacketData;
use jolyne::valentine::types::{DataItemEntryPayload, EnumsMobEffectPacketPayloadEvent};

use super::*;
use crate::entity::components::{EffectType, Effects, Health, RuntimeId};
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::item::test_support::stack;
use crate::server::game::capture_replay::{BDS_PLAYER, SESSION};

const RECORDED: &str = include_str!("../testdata/bds-lingering-cloud.jsonl");
const POTION: &str = "minecraft:lingering_potion";
const CLOUD: &str = "minecraft:area_effect_cloud";

fn lingering(data: i16) -> ItemStack {
    stack(POTION, 1).with_damage(data)
}

/// What a cloud did, with the ticks since its potion was thrown.
#[derive(Debug, Default, PartialEq)]
struct Course {
    /// The potion's splash: tick, colour.
    broke: Vec<(u64, i32)>,
    /// Effects given to the player: tick, event, effect, amplifier, duration.
    effects: Vec<(u64, EnumsMobEffectPacketPayloadEvent, i32, i32, i32)>,
    /// The radii its viewers were told, in thousandths.
    radii: Vec<(u64, i64)>,
    removed: Option<u64>,
}

impl Course {
    fn read<'a>(
        packets: impl Iterator<Item = (u64, &'a McpePacketData)>,
        player: u64,
        cloud: &AddActorPacket,
    ) -> Self {
        let mut course = Self::default();
        for (tick, packet) in packets {
            match packet {
                McpePacketData::LevelEventPacket(e) if e.event_id == 2002 => {
                    course.broke.push((tick, e.data));
                }
                McpePacketData::MobEffectPacket(e)
                    if e.target_runtime_id.actor_runtime_id == player =>
                {
                    course.effects.push((
                        tick,
                        e.event_id,
                        e.effect_id,
                        e.effect_amplifier,
                        e.effect_duration_ticks,
                    ));
                }
                McpePacketData::SetActorDataPacket(data)
                    if data.target_runtime_id == cloud.target_runtime_id =>
                {
                    let radius = data.actor_data.data.iter().find_map(|row| {
                        match (&row.payload, row.id == ids::DATA_RADIUS) {
                            (DataItemEntryPayload::DataItemFloatPayload(v), true) => Some(v.value),
                            _ => None,
                        }
                    });
                    // BDS repeats the whole actor data after an `AddActor`.
                    if let Some(radius) = radius.filter(|_| data.actor_data.data.len() == 1) {
                        course.radii.push((tick, (radius * 1000.0) as i64));
                    }
                }
                McpePacketData::RemoveActorPacket(remove)
                    if remove.target_actor_id == cloud.target_actor_id =>
                {
                    course.removed = Some(tick);
                }
                _ => {}
            }
        }
        course
    }
}

/// The recorded night vision potion, thrown at the thrower's feet: broken
/// after three ticks of flight, five uses 40 ticks apart at a quarter of the
/// drunk 3600 ticks, the radius from 3 to 0.5, and the cloud gone when its
/// 600 ticks are over.
#[test]
fn a_lingering_cloud_runs_its_course_like_bds() {
    let records = records(RECORDED);
    let bds_cloud = &native(&records, CLOUD)[0];
    let mut bds = Course::read(
        records.iter().map(|r| (r.input, &r.packet)),
        BDS_PLAYER,
        bds_cloud,
    );
    // Told one tick after it happened (see the module documentation).
    bds.removed = bds.removed.map(|tick| tick - 1);
    assert_eq!((bds.effects.len(), bds.radii.len()), (5, 5));

    let mut h = server();
    look(&mut h, 0.0, 90.0);
    let mut sent = vec![use_item(&mut h, lingering(5))];
    while sent.len() <= bds.removed.unwrap() as usize + 5 {
        h.tick();
        sent.push(h.drain());
    }
    assert_same_actor(
        &added(&sent[0], POTION)[0],
        &native(&records, POTION)[0],
        1.0e-4,
        &[],
    );
    let cloud = &added(sent.iter().flatten(), CLOUD)[0];
    assert_same_actor(cloud, bds_cloud, 0.0, &[]);
    let ours = Course::read(
        sent.iter()
            .enumerate()
            .flat_map(|(tick, packets)| packets.iter().map(move |p| (tick as u64, p))),
        SESSION,
        cloud,
    );
    assert_eq!(ours, bds);
}

/// The two lingering potions of the throwables capture: poison at the feet
/// and water thrown ahead, whose cloud faces the way it flew and gives
/// nothing.
#[test]
fn thrown_lingering_potions_and_their_clouds_look_like_bds() {
    let records = records(THROWABLES);
    let (potions, clouds) = (native(&records, POTION), native(&records, CLOUD));
    assert_eq!((potions.len(), clouds.len()), (2, 2));
    for (index, (data, yaw, pitch)) in [(25, 0.0, 90.0), (0, -90.0, 0.0)].into_iter().enumerate() {
        let mut h = server();
        look(&mut h, yaw, pitch);
        let mut sent = use_item(&mut h, lingering(data));
        for _ in 0..60 {
            h.tick();
            sent.extend(h.drain());
        }
        assert_same_actor(&added(&sent, POTION)[0], &potions[index], 1.0e-4, &[]);
        let cloud = &added(&sent, CLOUD)[0];
        assert_same_actor(cloud, &clouds[index], 0.0, &[]);
        assert_eq!(cloud.rotation, clouds[index].rotation);
        let effects = sent
            .iter()
            .filter(|p| matches!(p, McpePacketData::MobEffectPacket(_)))
            .count();
        assert_eq!(effects > 0, data == 25, "{effects} effects from {data}");
    }
}

/// Mobs inside are affected too, each use takes from the radius, and an
/// actor outside it, above it or already served is left alone.
#[test]
fn a_cloud_affects_each_actor_inside_once_per_delay() {
    let mut h = server();
    // The thrower stands back.
    let player = h.player;
    h.world().get_mut::<Position>(player).unwrap().0 += DVec3::new(-4.0, 0.0, 0.0);
    let cow = |h: &mut Replay, at: DVec3| {
        spawn_mob(h.world(), "minecraft:cow", at, 0.0, SpawnCause::Spawned).unwrap()
    };
    let inside = cow(&mut h, DVec3::new(1.5, -60.0, 0.5));
    let above = cow(&mut h, DVec3::new(1.5, -56.0, 0.5));
    let outside = cow(&mut h, DVec3::new(0.5, -60.0, 4.4));
    let hold = |h: &mut Replay| {
        // Where they were put: no wandering, no falling.
        for (mob, at) in [
            (inside, DVec3::new(1.5, -60.0, 0.5)),
            (above, DVec3::new(1.5, -56.0, 0.5)),
            (outside, DVec3::new(0.5, -60.0, 4.4)),
        ] {
            h.world().get_mut::<Position>(mob).unwrap().0 = at;
        }
    };
    let potion = spawn_mob(
        h.world(),
        POTION,
        DVec3::new(0.5, -59.9, 0.5),
        0.0,
        SpawnCause::Spawned,
    )
    .unwrap();
    h.world()
        .entity_mut(potion)
        .insert(crate::entity::projectile::ProjectilePotion(25));
    let mut radius = Vec::new();
    for _ in 0..40 {
        hold(&mut h);
        h.tick();
        let clouds = actors(&mut h, CLOUD);
        let ids_of: Vec<u64> = clouds
            .iter()
            .map(|cloud| h.world().get::<RuntimeId>(*cloud).unwrap().0 as u64)
            .collect();
        radius.extend(h.drain().into_iter().filter_map(|packet| {
            match packet {
                McpePacketData::SetActorDataPacket(data)
                    if ids_of.contains(&data.target_runtime_id.actor_runtime_id) =>
                {
                    data.actor_data
                        .data
                        .iter()
                        .find_map(|row| match &row.payload {
                            DataItemEntryPayload::DataItemFloatPayload(v)
                                if row.id == ids::DATA_RADIUS =>
                            {
                                Some(v.value)
                            }
                            _ => None,
                        })
                }
                _ => None,
            }
        }));
    }
    let poisoned = |h: &mut Replay, mob: Entity| {
        h.world()
            .get::<Effects>(mob)
            .is_some_and(|effects| effects.has(EffectType::POISON))
    };
    assert!(poisoned(&mut h, inside));
    assert!(!poisoned(&mut h, above));
    assert!(!poisoned(&mut h, outside));
    assert_eq!(radius, [2.5], "one use in the first 40 ticks");
}

/// An instant effect acts at once and shows no `MobEffect`.
#[test]
fn a_harming_cloud_hurts() {
    let mut h = server();
    let player = h.player;
    look(&mut h, 0.0, 90.0);
    let mut sent = use_item(&mut h, lingering(23));
    for _ in 0..20 {
        h.tick();
        sent.extend(h.drain());
    }
    assert!(h.world().get::<Health>(player).unwrap().current < 20.0);
    assert!(
        !sent
            .iter()
            .any(|p| matches!(p, McpePacketData::MobEffectPacket(_)))
    );
}

/// A client that throws potions without end has 64 clouds at most, and does
/// not take them from anyone else.
#[test]
fn a_thrower_has_a_bounded_number_of_clouds() {
    let mut h = server();
    let player = h.player;
    let throw = |h: &mut Replay, owner: Option<Entity>| {
        let at = DVec3::new(2.5, -59.9, 2.5);
        let potion = spawn_mob(h.world(), POTION, at, 0.0, SpawnCause::Spawned).unwrap();
        h.world()
            .get_mut::<crate::entity::projectile::ProjectileFlight>(potion)
            .unwrap()
            .owner = owner;
    };
    throw(&mut h, None);
    for _ in 0..70 {
        throw(&mut h, Some(player));
    }
    for _ in 0..8 {
        h.tick();
    }
    assert!(actors(&mut h, POTION).is_empty(), "every potion broke");
    assert_eq!(actors(&mut h, CLOUD).len(), 1 + 64);
}
