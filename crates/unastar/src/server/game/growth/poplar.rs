//! The poplar a sapling grows into.
//!
//! Java Edition has no poplar, so this one is built here, on Bedrock's blocks. Its
//! numbers are the pack's (the poplar tree features of BDS 1.26.51's own
//! `features`); the shape of its crown is fitted to the 47 poplars of 18 chunks BDS
//! saved, the order of its random draws is not known. That a sapling grows the trees
//! the world is made with is provisional.

use std::collections::BTreeMap;

use glam::IVec3;
use rand::Rng;

use super::super::random_ticks::LitTarget;
use super::trees::{NotBuilt, commit};
use super::{block_id, in_world, one_in, roll, state_of};
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockId, StateValue};

/// Logs of a trunk.
const TRUNK: std::ops::RangeInclusive<i32> = 7..=10;
/// The reach of the widest layer of the crown, and how often.
const WIDEST: [(i32, u32); 4] = [(4, 5), (5, 5), (6, 1), (7, 1)];
/// Layers of the crown but for its lowest.
const CROWN: std::ops::RangeInclusive<i32> = 5..=6;
/// How far the lowest layer of the crown is below the cell over the trunk.
const BELOW: i32 = 5;
/// The layer, from the top, in which arms of logs hold a wide crown.
const ARMS_DEPTH: i32 = 3;
/// One-log stubs around the trunk in the lowest layer.
const STUBS: std::ops::RangeInclusive<usize> = 1..=4;
/// Chance that a leaf on the outside of a layer is missing.
const HOLE: f64 = 0.15;
/// One log in this many has a shelf mushroom.
const MUSHROOM_ONE_IN: u32 = 4;
/// The leaves of a tree, all of one colour.
const LEAVES: [BlockId; 3] = [
    BlockId::ORANGE_POPLAR_LEAVES,
    BlockId::RED_POPLAR_LEAVES,
    BlockId::YELLOW_POPLAR_LEAVES,
];

const SIDES: [(IVec3, &str); 4] = [
    (IVec3::NEG_Z, "north"),
    (IVec3::Z, "south"),
    (IVec3::NEG_X, "west"),
    (IVec3::X, "east"),
];

/// Whether a cell is in a layer of reach `r`: a diamond, one cell wider towards
/// north-west and south-east.
fn in_layer(dx: i32, dz: i32, r: i32) -> bool {
    let sum = dx.abs() + dz.abs();
    dx.abs().max(dz.abs()) <= r && (sum <= r || (dx * dz > 0 && sum == r + 1))
}

/// Reach of the layer `depth` below the top of a crown of `height + 1` layers: it
/// widens to `widest` in the fourth layer, keeps that but for the last two, and ends in
/// a layer of 2 around the stubs of the trunk.
fn reach(depth: i32, height: i32, widest: i32) -> i32 {
    match height - depth {
        0 => 2,
        1 => widest - 1,
        _ => widest - (3 - depth).max(0),
    }
}

/// Whether the tree may take the place of the block at `pos`; `None` when it is not
/// loaded.
fn gives_way(world: &impl BlockSource, pos: IVec3) -> Option<bool> {
    let state = world.block_at(pos)?;
    let block = world.registry().get_by_runtime_id(state);
    Some(block.is_some_and(|block| {
        block.has_tag("minecraft:leaves")
            || matches!(
                block.block_id(),
                BlockId::AIR
                    | BlockId::SNOW_LAYER
                    | BlockId::WILDFLOWERS
                    | BlockId::LEAF_LITTER
                    | BlockId::BROWN_MUSHROOM
                    | BlockId::RED_SHRUB
                    | BlockId::SHELF_MUSHROOM
            )
    }))
}

/// Grow a poplar in place of the sapling at `foot`: all of it, or nothing.
pub(super) fn grow<T: LitTarget>(
    world: &mut T,
    foot: IVec3,
    rng: &mut impl Rng,
) -> Result<(), NotBuilt> {
    let changes = tree(world, foot, rng)?;
    commit(world, &changes)
}

