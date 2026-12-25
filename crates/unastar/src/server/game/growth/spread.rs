//! Plants that spread to the blocks around them: mushrooms, vines, chorus
//! plants and sea pickles; budding amethyst; and nylium dying in the dark.

use glam::IVec3;
use rand::Rng;

use super::{BlockId, StateValue, block_id, empty, in_world, int, is, one_in, place, roll, set};
use crate::entity::systems::BlockSource;
use crate::registry::block::LiquidKind;
use crate::server::game::block_update::UpdateTarget;
use crate::server::game::block_update::support::{Face, face_covered};
use crate::server::game::random_ticks::{LitTarget, byte, entry, grass_can_live};

/// The horizontal sides, clockwise from north.
const SIDES: [Face; 4] = [Face::North, Face::East, Face::South, Face::West];

/// Nylium under a block that lets no light through turns to netherrack.
pub(super) fn tick_nylium<T: UpdateTarget>(world: &mut T, pos: IVec3) {
    if !grass_can_live(world, pos) {
        place(world, pos, BlockId::NETHERRACK, &[]);
    }
}

/// Whether at least `most` blocks of `block` are around `pos`, itself
/// included, up to four blocks away and one up or down.
fn crowded(world: &impl BlockSource, pos: IVec3, block: BlockId, most: usize) -> bool {
    (-4..=4)
        .flat_map(|x| (-1..=1).flat_map(move |y| (-4..=4).map(move |z| IVec3::new(x, y, z))))
        .filter(|&offset| is(world, pos + offset, block))
        .take(most)
        .count()
        == most
}

/// Most mushrooms, or vines, that grow near each other.
const MOST_NEARBY: usize = 5;

/// Whether a mushroom can stand at `pos`: on the blocks it likes, or on any
/// opaque block out of the light: under the open sky not at night either.
fn mushroom_stays(world: &impl LitTarget, pos: IVec3) -> bool {
    let Some(soil) = world
        .block_at(pos - IVec3::Y)
        .and_then(|soil| entry(world, soil))
    else {
        return false;
    };
    matches!(
        soil.block_id(),
        BlockId::MYCELIUM | BlockId::PODZOL | BlockId::CRIMSON_NYLIUM | BlockId::WARPED_NYLIUM
    ) || !soil.is_transparent && world.light_at(pos) < 13
}

/// A mushroom wanders up to five steps and plants another one there.
pub(super) fn tick_mushroom<T: LitTarget>(world: &mut T, pos: IVec3, rng: &mut impl Rng) {
    let Some(block) = block_id(world, pos) else {
        return;
    };
    if !one_in(rng, 25) || crowded(world, pos, block, MOST_NEARBY) {
        return;
    }
    let mut from = pos;
    for step in 0..5 {
        let to = from
            + IVec3::new(
                rng.gen_range(-1..=1),
                rng.gen_range(0..=1) - rng.gen_range(0..=1),
                rng.gen_range(-1..=1),
            );
        let fits = empty(world, to) && mushroom_stays(world, to);
        if step == 4 && fits {
            place(world, to, block, &[]);
        } else if fits {
            from = to;
        }
    }
}

const VINE_BITS: &str = "vine_direction_bits";

/// The bit of a vine's `side`.
fn vine_bit(side: Face) -> i32 {
    match side {
        Face::South => 1,
        Face::West => 2,
        Face::North => 4,
        Face::East => 8,
        Face::Up | Face::Down => 0,
    }
}

/// Whether a vine can hold on to the block on its `side`.
fn holds_vine(world: &impl BlockSource, vine: IVec3, side: Face) -> bool {
    world
        .block_at(vine + side.offset())
        .is_some_and(|state| face_covered(state, side.opposite(), [0.0, 1.0, 0.0, 1.0]))
}

fn place_vine<T: UpdateTarget>(world: &mut T, pos: IVec3, bits: i32) {
    if bits != 0 {
        place(
            world,
            pos,
            BlockId::VINE,
            &[(VINE_BITS, StateValue::Int(bits))],
        );
    }
}

