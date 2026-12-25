//! What the world generators leave standing is still standing after a change
//! beside it: worlds that exist must not come apart at a touch.

use glam::IVec3;
use unastar_noise::features::survival::facing_of;
use unastar_noise::features::{Direction, JavaBlock, JavaState};
use unastar_noise::java_blocks::JAVA_TO_BEDROCK;

use super::support::{self, Face, full_face_holds};
use super::tests::{Cell, describe, state};
use super::{NEIGHBOURS, UpdateTarget};
use crate::registry::BlockRegistry;
use crate::world::chunk::BlockStateSpace;

const FACES: [(Direction, Face); 6] = [
    (Direction::Down, Face::Down),
    (Direction::Up, Face::Up),
    (Direction::North, Face::North),
    (Direction::South, Face::South),
    (Direction::West, Face::West),
    (Direction::East, Face::East),
];

fn bedrock(java: JavaState) -> u32 {
    BlockStateSpace::Java.to_bedrock(u32::from(java.0))
}

fn name(state: u32) -> &'static str {
    let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
    &entry.string_id
}

fn block(name: &str) -> u32 {
    state(&format!("minecraft:{name}"), &serde_json::json!({}))
}

/// Every state of a Java block.
fn states(name: &str) -> impl Iterator<Item = JavaState> {
    let def = JavaBlock::by_name(&format!("minecraft:{name}"))
        .expect(name)
        .def();
    (def.first_state..def.first_state + def.state_count).map(JavaState)
}

