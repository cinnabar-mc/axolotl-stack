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
use crate::server::game::blocks::set_block;
use crate::server::game::boots::LastStep;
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
    // Three blocks from the one it stands in.
    assert_eq!(frozen(&mut h), [7]);
    let beside = h.world().block_at(IVec3::new(5, 15, 3));
    assert_eq!(beside, Some(id("minecraft:frosted_ice")));

    let mut h = beside_a_pond();
    wear(&mut h, Enchantment::FrostWalker, 1);
    h.idle();
    assert_eq!(frozen(&mut h), [5, 6, 7]);
    // Corners, too: it is a square.
    for z in 6..=7 {
        for x in POND.0..=POND.1 {
            h.set_block(IVec3::new(x, 15, z), id("minecraft:water"));
        }
    }
    let player = h.player;
    h.world().entity_mut(player).remove::<LastStep>();
    h.idle();
    let corner = h.world().block_at(IVec3::new(7, 15, 7));
    assert_eq!(corner, Some(id("minecraft:frosted_ice")));

    let mut h = beside_a_pond();
    wear(&mut h, Enchantment::FrostWalker, 2);
    h.idle();
    assert_eq!(frozen(&mut h), [5, 6, 7, 8]);
}

/// The ice around a player that walks over a pool, block by block, for each
/// walk of `measured/technical/frost.json` (two sessions, the same ice).
#[test]
fn frost_walker_freezes_what_it_freezes_on_bds() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/frost.json"
    ))
    .unwrap();
    let registry = BlockRegistry::vanilla();
    let ice = registry.get_by_name("minecraft:frosted_ice").unwrap();
    let cases = fixture["cases"].as_object().unwrap();
    for (name, case) in cases {
        let level = match name.split(',').next().unwrap() {
            "Frost Walker I" => 1,
            "Frost Walker II" => 2,
            _ => 0,
        };
        let mut h = harness(Difficulty::Normal);
        // The corner of the pool, 13 wide and 17 long, beside the player's way.
        let corner = IVec3::new(-4, 15, -6);
        for (x, z) in (0..13).flat_map(|x| (0..17).map(move |z| (x, z))) {
            h.set_block(corner + IVec3::new(x, 0, z), id("minecraft:water"));
        }
        if level > 0 {
            wear(&mut h, Enchantment::FrostWalker, level);
        }
        let mut rows: Vec<_> = case["rows"].as_array().unwrap().iter().collect();
        rows.extend(case["only"][0].as_array().into_iter().flatten());
        rows.sort_by_key(|row| row[0].as_u64());
        let maps = rows.iter().filter(|row| row[1] == "ice").skip(1);
        let mut walked = 0;
        // It comes from two blocks before the pool; each new block has its map.
        for (step, map) in maps.enumerate() {
            let feet = corner + IVec3::new(6, 1, step as i32 - 2);
            h.put(feet.as_dvec3() + DVec3::new(0.5, 0.0, 0.5));
            h.idle();
            for x in 0..13 {
                let bds = map[2][x].as_str().unwrap().as_bytes();
                for (z, cell) in bds.iter().enumerate() {
                    let at = corner + IVec3::new(x as i32, 0, z as i32);
                    let state = h.world().block_at(at).unwrap();
                    let frozen = (ice.min_state_id..=ice.max_state_id).contains(&state);
                    assert_eq!(frozen, *cell != b'.', "{name}, step {step}: {x}, {z}");
                }
            }
            walked += 1;
        }
        assert_eq!(walked, if level > 0 { 8 } else { 0 }, "{name}");
    }
    assert_eq!(cases.len(), 5);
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
    assert_eq!(frozen(&mut h), [5, 6, 7, 8]);
}

#[test]
fn frosted_ice_melts_in_the_light_only() {
    for (time, melts) in [(NOON, true), (MIDNIGHT, false)] {
        let mut h = beside_a_pond();
        h.rules().do_daylight_cycle = false;
        // Only the light is asked about, not what a night's monsters do to the ice.
        h.rules().do_mob_spawning = false;
        set_time(h.world(), time);
        wear(&mut h, Enchantment::FrostWalker, 1);
        h.idle();
        assert_eq!(frozen(&mut h), [5, 6, 7]);
        let gone = (0..1_000).any(|_| {
            h.tick();
            frozen(&mut h).is_empty()
        });
        let left = frozen(&mut h);
        assert_eq!(gone, melts, "at {time}, with {left:?} left");
        if melts {
            assert_eq!(
                h.world().block_at(pond_cell(5)),
                Some(id("minecraft:water"))
            );
        }
    }
}

