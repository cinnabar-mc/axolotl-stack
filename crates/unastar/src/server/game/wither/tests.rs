//! The wither's pattern in every orientation, and withers built by a survival
//! player's clicks (a dispenser's: `containers::tests::dispenser`).

use jolyne::valentine::types::BlockPos;

use super::*;
use crate::entity::components::{DroppedItem, MainInventory, Position};
use crate::entity::mob::MobKind;
use crate::entity::mob::boss::wither::Growing;
use crate::entity::systems::physics::tests::TestBlocks;
use crate::server::game::capture_replay::Replay;
use crate::server::game::packet_queues::{BlockAction, BlockPacketQueue};
use crate::server::game::world_stack;

const TOP: IVec3 = IVec3::new(0, 70, 0);
const SAND: &str = "minecraft:soul_sand";
const SOIL: &str = "minecraft:soul_soil";

/// The whole pattern with its middle skull at [`TOP`].
fn pattern(down: IVec3, arm: IVec3) -> TestBlocks {
    let mut blocks = TestBlocks::default();
    for along in [-1, 0, 1] {
        blocks.set(TOP + arm * along, SKULL);
        // Sand and soil may be mixed.
        blocks.set(
            TOP + down + arm * along,
            if along == 0 { SAND } else { SOIL },
        );
    }
    blocks.set(TOP + down * 2, SAND);
    blocks
}

#[test]
fn a_wither_stands_in_every_orientation_whichever_skull_comes_last() {
    let mut found = 0;
    for down in DIRECTIONS {
        for arm in [IVec3::X, IVec3::Y, IVec3::Z] {
            if arm.dot(down) != 0 {
                continue;
            }
            let blocks = pattern(down, arm);
            for along in [-1, 0, 1] {
                let last = TOP + arm * along;
                let built = built_at(&blocks, last, true)
                    .unwrap_or_else(|| panic!("down {down}, arms {arm}, last {last}"));
                assert_eq!(built[0], TOP);
                assert_eq!(built[6], TOP + down * 2, "it stands at the foot");
                found += 1;
            }
        }
    }
    assert_eq!(found, 36);
}

#[test]
fn an_incomplete_pattern_builds_nothing() {
    let (down, arm) = (IVec3::NEG_Y, IVec3::X);
    let foot = TOP + down * 2;
    for missing in [TOP - arm, TOP + arm] {
        let mut blocks = pattern(down, arm);
        blocks.set(missing, "minecraft:skeleton_skull");
        assert!(built_at(&blocks, TOP, true).is_none(), "{missing}");
        // Its body still waits for skulls.
        assert!(built_at(&blocks, TOP, false).is_some(), "{missing}");
    }
    for (pos, name) in [
        (TOP + down, "minecraft:sand"),
        (TOP + down - arm, "minecraft:air"),
        (TOP + down + arm, "minecraft:dirt"),
        (foot, "minecraft:stone"),
        (foot - arm, "minecraft:dirt"),
        (foot + arm, "minecraft:short_grass"),
    ] {
        let mut blocks = pattern(down, arm);
        blocks.set(pos, name);
        for whole in [true, false] {
            assert!(built_at(&blocks, TOP, whole).is_none(), "{name} at {pos}");
        }
    }
}

/// The player clicks the top of `clicked` with the held stack.
fn click_top(replay: &mut Replay, clicked: IVec3) {
    let player = replay.player;
    let world = replay.world();
    let stack = world
        .get::<MainInventory>(player)
        .unwrap()
        .0
        .item(0)
        .unwrap()
        .clone();
    let id = stack.item().unwrap().network_id();
    let block_runtime_id = crate::server::game::types::block_network_ids(world)
        .item_block_to_wire(id, u32::try_from(stack.runtime_id).unwrap());
    let click = jolyne::valentine::ItemUseInventoryTransaction {
        position: BlockPos {
            x: clicked.x,
            y: clicked.y,
            z: clicked.z,
        },
        face: 1,
        slot: 0,
        item: jolyne::valentine::CerealizerNetworkItemStackDescriptorSerializedData {
            id: i16::try_from(id).unwrap(),
            stacksize: u16::from(stack.count),
            block_runtime_id,
            ..Default::default()
        },
        ..Default::default()
    };
    world
        .resource_mut::<BlockPacketQueue>()
        .0
        .push((player, BlockAction::BlockClick(click)));
    replay.tick();
}

