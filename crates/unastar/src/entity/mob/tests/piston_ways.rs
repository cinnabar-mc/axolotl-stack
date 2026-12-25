//! Who a piston moves otherwise than the rest, against BDS 1.26.51
//! (`unastar-data/data/measured/mobs/pushed.json`, `pistons`): a bat and an NPC, a
//! shulker, a cushion, and an arrow or a trident that sticks in a block.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde_json::Value;

use super::facets::{Arena, block, floor};
use crate::entity::components::{GameMode, Position, Velocity};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::projectile::Stuck;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::world::rules::Difficulty;

/// The table's head comes out over the cell at its origin, ours over this one.
const HEAD: IVec3 = IVec3::new(2, 64, 0);

fn recorded(kind: &str, way: &str) -> Vec<Value> {
    let table: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/pushed.json"
    )))
    .unwrap();
    let rows = &table["pistons"][kind][way];
    rows.as_array()
        .unwrap_or_else(|| panic!("{kind}, {way}"))
        .clone()
}

fn numbers(rows: &[Value]) -> Vec<f64> {
    rows.iter().map_while(Value::as_f64).collect()
}

/// A grown `kind` without a mind of its own.
fn still(a: &mut Arena, kind: &str, feet: DVec3) -> Entity {
    let mob = a.adult(&format!("minecraft:{kind}"), feet);
    a.world().entity_mut(mob).remove::<MobBrain>();
    mob
}

/// Set a block as a command does: the circuit hears of it.
fn change(a: &mut Arena, pos: IVec3, name: &str) {
    set_block(a.world(), pos, block(name), false);
}

/// A piston whose head comes out into `head` along `way`, and the cell whose redstone
/// block lets it.
fn piston(a: &mut Arena, head: IVec3, way: IVec3) -> IVec3 {
    let facing = if way == IVec3::Y { 1 } else { 4 };
    let entry = BlockRegistry::vanilla()
        .get_by_name("minecraft:piston")
        .unwrap();
    let state = entry
        .with_state_value(
            entry.default_state_id,
            "facing_direction",
            StateValue::Int(facing),
        )
        .unwrap();
    set_block(a.world(), head - way, state, false);
    a.ticks(4);
    head - way - IVec3::X
}

/// Put `actor` at `feet` and let the piston go: each place it is at then.
fn places(a: &mut Arena, actor: Entity, feet: DVec3, power: IVec3) -> Vec<DVec3> {
    let world = a.world();
    world.get_mut::<Position>(actor).unwrap().0 = feet;
    world.get_mut::<Velocity>(actor).unwrap().0 = DVec3::ZERO;
    change(a, power, "minecraft:redstone_block");
    let mut places = vec![feet];
    for _ in 0..12 {
        a.ticks(1);
        let at = a.feet(actor);
        if at.distance(*places.last().unwrap()) > 1e-6 {
            places.push(at);
        }
    }
    places
}

fn assert_along(what: &str, places: &[DVec3], axis: usize, bds: &[f64]) {
    let base = HEAD.as_dvec3()[axis];
    let mut expected = bds.to_vec();
    expected.dedup();
    let mut ours: Vec<f64> = places.iter().map(|at| at[axis] - base).collect();
    ours.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let same = ours.len() == expected.len()
        && ours
            .iter()
            .zip(&expected)
            .all(|(a, b)| (a - b).abs() < 2e-3);
    assert!(same, "{what}: {ours:?}, BDS {expected:?}");
}

/// Straight in front of the head they are moved ahead as everybody; where it only brushes
/// them, out to the side.
#[test]
fn a_bat_and_an_npc_are_squeezed_aside_as_on_bds() {
    for kind in ["bat", "npc"] {
        for (way, z) in [("straight on", 0.5), ("at its edge", 1.2)] {
            let mut a = floor(501, Difficulty::Normal, GameMode::Creative);
            let bds = numbers(&recorded(kind, way));
            let feet = HEAD.as_dvec3() + DVec3::new(bds[0], 0.0, z);
            let actor = still(&mut a, kind, feet);
            let power = piston(&mut a, HEAD, IVec3::X);
            let ours = places(&mut a, actor, feet, power);
            assert_along(&format!("{kind} {way}"), &ours, 0, &bds);
            let aside = if way == "at its edge" {
                numbers(&recorded(kind, "aside"))
            } else {
                vec![z]
            };
            assert_along(&format!("{kind} {way}, aside"), &ours, 2, &aside);
        }
    }
}