/// A vine grows one block in a random direction: around corners and along
/// walls while few vines are near, and always down.
pub(super) fn tick_vine<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    rng: &mut impl Rng,
) {
    if !one_in(rng, 4) {
        return;
    }
    let Some(bits) = int(world, state, VINE_BITS) else {
        return;
    };
    let way = rng.gen_range(0..6usize);
    if let Some(&side) = SIDES.get(way)
        && bits & vine_bit(side) == 0
    {
        if !crowded(world, pos, BlockId::VINE, MOST_NEARBY) {
            spread_vine(world, pos, bits, way);
        }
        return;
    }
    let above = pos + IVec3::Y;
    if way == SIDES.len() && empty(world, above) {
        if !crowded(world, pos, BlockId::VINE, MOST_NEARBY) {
            let kept = SIDES
                .into_iter()
                .filter(|&side| !rng.r#gen::<bool>() && holds_vine(world, above, side))
                .fold(0, |kept, side| kept | (bits & vine_bit(side)));
            place_vine(world, above, kept);
        }
        return;
    }
    let below = pos - IVec3::Y;
    let there = if empty(world, below) {
        0
    } else if is(world, below, BlockId::VINE) {
        world
            .block_at(below)
            .and_then(|state| int(world, state, VINE_BITS))
            .unwrap_or(0)
    } else {
        return;
    };
    let copied = SIDES
        .into_iter()
        .filter(|_| rng.r#gen::<bool>())
        .fold(there, |copied, side| copied | (bits & vine_bit(side)));
    if copied != there {
        place_vine(world, below, copied);
    }
}

/// Spread the vine `bits` at `pos` towards `SIDES[way]`, a side it does not
/// hold on to.
fn spread_vine<T: UpdateTarget>(world: &mut T, pos: IVec3, bits: i32, way: usize) {
    let side = SIDES[way];
    let to = pos + side.offset();
    if !empty(world, to) {
        if holds_vine(world, pos, side) {
            place_vine(world, pos, bits | vine_bit(side));
        }
        return;
    }
    let turns = [SIDES[(way + 1) % 4], SIDES[(way + 3) % 4]];
    let held = |turn: &Face| bits & vine_bit(*turn) != 0;
    // On along the same wall.
    if let Some(turn) = turns
        .into_iter()
        .filter(held)
        .find(|&turn| holds_vine(world, to, turn))
    {
        place_vine(world, to, vine_bit(turn));
        return;
    }
    // Around the corner of the block it holds on to.
    let back = side.opposite();
    if let Some(turn) = turns.into_iter().filter(held).find(|turn| {
        let corner = to + turn.offset();
        empty(world, corner) && holds_vine(world, corner, back)
    }) {
        place_vine(world, to + turn.offset(), vine_bit(back));
    }
}

/// The age of a chorus flower that does not grow any more.
const DEAD_FLOWER_AGE: i32 = 5;

/// Whether the four blocks beside `pos` are empty, `except` aside.
fn alone(world: &impl BlockSource, pos: IVec3, except: Option<Face>) -> bool {
    SIDES
        .into_iter()
        .filter(|&side| Some(side) != except)
        .all(|side| empty(world, pos + side.offset()))
}

/// Whether the blocks up to two steps from `pos` on its level are loaded, and
/// with them (chunks load as whole columns) all a chorus flower there looks at.
fn loaded_around(world: &impl BlockSource, pos: IVec3) -> bool {
    (-2i32..=2).all(|x| {
        let rest = 2 - x.abs();
        (-rest..=rest).all(|z| world.block_at(pos + IVec3::new(x, 0, z)).is_some())
    })
}

fn place_flower<T: UpdateTarget>(world: &mut T, pos: IVec3, age: i32) {
    place(
        world,
        pos,
        BlockId::CHORUS_FLOWER,
        &[("age", StateValue::Int(age))],
    );
}

/// A chorus flower climbs, leaving a stem, or branches out with older
/// flowers; one that can do neither dies. Beside a chunk that is not loaded it
/// waits: what is there may be room.
pub(super) fn tick_chorus_flower<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    rng: &mut impl Rng,
) {
    let above = pos + IVec3::Y;
    let Some(age) = int(world, state, "age").filter(|&age| age < DEAD_FLOWER_AGE) else {
        return;
    };
    if !empty(world, above) || !loaded_around(world, pos) {
        return;
    }
    let (mut climbs, mut rooted) = (false, false);
    match block_id(world, pos - IVec3::Y) {
        Some(BlockId::END_STONE | BlockId::AIR) => climbs = true,
        Some(BlockId::CHORUS_PLANT) => {
            // The stem below, looked at for five blocks, and whether it
            // stands on end stone within them.
            let mut stem = 1;
            for _ in 0..4 {
                let next = block_id(world, pos - IVec3::Y * (stem + 1));
                if next != Some(BlockId::CHORUS_PLANT) {
                    rooted = next == Some(BlockId::END_STONE);
                    break;
                }
                stem += 1;
            }
            climbs = stem < 2 || stem <= rng.gen_range(0..if rooted { 5 } else { 4 });
        }
        _ => {}
    }
    if climbs && alone(world, above, None) && empty(world, above + IVec3::Y) {
        place(world, pos, BlockId::CHORUS_PLANT, &[]);
        place_flower(world, above, age);
        return;
    }
    let mut branched = false;
    if age + 1 < DEAD_FLOWER_AGE {
        for _ in 0..rng.gen_range(0..4) + i32::from(rooted) {
            let side = SIDES[rng.gen_range(0..SIDES.len())];
            let to = pos + side.offset();
            if empty(world, to)
                && empty(world, to - IVec3::Y)
                && alone(world, to, Some(side.opposite()))
            {
                if !branched {
                    place(world, pos, BlockId::CHORUS_PLANT, &[]);
                    branched = true;
                }
                place_flower(world, to, age + 1);
            }
        }
    }
    if !branched {
        place_flower(world, pos, DEAD_FLOWER_AGE);
    }
}

/// A side with the name `minecraft:block_face` has for it.
const FACES: [(Face, &str); 6] = [
    (Face::Down, "down"),
    (Face::Up, "up"),
    (Face::North, "north"),
    (Face::South, "south"),
    (Face::West, "west"),
    (Face::East, "east"),
];

/// Budding amethyst starts a bud on a random side, in air or in a water
/// source, or grows the one that points away from it there.
pub(super) fn tick_budding_amethyst<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    rng: &mut impl Rng,
) {
    if !one_in(rng, 5) {
        return;
    }
    let (side, name) = FACES[rng.gen_range(0..FACES.len())];
    let at = pos + side.offset();
    let Some(state) = world.block_at(at).filter(|_| in_world(at)) else {
        return;
    };
    let face = StateValue::Str(name);
    let water = world
        .registry()
        .liquid_state(state)
        .is_some_and(|liquid| liquid.kind == LiquidKind::Water && liquid.depth == 0);
    let points_away = entry(world, state)
        .and_then(|bud| bud.state_value(state, "minecraft:block_face"))
        == Some(face);
    let next = match block_id(world, at) {
        Some(BlockId::AIR) => BlockId::SMALL_AMETHYST_BUD,
        Some(_) if water => BlockId::SMALL_AMETHYST_BUD,
        Some(BlockId::SMALL_AMETHYST_BUD) if points_away => BlockId::MEDIUM_AMETHYST_BUD,
        Some(BlockId::MEDIUM_AMETHYST_BUD) if points_away => BlockId::LARGE_AMETHYST_BUD,
        Some(BlockId::LARGE_AMETHYST_BUD) if points_away => BlockId::AMETHYST_CLUSTER,
        _ => return,
    };
    place(world, at, next, &[("minecraft:block_face", face)]);
}