/// `minecraft:wither_skeleton_skull`: the third skull a survival player places
/// turns the body into a growing wither without drops; on Peaceful, and with a
/// skeleton's skull, everything stays.
#[test]
fn a_survival_player_builds_a_wither_with_the_last_skull() {
    let foot = IVec3::new(2, -60, 0);
    let chest = foot + IVec3::Y;
    for (difficulty, last, builds) in [
        (Difficulty::Easy, SKULL, true),
        (Difficulty::Peaceful, SKULL, false),
        (Difficulty::Easy, "minecraft:skeleton_skull", false),
    ] {
        let mut replay = Replay::with_difficulty(difficulty);
        replay.set(foot, SAND);
        for side in [IVec3::ZERO, IVec3::Z, IVec3::NEG_Z] {
            replay.set(chest + side, SOIL);
        }
        for side in [IVec3::Z, IVec3::NEG_Z] {
            replay.set(chest + side + IVec3::Y, SKULL);
        }
        let held = world_stack(replay.world(), last, 2).unwrap();
        replay.put(0, held);
        replay.drain();
        click_top(&mut replay, chest);

        let player = replay.player;
        let world = replay.world();
        let left = world.get::<MainInventory>(player).unwrap().0.item(0);
        assert_eq!(left.unwrap().count, 1, "{last}: one skull used");
        let withers: Vec<(String, DVec3)> = world
            .query_filtered::<(&MobKind, &Position), With<Growing>>()
            .iter(world)
            .map(|(kind, position)| (kind.0.identifier.to_string(), position.0))
            .collect();
        let body = [foot, chest, chest + IVec3::Z, chest + IVec3::Y];
        if builds {
            assert_eq!(withers.len(), 1, "{withers:?}");
            assert_eq!(withers[0].0, WITHER);
            let skulls = chest + IVec3::Y + IVec3::NEG_Z;
            let off = withers[0].1 - (skulls.as_dvec3() + DVec3::new(1.5, -1.95, 1.5));
            assert!(off.length() < 0.2, "{withers:?}");
        } else {
            assert!(withers.is_empty(), "{difficulty:?} {last}: {withers:?}");
        }
        for pos in body {
            let gone = world.block_at(pos) == Some(*AIR);
            assert_eq!(gone, builds, "{difficulty:?} {last}: {pos}");
        }
        let drops = world
            .query_filtered::<Entity, With<DroppedItem>>()
            .iter(world)
            .count();
        assert_eq!(drops, 0, "{last}");
    }
}

/// The poses of `tools/bds-sweep/technical/scenarios/wither_build.js`: the
/// foot, the way from the foot to the skulls and the way of the beam.
const POSES: [(&str, IVec3, IVec3); 12] = [
    ("hanging along", IVec3::NEG_Y, IVec3::Z),
    ("hanging", IVec3::NEG_Y, IVec3::X),
    ("lying across, the other way", IVec3::X, IVec3::Z),
    ("lying across", IVec3::NEG_X, IVec3::Z),
    ("lying away", IVec3::Z, IVec3::X),
    ("lying", IVec3::NEG_Z, IVec3::X),
    ("on its side, the other way", IVec3::X, IVec3::Y),
    ("on its side, away", IVec3::Z, IVec3::Y),
    ("on its side, near", IVec3::NEG_Z, IVec3::Y),
    ("on its side", IVec3::NEG_X, IVec3::Y),
    ("standing along", IVec3::Y, IVec3::Z),
    ("standing", IVec3::Y, IVec3::X),
];

#[derive(serde::Deserialize)]
struct Built {
    /// Where the wither came, from the corner of the T's foot.
    at: Option<[f64; 3]>,
    #[serde(rename = "last skull")]
    last_skull: String,
}

