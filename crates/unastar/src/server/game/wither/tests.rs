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
            let off = withers[0].1 - (foot.as_dvec3() + DVec3::new(0.5, LIFT, 0.5));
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
