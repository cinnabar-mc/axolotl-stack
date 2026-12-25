//! Ender pearls, lingering potions and their clouds, wind charges, firework
//! rockets and eyes of ender, used through the server and compared with BDS
//! 1.26.51 where it was recorded.
//!
//! `testdata/bds-throwables.jsonl` is described in `throw_tests`; it holds
//! the `AddActor` of every actor its script threw. `bds-ender-pearl.jsonl`,
//! `bds-lingering-cloud.jsonl` and `bds-rockets.jsonl` are cut from three
//! client-diff recordings of BDS 1.26.51 (`item-use-ranged` and
//! `item-use-lingering` of 2026-10-29, `itemuses-elytra-2` of 2026-10-30, a
//! superflat world on easy): what BDS sent about the thrown actors and what
//! they did to the player, without the player's own state resends. `input`
//! is the server tick, from the arrival times at 50 ms a tick.
//!
//! What is thrown is announced one tick after the use, and its own ticks count
//! from there (`entity::births`).

mod cloud;
mod eye;
mod pearl;
mod rocket;
mod wind;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::Vec3;
use jolyne::valentine::{AddActorPacket, McpePacketData, actor_data_i_ds as ids};

use super::{ItemUseQueue, UseRequest};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{Position, Rotation};
use crate::entity::mob::{MobKind, MobRegistry};
use crate::item::ItemStack;
use crate::server::game::capture_replay::{Record, Replay, records};
use crate::world::rules::{Difficulty, GameRules};

const THROWABLES: &str = include_str!("../testdata/bds-throwables.jsonl");

/// The replay server on easy, without natural spawns and healing.
fn server() -> Replay {
    let mut h = Replay::with_difficulty(Difficulty::Easy);
    let mut rules = h.world().resource_mut::<GameRules>();
    rules.do_mob_spawning = false;
    rules.natural_regeneration = false;
    h.select(0);
    h
}

fn look(h: &mut Replay, yaw: f32, pitch: f32) {
    let player = h.player;
    *h.world().get_mut::<Rotation>(player).unwrap() = Rotation {
        pitch,
        yaw,
        head_yaw: yaw,
    };
}

/// Hold `stack` and use it in the air: the packets of that tick and the next,
/// which announces what it threw.
fn use_item(h: &mut Replay, stack: ItemStack) -> Vec<McpePacketData> {
    h.put(0, stack);
    use_held(h)
}

fn use_held(h: &mut Replay) -> Vec<McpePacketData> {
    let mut sent = click(h);
    h.tick();
    sent.extend(h.drain());
    sent
}

/// Use what is held in the air: the packets of that tick.
fn click(h: &mut Replay) -> Vec<McpePacketData> {
    let player = h.player;
    h.world()
        .resource_mut::<ItemUseQueue>()
        .0
        .push((player, UseRequest::UseAir));
    h.tick();
    h.drain()
}

fn feet(h: &mut Replay) -> DVec3 {
    let player = h.player;
    h.world().get::<Position>(player).unwrap().0 - DVec3::Y * PLAYER_EYE_HEIGHT
}

/// The live actors of `identifier`.
fn actors(h: &mut Replay, identifier: &str) -> Vec<Entity> {
    let world = h.world();
    world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .filter(|(_, kind)| kind.0.identifier.as_ref() == identifier)
        .map(|(actor, _)| actor)
        .collect()
}

fn vec3(v: &Vec3) -> DVec3 {
    DVec3::new(f64::from(v.x), f64::from(v.y), f64::from(v.z))
}

/// The `AddActor`s of `identifier` in `packets`.
fn added<'a>(
    packets: impl IntoIterator<Item = &'a McpePacketData>,
    identifier: &str,
) -> Vec<AddActorPacket> {
    packets
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::AddActorPacket(add) if &*add.actor_type == identifier => {
                Some(AddActorPacket::clone(add))
            }
            _ => None,
        })
        .collect()
}

/// The level sounds in `packets`: name, position and the actor they name.
fn sounds(packets: &[McpePacketData]) -> Vec<(String, DVec3, i64)> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(s) => Some((
                s.sound_event.to_string(),
                vec3(&s.position),
                s.actor_unique_id,
            )),
            _ => None,
        })
        .collect()
}

/// BDS's `AddActor`s of `identifier` in a fixture.
fn native(records: &[Record], identifier: &str) -> Vec<AddActorPacket> {
    added(records.iter().map(|record| &record.packet), identifier)
}

/// Our `AddActor` is BDS's: actor data, attributes, properties and head and
/// body yaw the same, position within a hundredth and velocity within
/// `speed` (its rotation follows from the velocity). The
/// actor data rows that name an actor (its owner, a rocket's player) are
/// compared by whether they name one, since ids differ between servers;
/// `apart` rows are left to the caller.
fn assert_same_actor(ours: &AddActorPacket, bds: &AddActorPacket, speed: f64, apart: &[u32]) {
    use jolyne::valentine::types::DataItemEntryPayload::DataItemInt64Payload;
    let rows = |add: &AddActorPacket| {
        let mut rows = add.actor_data.data.clone();
        rows.retain(|row| !apart.contains(&row.id));
        for row in &mut rows {
            if [ids::OWNER, ids::CUSTOM_DISPLAY].contains(&row.id)
                && let DataItemInt64Payload(id) = &mut row.payload
            {
                id.value = i64::from(id.value != -1);
            }
        }
        rows
    };
    assert_eq!(ours.actor_type, bds.actor_type);
    assert_eq!(rows(ours), rows(bds), "{}: actor data", bds.actor_type);
    assert_eq!(ours.attributes_list, bds.attributes_list);
    assert_eq!(ours.synched_properties, bds.synched_properties);
    assert_eq!(ours.y_head_rotation, bds.y_head_rotation);
    assert_eq!(ours.y_body_rotation, bds.y_body_rotation);
    let (at, there) = (vec3(&ours.position), vec3(&bds.position));
    assert!(at.distance(there) < 0.01, "at {at}, BDS {there}");
    let (v, w) = (vec3(&ours.velocity), vec3(&bds.velocity));
    assert!(v.distance(w) <= speed, "velocity {v}, BDS {w}");
}