/// Ticks after which each of the 36 single blocks had cracked, the first of
/// them melted and the last was water, in both sessions of `recording`. They
/// were set in tick 10.
fn melting_on_bds(recording: &str) -> Vec<[u64; 4]> {
    let bds: serde_json::Value = serde_json::from_str(recording).unwrap();
    let case = &bds["cases"]["single blocks under the sky"];
    let sessions = case["only"].as_array().unwrap();
    sessions
        .iter()
        .map(|session| {
            let rows = case["rows"].as_array().unwrap().iter();
            let mut rows: Vec<(u64, &str)> = rows
                .chain(session.as_array().unwrap())
                .map(|row| (row[0].as_u64().unwrap() - 10, row[2].as_str().unwrap()))
                .collect();
            rows.sort_unstable();
            let first = |is: &dyn Fn(&str) -> bool| rows.iter().find(|row| is(row.1)).unwrap().0;
            [
                first(&|ice| ice.contains("1: ")),
                first(&|ice| !ice.contains("0: ")),
                first(&|ice| ice.contains("water")),
                first(&|ice| ice == "water: 36"),
            ]
        })
        .collect()
}

/// Four steps of 20 to 40 ticks, the first too, divided by `randomTickSpeed`
/// and rounded up; at 0 the ice stays.
#[test]
fn frosted_ice_melts_at_the_pace_of_bds() {
    let ice = BlockRegistry::vanilla()
        .get_by_name("minecraft:frosted_ice")
        .unwrap();
    let states = ice.min_state_id..=ice.max_state_id;
    let whole = ice.default_state_id;
    let cells: Vec<IVec3> = (0..36)
        .map(|cell| IVec3::new(-12 + 2 * (cell % 6), 15, -12 + 2 * (cell / 6)))
        .collect();
    let field = |speed: i32| {
        let mut h = harness(Difficulty::Normal);
        h.rules().do_daylight_cycle = false;
        h.rules()
            .set_value("randomTickSpeed", GameRuleValue::Int(speed))
            .unwrap();
        set_time(h.world(), NOON);
        h.idle();
        for cell in &cells {
            set_block(h.world(), *cell, whole, false);
        }
        h
    };
    for (speed, recording) in [
        (
            1,
            include_str!("../../../../../unastar-data/data/measured/technical/melting_1.json"),
        ),
        (
            20,
            include_str!("../../../../../unastar-data/data/measured/technical/melting_20.json"),
        ),
    ] {
        let mut h = field(speed);
        let mut ours = [0; 4];
        for tick in 1..=200 {
            h.tick();
            let now: Vec<u32> = cells
                .iter()
                .map(|cell| h.world().block_at(*cell).unwrap())
                .collect();
            let melted = now.iter().filter(|state| !states.contains(state)).count();
            let reached = [
                now.iter().any(|state| *state != whole),
                now.iter().all(|state| *state != whole),
                melted > 0,
                melted == now.len(),
            ];
            for (first, reached) in ours.iter_mut().zip(reached) {
                if reached && *first == 0 {
                    *first = tick;
                }
            }
        }
        let (least, most) = (20u64.div_ceil(speed as u64), 40u64.div_ceil(speed as u64));
        let bds = melting_on_bds(recording);
        assert_eq!(bds.len(), 2);
        for [cracks, cracked, melts, water] in bds.into_iter().chain([ours]) {
            // A tick between the order to set the ice and the ice.
            assert!((least..=most).contains(&cracks), "{speed}: {cracks}");
            assert!((least..=most + 1).contains(&cracked), "{speed}: {cracked}");
            assert!((4 * least..=4 * most).contains(&melts), "{speed}: {melts}");
            assert!(
                (4 * least..=4 * most + 1).contains(&water),
                "{speed}: {water}"
            );
        }
    }
    let mut h = field(0);
    h.ticks(600);
    let stays = |h: &mut Harness| {
        cells
            .iter()
            .all(|cell| h.world().block_at(*cell) == Some(whole))
    };
    assert!(stays(&mut h));
    h.rules()
        .set_value("randomTickSpeed", GameRuleValue::Int(4096))
        .unwrap();
    h.ticks(20);
    assert!(!stays(&mut h), "a random tick wakes it");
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