/// The Java-style generator sets plants on the faces Java calls sturdy: each of
/// them holds a plant here, mud and soul sand with their lower tops too.
#[test]
fn every_face_java_calls_sturdy_holds_a_plant() {
    // BDS keeps nothing on a full snow layer (`surfaces.json`), and no
    // generator leaves a piston extended.
    const REFUSED: [&str; 3] = [
        "minecraft:snow_layer",
        "minecraft:piston_arm_collision",
        "minecraft:sticky_piston_arm_collision",
    ];
    let blocks = Cell::new();
    let mut checked = 0;
    for id in 0..JAVA_TO_BEDROCK.len() {
        let java = JavaState(u16::try_from(id).unwrap());
        let holder = bedrock(java);
        if REFUSED.contains(&name(holder)) {
            continue;
        }
        for (direction, face) in FACES {
            if java.is_face_sturdy(direction) {
                assert!(
                    full_face_holds(&blocks, holder, face),
                    "{java} lets go on its {face:?} side"
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 30_000, "{checked}");
}

/// Put `plant` and what it needs around it as a generator does, without block
/// updates; then change all six blocks beside it and expect it to stay, and to
/// have what it needs: coral plants are only asked that, five ticks later.
fn stays(plant: u32, around: &[(IVec3, u32)]) {
    let mut cell = Cell::new();
    for &(at, block) in around {
        cell.write(at, block);
    }
    cell.write(IVec3::ZERO, plant);
    let stone = block("stone");
    for at in NEIGHBOURS {
        let before = cell.get(at);
        if !around.iter().any(|(needed, _)| *needed == at) {
            cell.set(at, stone, true);
        }
        cell.set(at, before, true);
        let on: Vec<String> = around.iter().map(|(_, block)| describe(*block)).collect();
        assert!(
            cell.popped.is_empty() && name(cell.get(IVec3::ZERO)) == name(plant),
            "{} on {on:?} went at a change at {at}",
            describe(plant)
        );
    }
    let left = cell.get(IVec3::ZERO);
    let entry = BlockRegistry::vanilla().get_by_runtime_id(left).unwrap();
    assert!(
        support::stays(&cell, IVec3::ZERO, entry, left),
        "{} has nothing to stand on",
        describe(left)
    );
}

const CORALS: [&str; 5] = ["tube", "brain", "bubble", "fire", "horn"];

/// The water plants and reefs of both generators on the floors they use: the
/// sea floor, the mud of a mangrove swamp, soul sand, and the slabs, stairs and
/// chests of a ruin, which the Bedrock-style generator plants on too.
#[test]
fn generated_water_plants_and_reefs_stay() {
    const FLOORS: [&str; 9] = [
        "sand",
        "gravel",
        "clay",
        "dirt",
        "stone",
        "mud",
        "soul_sand",
        "prismarine",
        "tube_coral_block",
    ];
    let [lower, upper] = ["lower", "upper"].map(|half| {
        let tall = JavaBlock::by_name("minecraft:tall_seagrass").unwrap();
        bedrock(tall.default_state().with("half", half))
    });
    let plants = ["kelp", "kelp_plant", "seagrass"];
    for floor in FLOORS
        .into_iter()
        .chain(["oak_slab", "oak_stairs", "chest"])
    {
        let floor = (IVec3::NEG_Y, block(floor));
        for plant in plants.into_iter().flat_map(states) {
            stays(bedrock(plant), &[floor]);
        }
        stays(lower, &[floor, (IVec3::Y, upper)]);
        stays(upper, &[(IVec3::NEG_Y, lower)]);
    }
    // Regions merged by the Bedrock-style generator leave kelp on seagrass.
    stays(block("kelp"), &[(IVec3::NEG_Y, block("seagrass"))]);
    for coral in CORALS
        .iter()
        .flat_map(|c| [(*c).to_owned(), format!("dead_{c}")])
    {
        for floor in FLOORS {
            let floor = (IVec3::NEG_Y, block(floor));
            for form in ["coral", "coral_fan"] {
                for plant in states(&format!("{coral}_{form}")) {
                    stays(bedrock(plant), &[floor]);
                }
            }
        }
        for fan in states(&format!("{coral}_coral_wall_fan")) {
            let behind = facing_of(fan).unwrap().opposite();
            let (_, side) = FACES.into_iter().find(|(d, _)| *d == behind).unwrap();
            stays(bedrock(fan), &[(side.offset(), block("brain_coral_block"))]);
        }
    }
}

/// The hanging and climbing plants, dripstone, dripleaves, cocoa and moss of the
/// caves, the nether and the trees.
#[test]
fn generated_plants_on_land_stay() {
    /// Plants, the side they are held on, and what the generators hold them by.
    const HELD: &[(&[&str], IVec3, &[&str])] = &[
        (
            &["weeping_vines", "weeping_vines_plant"],
            IVec3::Y,
            &["netherrack", "nether_wart_block"],
        ),
        (
            &["twisting_vines", "twisting_vines_plant"],
            IVec3::NEG_Y,
            &["netherrack", "warped_nylium", "warped_wart_block"],
        ),
        (
            &["pale_hanging_moss"],
            IVec3::Y,
            &["pale_oak_leaves", "pale_oak_log"],
        ),
        (
            &["big_dripleaf"],
            IVec3::NEG_Y,
            &["clay", "moss_block", "mud", "grass_block"],
        ),
    ];
    for &(plants, side, holders) in HELD {
        for plant in plants.iter().flat_map(|plant| states(plant)) {
            for holder in holders {
                stays(bedrock(plant), &[(side, block(holder))]);
            }
        }
    }
    for stem in states("big_dripleaf_stem") {
        let head = state(
            "minecraft:big_dripleaf",
            &serde_json::json!({"big_dripleaf_head": true}),
        );
        let clay = (IVec3::NEG_Y, block("clay"));
        stays(bedrock(stem), &[clay, (IVec3::Y, head)]);
    }
    for propagule in states("mangrove_propagule") {
        let holder = if propagule.value("hanging") == Some("true") {
            (IVec3::Y, block("mangrove_leaves"))
        } else {
            (IVec3::NEG_Y, block("mud"))
        };
        stays(bedrock(propagule), &[holder]);
    }
    for cocoa in states("cocoa") {
        let toward = facing_of(cocoa).unwrap();
        let (_, side) = FACES.into_iter().find(|(d, _)| *d == toward).unwrap();
        stays(bedrock(cocoa), &[(side.offset(), block("jungle_log"))]);
    }
    for carpet in states("pale_moss_carpet") {
        if carpet.value("bottom") == Some("true") {
            stays(bedrock(carpet), &[(IVec3::NEG_Y, block("pale_moss_block"))]);
        }
    }
    // Facing away from the log it grows on.
    for facing in ["north", "south", "west", "east"] {
        for growth in [0, 1] {
            let shelf = state(
                "minecraft:shelf_mushroom",
                &serde_json::json!({"minecraft:cardinal_direction": facing, "growth": growth}),
            );
            let log = Face::from_name(facing).unwrap().opposite().offset();
            stays(shelf, &[(log, block("oak_log"))]);
        }
    }
    for java in states("small_dripleaf") {
        let half = bedrock(java);
        let (at, other) = if java.value("half") == Some("upper") {
            (IVec3::NEG_Y, "lower")
        } else {
            (IVec3::Y, "upper")
        };
        let mut around = vec![(at, bedrock(java.with("half", other)))];
        if other == "upper" {
            around.push((IVec3::NEG_Y, block("clay")));
        }
        stays(half, &around);
    }
    for (spike, holder) in [
        ("pointed_dripstone", "dripstone_block"),
        ("sulfur_spike", "sulfur"),
    ] {
        for hanging in [false, true] {
            let side = if hanging { IVec3::Y } else { IVec3::NEG_Y };
            for thickness in ["base", "middle", "frustum", "tip", "merge"] {
                let spike = state(
                    &format!("minecraft:{spike}"),
                    &serde_json::json!({"hanging": hanging, "dripstone_thickness": thickness}),
                );
                stays(spike, &[(side, block(holder))]);
            }
        }
    }
}