/// A head that comes into its cell makes it jump a whole cell at once; one from below
/// sends it down into the piston, where it still is when the head is gone again.
#[test]
fn a_shulker_jumps_before_a_piston_as_on_bds() {
    for (way, dir, z) in [
        ("straight on", IVec3::X, 0.5),
        ("at its edge", IVec3::X, 1.5),
        ("from below", IVec3::Y, 0.5),
    ] {
        let mut a = floor(502, Difficulty::Normal, GameMode::Creative);
        let bds = numbers(&recorded("shulker", way));
        let axis = usize::from(dir == IVec3::Y);
        let head = if axis == 1 { HEAD + IVec3::Y } else { HEAD };
        let mut feet = HEAD.as_dvec3() + DVec3::new(0.5, 0.0, z);
        feet[axis] = HEAD.as_dvec3()[axis] + bds[0];
        let power = piston(&mut a, head, dir);
        let shulker = still(&mut a, "shulker", feet);
        a.ticks(2);
        assert_eq!(a.feet(shulker), feet, "{way}: it sits there");
        let ours = places(&mut a, shulker, feet, power);
        assert_along(&format!("shulker {way}"), &ours, axis, &bds);
        let there = *ours.last().unwrap();
        change(&mut a, power, "minecraft:air");
        a.ticks(12);
        assert_eq!(a.feet(shulker), there, "{way}: it stays");
    }
}

/// The first push that touches it breaks it: the head's, or that of the block before it.
#[test]
fn a_cushion_breaks_before_a_piston_as_on_bds() {
    for (way, z, pushed) in [
        ("straight on", 0.5, None),
        ("at its edge", 1.2, None),
        ("by slime", 0.5, Some("minecraft:slime")),
    ] {
        assert_eq!(recorded("cushion", way)[1], "gone", "{way}");
        let mut a = floor(503, Difficulty::Normal, GameMode::Creative);
        let feet = HEAD.as_dvec3() + DVec3::new(0.5, 0.0, z);
        let cushion = still(&mut a, "cushion", feet);
        let head = if let Some(pushed) = pushed {
            // Slime would hold on to the ground under it.
            a.set_block(HEAD - IVec3::new(1, 1, 0), "minecraft:air");
            a.set_block(HEAD - IVec3::X, pushed);
            HEAD - IVec3::X
        } else {
            HEAD
        };
        let power = piston(&mut a, head, IVec3::X);
        assert_eq!(a.feet(cushion), feet, "{way}: it lies there");
        change(&mut a, power, "minecraft:redstone_block");
        let gone = (0..12).any(|_| {
            a.ticks(1);
            a.world().get_entity(cushion).is_err()
        });
        assert!(gone, "{way}");
        let left: u32 = a.take_drops().iter().map(|(_, count)| count).sum();
        assert_eq!(left, 1, "{way}: its item");
    }
}

/// `at` rows of the table: the places from the tick the head comes out on.
fn stuck_at(kind: &str, way: &str) -> Vec<DVec3> {
    let rows = recorded(kind, way);
    let place = |row: &Value| {
        let at = numbers(row[2].as_array().unwrap());
        DVec3::new(at[0], at[1], at[2])
    };
    let after = rows.iter().filter(|row| row[0].as_u64() >= Some(24));
    after.map(place).collect()
}

/// It is moved clear of the block it sticks in, then pushed: between the head and a wall
/// it stays there, beside a head that comes up it rises, and falls when that is done.
#[test]
fn what_sticks_in_a_block_ends_clear_of_it_as_on_bds() {
    for kind in ["arrow", "thrown_trident"] {
        for (way, wall, dir, from) in [
            (
                "stuck in the wall opposite",
                IVec3::new(1, 1, 0),
                IVec3::X,
                DVec3::new(1.0, 1.5, 0.5),
            ),
            (
                "stuck in the block beside the head",
                IVec3::new(2, 1, 0),
                IVec3::Y,
                DVec3::new(2.0, 1.4236, 0.5),
            ),
        ] {
            let mut a = floor(504, Difficulty::Normal, GameMode::Creative);
            a.set_block(HEAD + wall, "minecraft:stone");
            let head = HEAD
                + if dir == IVec3::X {
                    IVec3::Y
                } else {
                    IVec3::new(1, 1, 0)
                };
            let power = piston(&mut a, head, dir);
            let feet = HEAD.as_dvec3() + from;
            let world = a.world();
            let identifier = format!("minecraft:{kind}");
            let shot = spawn_mob(world, &identifier, feet, 0.0, SpawnCause::Spawned)
                .unwrap_or_else(|error| panic!("{identifier}: {error}"));
            world.entity_mut(shot).insert(Stuck { since: 0 });
            let ours = places(&mut a, shot, feet, power);
            let bds = stuck_at(kind, way);
            assert!(ours.len() > bds.len().min(2), "{kind} {way}: {ours:?}");
            // Clear of the block, and as high as the head puts it. Ours falls a tick
            // after the push, BDS in the same.
            for (ours, bds) in ours[1..].iter().zip(&bds).take(2) {
                let off = *ours - HEAD.as_dvec3() - *bds;
                assert!(
                    off.x.abs() < 2e-3 && off.z.abs() < 2e-3,
                    "{kind} {way}: {off}"
                );
                assert!((-2e-3..0.11).contains(&off.y), "{kind} {way}: {off}");
            }
            let sticks = a.world().get::<Stuck>(shot).is_some();
            if dir == IVec3::X {
                assert_eq!(ours.len(), 2, "{kind} {way}: {ours:?}");
                assert!(sticks, "{kind} {way}: held");
            }
        }
    }
}
