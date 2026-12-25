//! What enchanted boots do to the ground a player walks on: Frost Walker's ice
//! and how it melts, and the wear of Soul Speed.

use unastar_rules::ids::Enchantment;
use unastar_rules::movement::Controls;

use super::*;
use crate::entity::components::ArmourInventory;
use crate::entity::player_life::authority::PlayerMotion;
use crate::item::enchant::{durability_damage, with_enchantments};
use crate::item::test_support::stack;
use crate::registry::BlockRegistry;
use crate::world::clock::set_time;

const NOON: i64 = 6_000;
const MIDNIGHT: i64 = 18_000;

fn id(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(name)
        .expect(name)
}

fn wear(h: &mut Harness, enchantment: Enchantment, level: u8) {
    let boots = with_enchantments(&stack("minecraft:diamond_boots", 1), [(enchantment, level)]);
    let player = h.player;
    let mut armour = h.world().get_mut::<ArmourInventory>(player).unwrap();
    armour.set_slot(3, boots).unwrap();
}

/// The player stands: the first input of one that joined or was put somewhere
/// starts at rest and only then falls onto the ground, as a client's does.
fn stand(h: &mut Harness) {
    h.idle();
    assert!(h.idle(), "it stands");
}

/// A pond let into the platform beside the player, its first and last cell on x.
const POND: (i32, i32) = (5, 9);

fn pond_cell(x: i32) -> IVec3 {
    IVec3::new(x, 15, 4)
}

fn beside_a_pond() -> Harness {
    let mut h = harness(Difficulty::Normal);
    for x in POND.0..=POND.1 {
        for z in 3..=5 {
            h.set_block(IVec3::new(x, 15, z), id("minecraft:water"));
        }
    }
    stand(&mut h);
    h
}

/// Which cells of the pond's middle row are frosted.
fn frozen(h: &mut Harness) -> Vec<i32> {
    let ice = BlockRegistry::vanilla()
        .get_by_name("minecraft:frosted_ice")
        .unwrap();
    let states = ice.min_state_id..=ice.max_state_id;
    let is_ice = |h: &mut Harness, x| {
        let state = h.world().block_at(pond_cell(x)).unwrap();
        states.contains(&state)
    };
    (POND.0..=POND.1).filter(|&x| is_ice(h, x)).collect()
}

#[test]
fn frost_walker_freezes_the_water_around_a_walker() {
    let mut h = beside_a_pond();
    h.idle();
    assert!(frozen(&mut h).is_empty(), "bare feet");
    wear(&mut h, Enchantment::FrostWalker, 1);
    // Water somebody is in, or with something on it, stays.
    let cow = DVec3::new(6.5, 15.0, 4.5);
    spawn_mob(h.world(), "minecraft:cow", cow, 0.0, SpawnCause::Spawned).unwrap();
    h.set_block(pond_cell(5) + IVec3::Y, id("minecraft:waterlily"));
    h.idle();
    // Three blocks from the feet at 4.5.
    assert!(frozen(&mut h).is_empty());
    let beside = h.world().block_at(IVec3::new(5, 15, 3));
    assert_eq!(beside, Some(id("minecraft:frosted_ice")));

    let mut h = beside_a_pond();
    wear(&mut h, Enchantment::FrostWalker, 1);
    h.idle();
    assert_eq!(frozen(&mut h), [5, 6]);
    let mut h = beside_a_pond();
    wear(&mut h, Enchantment::FrostWalker, 2);
    h.idle();
    assert_eq!(frozen(&mut h), [5, 6, 7]);
}

/// In the air nobody freezes water, whatever the client says of the ground.
#[test]
fn frost_walker_needs_the_ground() {
    use EnumsPlayerAuthInputPacketPayloadInputData::Verticalcollision;
    let mut h = beside_a_pond();
    h.put(HOME + DVec3::Y * 0.9);
    h.idle();
    h.idle();
    wear(&mut h, Enchantment::FrostWalker, 2);
    // It falls, its feet still in the cell over the water's level.
    let player = h.player;
    let mut body = h.world().get::<PlayerMotion>(player).unwrap().body;
    let mut input = h.predict(&mut body, &Controls::default(), 0);
    assert!(!input.input_data.contains(&Verticalcollision));
    input.input_data.push(Verticalcollision);
    h.route(input);
    h.tick();
    let feet = h.feet().y;
    assert!((GROUND + 0.2..GROUND + 0.9).contains(&feet), "at {feet}");
    assert!(frozen(&mut h).is_empty());
    assert!((0..20).any(|_| h.idle()), "it lands");
    assert_eq!(frozen(&mut h), [5, 6, 7]);
}

#[test]
fn frosted_ice_melts_in_the_light_only() {
    for (time, melts) in [(NOON, true), (MIDNIGHT, false)] {
        let mut h = beside_a_pond();
        h.rules().do_daylight_cycle = false;
        set_time(h.world(), time);
        wear(&mut h, Enchantment::FrostWalker, 1);
        h.idle();
        assert_eq!(frozen(&mut h), [5, 6]);
        let gone = (0..1_000).any(|_| {
            h.tick();
            frozen(&mut h).is_empty()
        });
        assert_eq!(gone, melts, "at {time}");
        if melts {
            assert_eq!(
                h.world().block_at(pond_cell(5)),
                Some(id("minecraft:water"))
            );
        }
    }
}

#[test]
fn soul_speed_wears_the_boots_on_soul_ground_only() {
    for (ground, wears) in [("minecraft:soul_soil", true), ("minecraft:stone", false)] {
        let mut h = harness(Difficulty::Normal);
        for x in 3..=4 {
            h.set_block(IVec3::new(x, 15, 4), id(ground));
        }
        wear(&mut h, Enchantment::SoulSpeed, 3);
        for step in 0..200 {
            h.put(HOME - DVec3::X * f64::from(step % 2));
            stand(&mut h);
        }
        let player = h.player;
        let armour = h.world().get::<ArmourInventory>(player).unwrap();
        let worn = durability_damage(armour.boots());
        // One in 25 of 200 blocks.
        assert_eq!((1..=24).contains(&worn), wears, "{ground}: {worn}");
        assert!(wears || worn == 0, "{ground}: {worn}");
    }
}
