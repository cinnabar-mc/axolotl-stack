//! Doors under a real server: opened by a click and by redstone they collide
//! the same, and a player walks through one without being corrected.

use super::authority::copy_feet;
use super::*;
use crate::entity::player_life::authority::PlayerMotion;
use crate::entity::systems::physics::collect_block_boxes;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, StateValue};
use crate::registry::collision::{Aabb, block_collision_boxes};
use crate::server::game::{block_use, blocks as game_blocks};
use unastar_rules::movement::Controls;

/// The door block `entry` with these states.
fn door(entry: &BlockEntry, facing: &'static str, upper: bool, open: bool, hinge: bool) -> u32 {
    [
        ("minecraft:cardinal_direction", StateValue::Str(facing)),
        ("upper_block_bit", StateValue::Byte(u8::from(upper))),
        ("open_bit", StateValue::Byte(u8::from(open))),
        ("door_hinge_bit", StateValue::Byte(u8::from(hinge))),
    ]
    .into_iter()
    .fold(entry.default_state_id, |state, (property, value)| {
        entry.with_state_value(state, property, value).unwrap()
    })
}

/// Put a closed door at `pos` as BDS places it: the hinge on the upper half.
fn place(h: &mut Harness, entry: &BlockEntry, facing: &'static str, hinge: bool, pos: IVec3) {
    let upper = door(entry, facing, true, false, hinge);
    let lower = door(entry, facing, false, false, false);
    game_blocks::write_block(h.world(), pos + IVec3::Y, upper, false);
    game_blocks::write_block(h.world(), pos, lower, false);
}

/// The boxes bodies collide with in the block at `pos`, block-local.
fn collision(h: &mut Harness, pos: IVec3) -> Vec<Aabb> {
    let min = pos.as_dvec3();
    let mut boxes = Vec::new();
    collect_block_boxes(h.world(), Aabb::new(min, min + DVec3::ONE), &mut boxes);
    boxes.into_iter().map(|b| b.offset(-min)).collect()
}

/// Every door, facing and hinge: both halves collide as the BDS shape of the
/// whole door, closed, opened by a click on either half and opened by a
/// redstone block beside it. A click does not open an iron door.
#[test]
fn doors_opened_by_hand_and_by_redstone_collide_the_same() {
    let mut h = harness(Difficulty::Peaceful);
    let player = h.player;
    let registry = BlockRegistry::vanilla();
    let redstone = registry
        .default_state_id_by_name("minecraft:redstone_block")
        .unwrap();
    // One door of each facing and hinge in a row, three blocks apart.
    let row: Vec<(IVec3, &'static str, bool)> = ["north", "south", "east", "west"]
        .into_iter()
        .flat_map(|facing| [(facing, false), (facing, true)])
        .zip(0..)
        .map(|((facing, hinge), i)| (IVec3::new(3 * i - 12, GROUND as i32, 9), facing, hinge))
        .collect();
    let mut checked = 0;
    for entry in registry.iter().filter(|entry| {
        entry
            .state_value(entry.min_state_id, "door_hinge_bit")
            .is_some()
    }) {
        let name = entry.string_id.as_str();
        let iron = name == "minecraft:iron_door";
        for &(pos, facing, hinge) in &row {
            place(&mut h, entry, facing, hinge, pos);
        }
        let check = |h: &mut Harness, open: bool, how: &str| {
            for &(pos, facing, hinge) in &row {
                let mut panel = Vec::new();
                block_collision_boxes(door(entry, facing, false, open, hinge), &mut panel);
                for half in [pos, pos + IVec3::Y] {
                    assert_eq!(
                        collision(h, half),
                        panel,
                        "{name} {facing} hinge {hinge} {how}, at {half}"
                    );
                }
            }
        };
        let click = |h: &mut Harness| {
            for &(pos, _, hinge) in &row {
                let clicked = if hinge { pos + IVec3::Y } else { pos };
                let used = block_use::used(h.world(), player, clicked);
                assert_eq!(used, (!iron).then_some(false), "{name}");
            }
        };
        check(&mut h, false, "placed");
        click(&mut h);
        check(&mut h, !iron, "clicked");
        click(&mut h);
        check(&mut h, false, "clicked twice");
        for (block, open) in [(redstone, true), (*blocks::AIR, false)] {
            for &(pos, ..) in &row {
                game_blocks::set_block(h.world(), pos + IVec3::X, block, false);
            }
            h.ticks(5);
            check(&mut h, open, "by redstone");
        }
        checked += 1;
    }
    assert_eq!(checked, 22);
}

/// A survival player walks straight through a door it opened by hand, on the
/// inputs a client that sees the door open sends: the server's copy follows
/// them and corrects nothing. The upper half used to stop the copy at head
/// height. The same inputs into the closed door are corrected.
#[test]
fn a_player_walks_through_a_door_opened_by_hand() {
    let entry = BlockRegistry::vanilla()
        .get_by_name("minecraft:wooden_door")
        .unwrap();
    for (open, hinge) in [(true, false), (true, true), (false, false)] {
        let mut h = harness_sized(Difficulty::Peaceful, 4, 4);
        let player = h.player;
        let start = h.feet();
        h.put(start);
        h.idle();
        h.idle();
        // The walk south from where the player stands over open ground; an
        // open panel of a door facing west stands beside it.
        let mut client = h.world().get::<PlayerMotion>(player).unwrap().body;
        let controls = Controls {
            forward: 1.0,
            ..Default::default()
        };
        let inputs: Vec<_> = (1..=40)
            .map(|tick| h.predict(&mut client, &controls, tick))
            .collect();
        let [x, y, z] = client.feet.map(f64::from);
        let end = DVec3::new(x, y, z);
        let pos = start.floor().as_ivec3() + IVec3::Z * 3;
        assert!(
            end.z > f64::from(pos.z) + 2.0,
            "the walk goes past the door"
        );

        place(&mut h, entry, "west", hinge, pos);
        if open {
            assert_eq!(block_use::used(h.world(), player, pos), Some(false));
        }
        h.drain();
        let mut corrected = 0;
        for input in inputs {
            h.route(input);
            h.tick();
            corrected += corrections(h.drain()).len();
        }
        let copy = copy_feet(&mut h);
        if open {
            assert_eq!(corrected, 0, "hinge {hinge}: copy at {copy}");
            assert!(copy.distance(end) < 1.0e-4, "hinge {hinge}: copy at {copy}");
        } else {
            assert!(corrected > 0, "copy at {copy}");
            assert!(copy.z < f64::from(pos.z), "copy at {copy}");
        }
    }
}
