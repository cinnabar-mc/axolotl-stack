//! Bone meal on the plants of caves, water and woods that grow by nothing else:
//! dripleaves, glow lichen, hanging moss, seagrass, mangrove leaves, short grass
//! and ferns, and shelves of small flowers.
//!
//! Not measured on BDS 1.26.51: what each grows into, and how far, follows
//! public references of both editions.

use glam::IVec3;
use rand::Rng;

use super::{BlockId, StateValue, block_id, empty, in_world, int, is, place, set, with};
use crate::entity::systems::BlockSource;
use crate::registry::block::LiquidKind;
use crate::server::game::block_update::UpdateTarget;
use crate::server::game::block_update::support::{Face, full_face_holds, multiface_bits};
use crate::server::game::random_ticks::{byte, entry};
use crate::world::chunk::SUBCHUNK_COUNT;

/// Blocks a small dripleaf grows into, at least and at most.
const DRIPLEAF_HEIGHT: std::ops::RangeInclusive<i32> = 2..=5;
const FACING: &str = "minecraft:cardinal_direction";

/// Whether the block at `pos` is still water.
fn still_water(world: &impl BlockSource, pos: IVec3) -> bool {
    in_world(pos)
        && world
            .block_at(pos)
            .and_then(|state| world.registry().liquid_state(state))
            .is_some_and(|liquid| liquid.kind == LiquidKind::Water && liquid.depth == 0)
}

/// Whether a dripleaf grows into `pos`.
fn room(world: &impl BlockSource, pos: IVec3) -> bool {
    empty(world, pos) || still_water(world, pos)
}

/// The way the block `state` faces.
fn facing(world: &impl BlockSource, state: u32) -> Option<StateValue> {
    entry(world, state)?.state_value(state, FACING)
}

fn dripleaf<T: UpdateTarget>(world: &mut T, pos: IVec3, facing: StateValue, head: bool) {
    let head = StateValue::Byte(u8::from(head));
    let properties = [(FACING, facing), ("big_dripleaf_head", head)];
    if let Some(state) = super::state_of(world, BlockId::BIG_DRIPLEAF, &properties) {
        world.write(pos, state);
    }
}

/// A big dripleaf grows one block, whichever part is fed.
pub(super) fn feed_big_dripleaf<T: UpdateTarget>(world: &mut T, pos: IVec3, state: u32) -> bool {
    let tallest = i32::from(SUBCHUNK_COUNT) * 16;
    let up = super::run(world, pos, IVec3::Y, BlockId::BIG_DRIPLEAF, tallest);
    let top = pos + IVec3::Y * up;
    let Some(facing) = facing(world, state).filter(|_| room(world, top + IVec3::Y)) else {
        return false;
    };
    dripleaf(world, top, facing, false);
    dripleaf(world, top + IVec3::Y, facing, true);
    world.settle(top + IVec3::Y);
    true
}

/// A small dripleaf becomes a big one, as tall as there is room for.
pub(super) fn feed_small_dripleaf<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    rng: &mut impl Rng,
) -> bool {
    let upper = byte(world, state, "upper_block_bit") == Some(true);
    let foot = if upper { pos - IVec3::Y } else { pos };
    let Some(facing) =
        facing(world, state).filter(|_| is(world, foot, BlockId::SMALL_DRIPLEAF_BLOCK))
    else {
        return false;
    };
    let most = rng.gen_range(DRIPLEAF_HEIGHT);
    let height = (1..most)
        .take_while(|&up| {
            let at = foot + IVec3::Y * up;
            room(world, at) || is(world, at, BlockId::SMALL_DRIPLEAF_BLOCK)
        })
        .count() as i32
        + 1;
    for up in 0..height {
        dripleaf(world, foot + IVec3::Y * up, facing, up + 1 == height);
    }
    // The upper half of one that found no room for its leaf.
    let above = foot + IVec3::Y * height;
    if let Some(left) = world
        .block_at(above)
        .filter(|_| is(world, above, BlockId::SMALL_DRIPLEAF_BLOCK))
    {
        world.pop(above, left);
    }
    world.settle(foot + IVec3::Y * (height - 1));
    true
}

/// The last block of hanging moss grows one more.
pub(super) fn feed_hanging_moss<T: UpdateTarget>(world: &mut T, pos: IVec3) -> bool {
    let tallest = i32::from(SUBCHUNK_COUNT) * 16;
    let down = super::run(
        world,
        pos,
        IVec3::NEG_Y,
        BlockId::PALE_HANGING_MOSS,
        tallest,
    );
    let below = pos - IVec3::Y * (down + 1);
    if !empty(world, below) {
        return false;
    }
    let tip = [("tip", StateValue::Byte(1))];
    place(world, below, BlockId::PALE_HANGING_MOSS, &tip);
    true
}

/// Short seagrass under water becomes tall.
pub(super) fn feed_seagrass<T: UpdateTarget>(world: &mut T, pos: IVec3, state: u32) -> bool {
    const KIND: &str = "sea_grass_type";
    let above = pos + IVec3::Y;
    let short = entry(world, state).and_then(|entry| entry.state_value(state, KIND))
        == Some(StateValue::Str("default"));
    if !short || !still_water(world, above) {
        return false;
    }
    let half = |name| with(world, state, KIND, StateValue::Str(name));
    let (top, bottom) = (half("double_top"), half("double_bot"));
    world.write(above, top);
    set(world, pos, bottom);
    true
}