/// The blocks of a poplar at `foot`.
fn tree(
    world: &impl BlockSource,
    foot: IVec3,
    rng: &mut impl Rng,
) -> Result<Vec<(IVec3, u32)>, NotBuilt> {
    use NotBuilt::{NoRoom, NotLoaded};
    let log = |axis| {
        let axis = [("pillar_axis", StateValue::Str(axis))];
        state_of(world, BlockId::POPLAR_LOG, &axis).ok_or(NoRoom)
    };
    let along = |side: IVec3| log(if side.x == 0 { "z" } else { "x" });
    let mut cells: BTreeMap<[i32; 3], u32> = BTreeMap::new();

    // The soil turns into dirt under it.
    let soil = foot - IVec3::Y;
    if !matches!(
        block_id(world, soil).ok_or(NotLoaded)?,
        BlockId::DIRT | BlockId::COARSE_DIRT
    ) {
        let dirt = state_of(world, BlockId::DIRT, &[]).ok_or(NoRoom)?;
        cells.insert(soil.to_array(), dirt);
    }

    let logs = rng.gen_range(TRUNK);
    let height = rng.gen_range(CROWN);
    let top = foot + IVec3::Y * (logs + height - BELOW);
    if !in_world(world, top) {
        return Err(NoRoom);
    }
    let upright = log("y")?;
    for up in 0..logs {
        let at = foot + IVec3::Y * up;
        if up > 0 && !gives_way(world, at).ok_or(NotLoaded)? {
            return Err(NoRoom);
        }
        cells.insert(at.to_array(), upright);
    }
    let mut sides = SIDES;
    for i in 0..rng.gen_range(STUBS) {
        let other = rng.gen_range(i..sides.len());
        sides.swap(i, other);
        let side = sides[i].0;
        let at = foot + IVec3::Y * (logs - BELOW) + side;
        if gives_way(world, at).ok_or(NotLoaded)? {
            cells.insert(at.to_array(), along(side)?);
        }
    }
    let mut mushrooms: Vec<IVec3> = Vec::new();
    for up in 0..logs {
        if !one_in(rng, MUSHROOM_ONE_IN) {
            continue;
        }
        let (side, faces) = SIDES[rng.gen_range(0..SIDES.len())];
        let at = foot + IVec3::Y * up + side;
        let beside = |other: &IVec3| (*other - at).abs().element_sum() == 1;
        if block_id(world, at).ok_or(NotLoaded)? != BlockId::AIR
            || cells.contains_key(&at.to_array())
            || mushrooms.iter().any(beside)
        {
            continue;
        }
        let faces = [("minecraft:cardinal_direction", StateValue::Str(faces))];
        let mushroom = state_of(world, BlockId::SHELF_MUSHROOM, &faces).ok_or(NoRoom)?;
        cells.insert(at.to_array(), mushroom);
        mushrooms.push(at);
    }

    let all: u32 = WIDEST.iter().map(|(_, weight)| weight).sum();
    let mut drawn = rng.gen_range(0..all);
    let (widest, _) = WIDEST
        .into_iter()
        .find(|&(_, weight)| {
            let here = drawn < weight;
            drawn = drawn.saturating_sub(weight);
            here
        })
        .expect("a draw below the sum of the weights");
    for (side, _) in SIDES {
        for i in 1..=widest - 4 {
            let at = top - IVec3::Y * ARMS_DEPTH + side * i;
            if gives_way(world, at).ok_or(NotLoaded)? {
                cells.insert(at.to_array(), along(side)?);
            }
        }
    }
    let leaves = LEAVES[rng.gen_range(0..LEAVES.len())];
    let leaves = state_of(world, leaves, &[]).ok_or(NoRoom)?;
    for depth in 0..=height {
        let r = reach(depth, height, widest);
        for (dx, dz) in (-r..=r).flat_map(|dx| (-r..=r).map(move |dz| (dx, dz))) {
            if !in_layer(dx, dz, r) {
                continue;
            }
            let outside = SIDES
                .iter()
                .any(|(side, _)| !in_layer(dx + side.x, dz + side.z, r));
            let at = top + IVec3::new(dx, -depth, dz);
            // Its own leaves take the place of its mushrooms, not of its logs.
            let own = cells.contains_key(&at.to_array()) && !mushrooms.contains(&at);
            if !gives_way(world, at).ok_or(NotLoaded)? || own || (outside && roll(rng, HOLE)) {
                continue;
            }
            cells.insert(at.to_array(), leaves);
        }
    }
    let mut changes: Vec<(IVec3, u32)> = Vec::with_capacity(cells.len());
    changes.extend(
        cells
            .into_iter()
            .map(|(at, state)| (IVec3::from_array(at), state)),
    );
    // Leaves that stand there already stay as they are.
    changes.retain(|&(at, state)| world.block_at(at) != Some(state));
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The poplar at (-492, -253) of the seed-1 world BDS saved: the reach of its layers
    /// from the top down, and the rows of the widest.
    #[test]
    fn a_crown_has_the_layers_of_bds() {
        let reaches = |height, widest| -> Vec<i32> {
            let depths = 0..=height;
            depths.map(|depth| reach(depth, height, widest)).collect()
        };
        assert_eq!(reaches(5, 4), [1, 2, 3, 4, 3, 2]);
        assert_eq!(reaches(6, 7), [4, 5, 6, 7, 7, 6, 2]);
        let row = |dz: i32| (-6..=6).filter(move |&dx| in_layer(dx, dz, 4));
        let rows: Vec<_> = (-4..=4)
            .map(|dz| (row(dz).min().unwrap(), row(dz).max().unwrap()))
            .collect();
        let bds = [
            (-1, 0),
            (-2, 1),
            (-3, 2),
            (-4, 3),
            (-4, 4),
            (-3, 4),
            (-2, 3),
            (-1, 2),
            (0, 1),
        ];
        assert_eq!(rows, bds);
    }
}