/// Decision 0094: every projectile and free actor BDS was seen to spawn has
/// no attributes, so the ones it was not seen to spawn get none either.
#[test]
fn no_projectile_bds_spawned_has_attributes() {
    let mut h = server();
    let registry = h.world().resource::<MobRegistry>().clone();
    let seen: Vec<&str> = unastar_data::actor_wire::vanilla()
        .observations
        .iter()
        .filter(|row| {
            registry
                .get(&row.identifier)
                .is_some_and(|archetype| archetype.projectile)
        })
        .inspect(|row| assert!(row.attributes.is_empty(), "{}", row.identifier))
        .map(|row| row.identifier.as_str())
        .collect();
    assert!(seen.len() >= 8, "{seen:?}");
    for unseen in [
        "minecraft:ender_pearl",
        "minecraft:lingering_potion",
        "minecraft:area_effect_cloud",
        "minecraft:eye_of_ender_signal",
        "minecraft:ominous_item_spawner",
        "minecraft:breeze_wind_charge_projectile",
    ] {
        let archetype = registry.get(unseen);
        assert!(
            archetype.is_some_and(|a| a.projectile && a.attribute_seed.is_empty()),
            "{unseen}: {:?}",
            registry.unsupported_reason(unseen)
        );
    }
}

/// A cloud or an eye no item made, summoned or restored, ends at once, and a
/// summoned rocket when its time is over: nothing stays for good.
#[test]
fn free_actors_no_item_made_end() {
    use crate::entity::mob::{SpawnCause, spawn_mob};
    let mut h = server();
    let kinds = [
        "minecraft:area_effect_cloud",
        "minecraft:eye_of_ender_signal",
        "minecraft:fireworks_rocket",
        "minecraft:ominous_item_spawner",
    ];
    for kind in kinds {
        for cause in [SpawnCause::Spawned, SpawnCause::Loaded] {
            let at = DVec3::new(2.5, -58.0, 2.5);
            spawn_mob(h.world(), kind, at, 0.0, cause).unwrap();
        }
    }
    h.tick();
    assert!(actors(&mut h, kinds[0]).is_empty());
    assert!(actors(&mut h, kinds[1]).is_empty());
    assert!(actors(&mut h, kinds[3]).is_empty());
    assert_eq!(actors(&mut h, kinds[2]).len(), 2);
    for _ in 0..22 {
        h.tick();
    }
    assert!(actors(&mut h, kinds[2]).is_empty());
}

/// `collision_box`, `physics` and `type_family` of the actors this change
/// made spawnable: their actor data has the box and flags of their
/// definitions, and they belong to its families.
#[test]
fn new_thrown_actors_have_their_boxes_and_families() {
    use crate::entity::definition::metadata::EntityMetadata;
    use crate::entity::mob::events::is_family;
    use crate::entity::mob::{SpawnCause, spawn_mob};
    use jolyne::valentine::types::DataItemEntryPayload::{
        DataItemFloatPayload, DataItemInt64Payload,
    };
    let mut h = server();
    for (actor, size, families) in [
        ("ender_pearl", 0.25, &["ender_pearl"][..]),
        ("lingering_potion", 0.25, &["lingering_potion"]),
        ("fireworks_rocket", 0.25, &["fireworks_rocket"]),
        ("eye_of_ender_signal", 0.25, &[]),
        (
            "wind_charge_projectile",
            0.3125,
            &["wind_charge", "wind_charge_projectile"],
        ),
        (
            "breeze_wind_charge_projectile",
            0.3125,
            &["wind_charge", "breeze_wind_charge_projectile"],
        ),
        ("llama_spit", 0.31, &["llama_spit"]),
        ("fireball", 1.0, &["fireball"]),
        ("small_fireball", 0.31, &["small_fireball"]),
    ] {
        let id = format!("minecraft:{actor}");
        let at = DVec3::new(2.5, -58.0, 2.5);
        let actor = spawn_mob(h.world(), &id, at, 0.0, SpawnCause::Spawned).unwrap();
        let world = h.world();
        let metadata = world.get::<EntityMetadata>(actor).unwrap();
        for row in [ids::RESERVED_053, ids::RESERVED_054] {
            assert!(
                matches!(metadata.get(row), Some(DataItemFloatPayload(v)) if v.value == size),
                "{id}: {:?}",
                metadata.get(row)
            );
        }
        let Some(DataItemInt64Payload(flags)) = metadata.get(ids::RESERVED_0) else {
            panic!("{id} has no flags");
        };
        for flag in [
            jolyne::valentine::actor_flags::HAS_GRAVITY,
            jolyne::valentine::actor_flags::HAS_COLLISION,
        ] {
            assert!(flags.value & (1 << flag) != 0, "{id}: flag {flag}");
        }
        for family in families {
            assert!(is_family(world, actor, family), "{id}: {family}");
        }
        assert_eq!(is_family(world, actor, "projectile"), !families.is_empty());
        world.despawn(actor);
    }
}