/// Mangrove leaves grow a propagule below them.
pub(super) fn feed_mangrove_leaves<T: UpdateTarget>(world: &mut T, pos: IVec3) -> bool {
    let below = pos - IVec3::Y;
    if !empty(world, below) {
        return false;
    }
    let hanging = [
        ("hanging", StateValue::Byte(1)),
        ("propagule_stage", StateValue::Int(0)),
    ];
    place(world, below, BlockId::MANGROVE_PROPAGULE, &hanging);
    true
}

/// Short grass and ferns become their tall kinds.
pub(super) fn feed_short_grass<T: UpdateTarget>(world: &mut T, pos: IVec3) -> bool {
    let above = pos + IVec3::Y;
    let tall = match block_id(world, pos) {
        Some(BlockId::SHORT_GRASS) => BlockId::TALL_GRASS,
        Some(BlockId::FERN) => BlockId::LARGE_FERN,
        _ => return false,
    };
    if !empty(world, above) {
        return false;
    }
    let half = |upper| [("upper_block_bit", StateValue::Byte(upper))];
    let (Some(lower), Some(upper)) = (
        super::state_of(world, tall, &half(0)),
        super::state_of(world, tall, &half(1)),
    ) else {
        return false;
    };
    world.write(above, upper);
    set(world, pos, lower);
    true
}

const SIDES: [Face; 6] = [
    Face::Down,
    Face::Up,
    Face::North,
    Face::South,
    Face::West,
    Face::East,
];

const BITS: &str = "multi_face_direction_bits";

/// The face bits of the lichen at `pos`, 0 where some could grow; `None` where
/// it cannot.
fn lichen(world: &impl BlockSource, pos: IVec3) -> Option<i32> {
    if is(world, pos, BlockId::GLOW_LICHEN) {
        return int(world, world.block_at(pos)?, BITS);
    }
    room(world, pos).then_some(0)
}

/// Glow lichen spreads to one more face: another in its block, the same one
/// beside it, or around the edge of the block it grows on.
pub(super) fn feed_glow_lichen<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    rng: &mut impl Rng,
) -> bool {
    let Some(faces) = entry(world, state).and_then(multiface_bits).map(|m| m.1) else {
        return false;
    };
    let bit = |face: Face| faces.iter().find(|(f, _)| *f == face).map_or(0, |f| f.1);
    let has = int(world, state, BITS).unwrap_or(0);
    let mut spots = Vec::new();
    for face in SIDES.into_iter().filter(|&face| has & bit(face) != 0) {
        for way in SIDES {
            if way == face || way == face.opposite() {
                continue;
            }
            let beside = pos + way.offset();
            // Same block, same wall, around the corner: the first that fits.
            let ways = [
                (pos, way),
                (beside, face),
                (beside + face.offset(), way.opposite()),
            ];
            let fits = ways.into_iter().find(|&(at, on)| {
                let grows = lichen(world, at).is_some_and(|there| there & bit(on) == 0);
                grows
                    && world
                        .block_at(at + on.offset())
                        .is_some_and(|wall| full_face_holds(world, wall, on.opposite()))
            });
            spots.extend(fits);
        }
    }
    if spots.is_empty() {
        return false;
    }
    let (at, on) = spots[rng.gen_range(0..spots.len())];
    let there = lichen(world, at).unwrap_or(0);
    let bits = [(BITS, StateValue::Int(there | bit(on)))];
    place(world, at, BlockId::GLOW_LICHEN, &bits);
    true
}

/// Small flowers in a patch grow one more; a full patch drops nothing here.
pub(super) fn feed_petals<T: UpdateTarget>(world: &mut T, pos: IVec3, state: u32) -> bool {
    const FULL: i32 = 3;
    super::advance(world, pos, state, "growth", FULL)
}

/// The upper part of the pale moss carpet at `pos`: on each wall two blocks high
/// beside it, when `grows` says so; `None` when it climbs none.
pub(crate) fn climbing_moss(
    world: &impl BlockSource,
    pos: IVec3,
    mut grows: impl FnMut() -> bool,
) -> Option<u32> {
    let above = pos + IVec3::Y;
    if !is(world, pos, BlockId::PALE_MOSS_CARPET) || !empty(world, above) {
        return None;
    }
    let carpet = world.registry().get(BlockId::PALE_MOSS_CARPET.0)?;
    let on = StateValue::Byte(1);
    let bare = carpet.with_state_value(carpet.default_state_id, "upper_block_bit", on)?;
    let mut upper = bare;
    for (face, side) in [
        (Face::North, "pale_moss_carpet_side_north"),
        (Face::South, "pale_moss_carpet_side_south"),
        (Face::West, "pale_moss_carpet_side_west"),
        (Face::East, "pale_moss_carpet_side_east"),
    ] {
        let wall = |at: IVec3| {
            world
                .block_at(at + face.offset())
                .is_some_and(|wall| full_face_holds(world, wall, face.opposite()))
        };
        if wall(pos) && wall(above) && grows() {
            upper = carpet.with_state_value(upper, side, StateValue::Str("short"))?;
        }
    }
    (upper != bare).then_some(upper)
}
