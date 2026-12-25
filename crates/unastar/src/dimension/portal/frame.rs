//! Obsidian frames.
//!
//! BDS 1.26.51 (one frame per case, read from the saved world): 2 to 21 wide and
//! 3 to 21 high inside, along x or z; corners do not count; only obsidian holds,
//! crying obsidian does not; a torch, a stone or water in one cell spoils it;
//! fire in any cell lights it.

use std::collections::HashSet;

use glam::IVec3;

use super::{Axis, BLOCKS, is_portal};
use crate::entity::systems::BlockSource;
use crate::world::chunk::blocks::AIR;

/// The inner size of a frame.
pub const WIDTHS: std::ops::RangeInclusive<i32> = 2..=21;
pub const HEIGHTS: std::ops::RangeInclusive<i32> = 3..=21;

/// The most portal blocks that go together. A frame holds 441; `/fill` can
/// connect any number, and a change beside the rest takes them.
const MAX_CONNECTED: usize = 4096;

/// The inside of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub axis: Axis,
    /// Its lowest cell on the west or north side.
    pub corner: IVec3,
    pub width: i32,
    pub height: i32,
    /// How many of its cells are portal blocks already.
    pub portals: i32,
}

impl Frame {
    /// Every cell inside, column by column.
    pub fn cells(&self) -> impl Iterator<Item = IVec3> + use<> {
        let Self {
            axis,
            corner,
            width,
            height,
            ..
        } = *self;
        (0..width).flat_map(move |along| {
            (0..height).map(move |up| corner + axis.along() * along + IVec3::Y * up)
        })
    }
}

/// What looking for a frame came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Search {
    Found(Frame),
    None,
    /// Part of it is not in memory.
    Unloaded,
}

/// What a cell is to a frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cell {
    /// Air or fire.
    Open,
    Portal,
    Obsidian,
    Other,
}

struct NotLoaded;

/// Looks for the frame along `axis` around the cell `pos`. It reads at most
/// some 600 blocks, whatever is there: the walks down and to the side end after
/// 21 cells, and then every cell once.
pub fn search(blocks: &impl BlockSource, pos: IVec3, axis: Axis) -> Search {
    match look(blocks, pos, axis) {
        Ok(Some(frame)) => Search::Found(frame),
        Ok(None) => Search::None,
        Err(NotLoaded) => Search::Unloaded,
    }
}

fn look(blocks: &impl BlockSource, pos: IVec3, axis: Axis) -> Result<Option<Frame>, NotLoaded> {
    let range = blocks.build_range();
    let cell = |pos: IVec3| -> Result<Cell, NotLoaded> {
        if !range.contains(&pos.y) {
            return Ok(Cell::Other);
        }
        let state = blocks.block_at(pos).ok_or(NotLoaded)?;
        Ok(if state == *AIR || BLOCKS.fire.contains(&state) {
            Cell::Open
        } else if is_portal(state) {
            Cell::Portal
        } else if state == BLOCKS.obsidian {
            Cell::Obsidian
        } else {
            Cell::Other
        })
    };
    let inside = |pos: IVec3| cell(pos).map(|cell| matches!(cell, Cell::Open | Cell::Portal));
    let holds = |pos: IVec3| cell(pos).map(|cell| cell == Cell::Obsidian);
    let along = axis.along();

    if !inside(pos)? {
        return Ok(None);
    }
    let mut corner = pos;
    for _ in 1..*HEIGHTS.end() {
        if !inside(corner - IVec3::Y)? {
            break;
        }
        corner -= IVec3::Y;
    }
    for _ in 1..*WIDTHS.end() {
        if !(inside(corner - along)? && holds(corner - along - IVec3::Y)?) {
            break;
        }
        corner -= along;
    }
    if !holds(corner - along)? {
        return Ok(None);
    }
    let mut width = 0;
    while width <= *WIDTHS.end() {
        let foot = corner + along * width;
        if !(inside(foot)? && holds(foot - IVec3::Y)?) {
            break;
        }
        width += 1;
    }
    if !WIDTHS.contains(&width) || !holds(corner + along * width)? {
        return Ok(None);
    }
    let (mut height, mut portals) = (0, 0);
    'rows: while height < *HEIGHTS.end() {
        let row = corner + IVec3::Y * height;
        if !(holds(row - along)? && holds(row + along * width)?) {
            break;
        }
        let mut here = 0;
        for step in 0..width {
            match cell(row + along * step)? {
                Cell::Open => {}
                Cell::Portal => here += 1,
                Cell::Obsidian | Cell::Other => break 'rows,
            }
        }
        portals += here;
        height += 1;
    }
    if !HEIGHTS.contains(&height) {
        return Ok(None);
    }
    for step in 0..width {
        if !holds(corner + along * step + IVec3::Y * height)? {
            return Ok(None);
        }
    }
    Ok(Some(Frame {
        axis,
        corner,
        width,
        height,
        portals,
    }))
}

/// The portal blocks connected to the one at `pos` in the plane of `axis`,
/// whatever axis each has.
pub fn connected(blocks: &impl BlockSource, pos: IVec3, axis: Axis) -> HashSet<IVec3> {
    let mut found = HashSet::from([pos]);
    let mut open = vec![pos];
    while let Some(cell) = open.pop() {
        for step in [axis.along(), -axis.along(), IVec3::Y, IVec3::NEG_Y] {
            if found.len() >= MAX_CONNECTED {
                return found;
            }
            let next = cell + step;
            if blocks.block_at(next).is_some_and(is_portal) && found.insert(next) {
                open.push(next);
            }
        }
    }
    found
}
