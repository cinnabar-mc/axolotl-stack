//! Who a piston moves otherwise than the rest, against BDS 1.26.51
//! (`unastar-data/data/measured/mobs/pushed.json`, `pistons`): a bat and an NPC, a
//! shulker, a cushion, and an arrow or a trident that sticks in a block.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde_json::Value;

use super::facets::{Arena, block, floor};
use crate::entity::components::{GameMode, Health, Position, Velocity};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::projectile::Stuck;
use crate::entity::systems::BlockSource;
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

/// Slime before a piston that carries it into [`HEAD`]: where the head comes out.
fn slime(a: &mut Arena) -> IVec3 {
    // It would hold on to the ground under it.
    a.set_block(HEAD - IVec3::new(1, 1, 0), "minecraft:air");
    a.set_block(HEAD - IVec3::X, "minecraft:slime");
    HEAD - IVec3::X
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

/// On top of the head and before slime they move as the rest. BDS's slime also flings them,
/// a block in the same tick; that is `minecraft:slime`'s, not theirs.
#[test]
fn a_bat_and_an_npc_are_raised_and_pushed_by_slime_as_on_bds() {
    for kind in ["bat", "npc"] {
        let mut a = floor(505, Difficulty::Normal, GameMode::Creative);
        let bds = numbers(&recorded(kind, "from below"));
        let feet = HEAD.as_dvec3() + DVec3::new(0.5, bds[0], 0.5);
        let power = piston(&mut a, HEAD + IVec3::Y, IVec3::Y);
        let actor = still(&mut a, kind, feet);
        let ours = places(&mut a, actor, feet, power);
        assert_along(&format!("{kind} from below"), &ours, 1, &bds);

        let mut a = floor(506, Difficulty::Normal, GameMode::Creative);
        let bds = numbers(&recorded(kind, "by slime"));
        let feet = HEAD.as_dvec3() + DVec3::new(bds[0], 0.0, 0.5);
        let actor = still(&mut a, kind, feet);
        let head = slime(&mut a);
        let power = piston(&mut a, head, IVec3::X);
        let ours = places(&mut a, actor, feet, power);
        let pushed = ours[1].x - HEAD.as_dvec3().x;
        assert!(
            (pushed - (bds[1] - 1.0)).abs() < 2e-3,
            "{kind}: {ours:?}, BDS {bds:?}"
        );
    }
}

/// The head of another piston, at rest, ends a push and a walk alike.
#[test]
fn a_head_at_rest_stops_a_push_and_a_walk() {
    use crate::entity::solid::room;
    use crate::entity::systems::physics::move_aabb;
    use crate::registry::collision::Aabb;
    let mut a = floor(511, Difficulty::Normal, GameMode::Creative);
    a.set_block(HEAD + IVec3::X * 2, "minecraft:piston_arm_collision");
    let body = Aabb::from_feet(HEAD.as_dvec3() + DVec3::new(0.5, 0.0, 0.5), 0.9, 0.9);
    let way = DVec3::X * 3.0;
    let pushed = room(a.world(), body, way, &[]);
    let walked = move_aabb(a.world(), body, way, 0.0, true).moved;
    assert!((pushed.x - 1.05).abs() < 1e-6, "{pushed}");
    assert_eq!(pushed, walked);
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

/// Slime that lands in its cell leaves it there at first. It is hurt by it, and then it
/// goes.
#[test]
fn a_shulker_leaves_the_slime_in_its_cell_once_it_hurts() {
    let bds = numbers(&recorded("shulker", "by slime"));
    assert!(
        bds.len() >= 4 && bds.iter().all(|x| *x == bds[0]),
        "{bds:?}"
    );
    let mut a = floor(507, Difficulty::Normal, GameMode::Creative);
    let feet = HEAD.as_dvec3() + DVec3::new(bds[0], 0.0, 0.5);
    let shulker = still(&mut a, "shulker", feet);
    let health = 10_000.0;
    a.world().entity_mut(shulker).insert(Health::new(health));
    let head = slime(&mut a);
    let power = piston(&mut a, head, IVec3::X);
    change(&mut a, power, "minecraft:redstone_block");
    let mut lands = None;
    let mut hurts = None;
    let leaves = (0..2000).find(|tick| {
        a.ticks(1);
        if a.world().block_at(HEAD) == Some(block("minecraft:slime")) {
            lands.get_or_insert(*tick);
        }
        if a.world().get::<Health>(shulker).unwrap().current < health {
            hurts.get_or_insert(*tick);
        }
        a.feet(shulker) != feet
    });
    let (lands, hurts) = (lands.expect("the slime comes"), hurts.expect("it hurts"));
    let leaves = leaves.expect("it leaves");
    assert!(
        lands <= hurts && hurts < leaves,
        "comes {lands}, hurts {hurts}, leaves {leaves}"
    );
}

/// The first push that touches it breaks it: the head's, or that of the block before it.
#[test]
fn a_cushion_breaks_before_a_piston_as_on_bds() {
    for (way, z, dir) in [
        ("straight on", 0.5, IVec3::X),
        ("at its edge", 1.2, IVec3::X),
        ("from below", 0.5, IVec3::Y),
        ("by slime", 0.5, IVec3::X),
    ] {
        assert_eq!(recorded("cushion", way)[1], "gone", "{way}");
        let mut a = floor(503, Difficulty::Normal, GameMode::Creative);
        let above = dir.y;
        let feet = HEAD.as_dvec3() + DVec3::new(0.5, f64::from(above), z);
        let head = if way == "by slime" {
            slime(&mut a)
        } else {
            HEAD + IVec3::Y * above
        };
        let power = piston(&mut a, head, dir);
        let cushion = still(&mut a, "cushion", feet);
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

/// One that sticks where the push reaches it.
fn stuck(a: &mut Arena, kind: &str, feet: DVec3) -> Entity {
    let world = a.world();
    let identifier = format!("minecraft:{kind}");
    let shot = spawn_mob(world, &identifier, feet, 0.0, SpawnCause::Spawned)
        .unwrap_or_else(|error| panic!("{identifier}: {error}"));
    world.entity_mut(shot).insert(Stuck { since: 0 });
    shot
}

/// Before a head, beside it, before slime and on top of it they are pushed as the rest.
/// Two things differ, both told in their rows: BDS lets go of them in the tick of the
/// push, ours a tick later, so ours is up to a fifth of a block higher meanwhile; and on
/// BDS slime also flings the trident, which was in the air, by a block.
#[test]
fn an_arrow_and_a_trident_are_pushed_as_on_bds() {
    for (kind, flung) in [("arrow", 0.0), ("thrown_trident", 1.0)] {
        for (way, z) in [
            ("straight on", 0.5),
            ("at its edge", 1.2),
            ("by slime", 0.5),
        ] {
            let mut a = floor(508, Difficulty::Normal, GameMode::Creative);
            let mut bds = numbers(&recorded(kind, way));
            let feet = HEAD.as_dvec3() + DVec3::new(bds[0], 0.0, z);
            let head = if way == "by slime" {
                bds.truncate(2);
                bds[1] -= flung;
                slime(&mut a)
            } else {
                HEAD
            };
            let power = piston(&mut a, head, IVec3::X);
            let shot = stuck(&mut a, kind, feet);
            let ours = places(&mut a, shot, feet, power);
            assert_along(&format!("{kind} {way}"), &ours, 0, &bds);
        }
        let mut a = floor(509, Difficulty::Normal, GameMode::Creative);
        let bds = numbers(&recorded(kind, "from below"));
        let feet = HEAD.as_dvec3() + DVec3::new(0.5, bds[0], 0.5);
        let power = piston(&mut a, HEAD + IVec3::Y, IVec3::Y);
        let shot = stuck(&mut a, kind, feet);
        let ours = places(&mut a, shot, feet, power);
        for (ours, bds) in ours[1..].iter().zip(&bds[1..]).take(2) {
            let higher = ours.y - HEAD.as_dvec3().y - bds;
            assert!(
                (-2e-3..0.2).contains(&higher),
                "{kind} from below: {higher}"
            );
        }
        assert!(ours.len() > 2, "{kind} from below: {ours:?}");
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
            let shot = stuck(&mut a, kind, feet);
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

/// A trident that stands in the top of a block goes along when a piston pushes the block,
/// east and south otherwise than west and north, and sticks on: glass in place of the
/// block holds it, air lets it fall, unless it still touches the block behind.
#[test]
fn a_trident_goes_along_with_the_block_it_stands_in_as_on_bds() {
    let table: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/contraptions.json"
    )))
    .unwrap();
    let throws = &table["a trident in a pushed block"];
    let mut compared = 0;
    for (name, facing, way) in [
        ("east", 4, IVec3::X),
        ("west", 5, IVec3::NEG_X),
        ("south", 2, IVec3::Z),
        ("north", 3, IVec3::NEG_Z),
    ] {
        for throw in throws[name].as_array().unwrap() {
            // One was gone in the tick of the push, nobody knows why.
            let Some(bds) = throw[1].as_array() else {
                continue;
            };
            let place = throw[0].as_f64().unwrap();
            let what = format!("{name}, {place}");
            let mut a = floor(512, Difficulty::Normal, GameMode::Creative);
            let entry = BlockRegistry::vanilla()
                .get_by_name("minecraft:piston")
                .unwrap();
            let facing = StateValue::Int(facing);
            let piston = entry
                .with_state_value(entry.default_state_id, "facing_direction", facing)
                .unwrap();
            change(&mut a, HEAD, "minecraft:stone");
            set_block(a.world(), HEAD - way, piston, false);
            a.ticks(4);
            let along = way.abs().as_dvec3();
            let across = (DVec3::ONE - DVec3::Y - along) * 0.5;
            let feet = HEAD.as_dvec3() + DVec3::Y + along * place + across;
            let trident = stuck(&mut a, "thrown_trident", feet);
            a.ticks(2);
            assert_eq!(a.feet(trident), feet, "{what}: it stands there");

            change(&mut a, HEAD - way * 2, "minecraft:redstone_block");
            let mut gone = Vec::new();
            for tick in 1..=20 {
                a.ticks(1);
                let far = (a.feet(trident) - feet).dot(along);
                assert_eq!(a.feet(trident).y, feet.y, "{what}: it sticks on");
                if gone.last().map_or(0.0, |(_, last)| *last) != far {
                    gone.push((tick, far));
                }
            }
            assert_eq!(gone.len(), bds.len(), "{what}: {gone:?}, BDS {bds:?}");
            for (ours, bds) in gone.iter().zip(bds) {
                let off = ours.1 - bds[1].as_f64().unwrap();
                assert!(off.abs() < 1e-6, "{what}: {gone:?}, BDS {bds:?}");
                // From the first tick of the move on.
                let later = bds[0].as_i64().unwrap() - 4;
                assert_eq!(ours.0 - gone[0].0, later, "{what}: {gone:?}");
            }
            assert!(a.world().get::<Stuck>(trident).is_some(), "{what}");

            change(&mut a, HEAD + way, "minecraft:glass");
            a.ticks(15);
            assert_eq!(a.feet(trident).y, feet.y, "{what}: glass holds it");
            change(&mut a, HEAD + way, "minecraft:air");
            let falls = (1..=20).find(|_| {
                a.ticks(1);
                a.feet(trident).y < feet.y
            });
            // The air came at 35.
            let bds = throw[2].as_i64().map(|tick| tick - 35);
            assert_eq!(falls, bds, "{what}: when it falls");
            compared += 1;
        }
    }
    assert_eq!(compared, 55);
}