/// Whether the block at `pos` is a live coral block.
fn on_coral(world: &impl BlockSource, pos: IVec3) -> bool {
    world
        .block_at(pos)
        .and_then(|state| entry(world, state))
        .is_some_and(|entry| {
            entry.string_id.ends_with("_coral_block")
                && !entry.string_id.starts_with("minecraft:dead_")
        })
}

/// Bone meal on a live sea pickle on coral fills it up to four and grows
/// others in the water over the coral around it.
pub(super) fn feed_sea_pickle<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    rng: &mut impl Rng,
) -> bool {
    if byte(world, state, "dead_bit") == Some(true) || !on_coral(world, pos - IVec3::Y) {
        return false;
    }
    // A diamond of columns, two blocks out along the axes; two layers.
    for x in -2i32..=2 {
        for z in x.abs() - 2..=2 - x.abs() {
            for y in -1..=0 {
                let at = pos + IVec3::new(x, y, z);
                let grows = at != pos
                    && roll(rng, 1.0 / 6.0)
                    && is(world, at, BlockId::WATER)
                    && on_coral(world, at - IVec3::Y);
                if grows {
                    place_pickles(world, at, rng.gen_range(1..=4));
                }
            }
        }
    }
    if let Some(full) = super::state_of(world, BlockId::SEA_PICKLE, &pickles(4)) {
        set(world, pos, full);
    }
    true
}

/// The properties of `count` live sea pickles.
fn pickles(count: i32) -> [(&'static str, StateValue); 2] {
    [
        ("cluster_count", StateValue::Int(count - 1)),
        ("dead_bit", StateValue::Byte(0)),
    ]
}

fn place_pickles<T: UpdateTarget>(world: &mut T, pos: IVec3, count: i32) {
    place(world, pos, BlockId::SEA_PICKLE, &pickles(count));
}