/// Every T of `measured/mobs/hands.json`: twelve ways round, each skull last,
/// from a hand or a dispenser, with four blocks beside the foot and down to the
/// lowest layer, builds a wither where BDS built one, and there.
#[test]
fn withers_are_built_as_on_bds() {
    let table: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/hands.json"
    )))
    .unwrap();
    let mut wrong = Vec::new();
    let mut compared = 0;
    for (difficulty, part) in [
        (Difficulty::Normal, "withers"),
        (Difficulty::Peaceful, "withers on peaceful"),
    ] {
        let cases: std::collections::BTreeMap<String, Built> =
            serde_json::from_value(table[part].clone()).unwrap();
        for (name, bds) in cases {
            let (pose, up, beam) = *POSES
                .iter()
                .find(|(pose, ..)| name.starts_with(pose))
                .unwrap();
            // Other bodies and heads: `an_incomplete_pattern_builds_nothing`.
            if name.contains("one of stone") || name.contains("of a skeleton") {
                assert!(bds.at.is_none(), "{name}");
                continue;
            }
            let mut replay = Replay::with_difficulty(difficulty);
            let world = replay.world();
            let low: i32 = name
                .split_once("foot at y ")
                .map_or(-60, |(_, y)| y.split(',').next().unwrap().parse().unwrap());
            let foot = IVec3::new(8, if low == -60 { -58 } else { low }, 8);
            let set = |world: &mut World, pos: IVec3, block: &str| {
                let state = world.registry().default_state_id_by_name(block).unwrap();
                write_block(world, pos, state, true);
            };
            // Room to stand in, down to the lowest layer.
            for x in -3..=3 {
                for y in 0..=3 {
                    for z in -3..=3 {
                        let pos = foot + IVec3::new(x, y - i32::from(low == -60), z);
                        set(world, pos, "minecraft:air");
                    }
                }
            }
            let sand = if name.contains("soul soil") {
                SOIL
            } else {
                SAND
            };
            set(world, foot, sand);
            for along in -1..=1 {
                set(world, foot + up + beam * along, SAND);
            }
            if let Some((_, rest)) = name.split_once(&format!("{pose}, "))
                && let Some((block, side)) = rest.split_once(" beside the foot (")
            {
                let side = if side.starts_with('0') { -1 } else { 1 };
                set(world, foot + beam * side, &format!("minecraft:{block}"));
            }
            let last = (-1..=1)
                .find(|along| name.contains(&format!("skull {} last", along + 1)))
                .unwrap_or(1);
            for along in -1..=1 {
                if along != last {
                    set(world, foot + up * 2 + beam * along, SKULL);
                }
            }
            let spot = foot + up * 2 + beam * last;
            if name.ends_with("by /setblock") {
                set(world, spot, SKULL);
            } else if name.ends_with("by a player") {
                set(world, spot, SKULL);
                block_placed(world, spot);
            } else {
                skull_dispensed(world, spot);
            }
            compared += 1;
            let ours = world
                .query_filtered::<&Position, With<Growing>>()
                .iter(world)
                .map(|position| position.0 - foot.as_dvec3())
                .next();
            let same = match (ours, bds.at) {
                (None, None) => true,
                (Some(ours), Some(bds)) => (ours - DVec3::from_array(bds)).length() < 1e-3,
                _ => false,
            };
            if !same {
                wrong.push(format!("{name}: at {ours:?}, BDS {:?}", bds.at));
            }
            let skull = world
                .block_at(spot)
                .and_then(|state| world.registry().block_id(state))
                == Some(BlockId::WITHER_SKELETON_SKULL);
            if skull != (bds.last_skull == "wither_skeleton_skull") {
                wrong.push(format!("{name}: a skull {skull}, BDS {}", bds.last_skull));
            }
        }
    }
    assert!(compared > 60, "{compared} patterns");
    assert!(wrong.is_empty(), "differ from BDS: {wrong:#?}");
}
