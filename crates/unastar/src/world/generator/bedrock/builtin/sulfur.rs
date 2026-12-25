//! What BDS places in its sulfur caves beside the spikes: the pools and the
//! springs on the surface above.
//!
//! BDS ships the parts (the potent sulfur a pool gets, the springs with their
//! weights) but no definition of these two. Java 26.3's features `sulfur_pool`
//! and `rooted_sulfur_spring` have the same parts at the same weights, and say
//! what they are: a lake, and a root system.
//!
//! The pools are BDS's draw for draw: two of chunk (86, 50) at seed 12345 have 98 %
//! and 96 % of their water where BDS has it.
//!
//! **unmeasured: to confirm by BDS fixture**: the springs' numbers and the order of
//! their draws; no saved chunk has an attempt under dry land.

use super::super::generated::{self, bb, props};
use super::super::rng::BedrockRandom;
use super::super::world::{BlockPos, BlockWorld, Ctx, OUT_OF_BOUNDS};
use super::plants::RootSystem;

/// The roots under a sulfur spring.
const SPRING_ROOTS: RootSystem = RootSystem {
    column_max_height: 184,
    free_above: 5,
    water_above: 0,
    may_stand: |here, _| bb::air(here),
    root: bb::SULFUR,
    hanging_root: bb::SULFUR,
    hanging_radius: 1,
    hanging_span: 1,
    hanging_attempts: 1,
};

/// `minecraft:sulfur_spring_trail_to_surface_feature` (snapped to a cave's
/// ceiling, so `pos` is the open block under it): one of the shipped springs on
/// the first ground above that is level enough for it, and sulfur in the rock
/// between.
pub fn sulfur_spring_trail_to_surface_feature<W: BlockWorld>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
) -> Option<BlockPos> {
    let spring = generated::f_random_sulfur_spring_with_tuff_feature;
    SPRING_ROOTS.place(ctx, pos, spring)
}

/// Blocks of the box a pool is carved in, along each side and in height; the
/// water stands up to half of it.
const WIDTH: i32 = 16;
const HEIGHT: i32 = 8;
const WATER_HEIGHT: i32 = HEIGHT / 2;

/// The cells of a pool.
struct Carved([bool; (WIDTH * WIDTH * HEIGHT) as usize]);

impl Carved {
    /// Four to seven ellipsoids, clear of the box's sides.
    fn draw(rng: &mut BedrockRandom) -> Self {
        let mut cells = Self([false; (WIDTH * WIDTH * HEIGHT) as usize]);
        for _ in 0..4 + rng.next_int(4) {
            let mut draw = |range: f64| rng.next_double() * range;
            let (sx, sy, sz) = (draw(6.0) + 3.0, draw(4.0) + 2.0, draw(6.0) + 3.0);
            let cx = draw(14.0 - sx) + 1.0 + sx / 2.0;
            let cy = draw(4.0 - sy) + 2.0 + sy / 2.0;
            let cz = draw(14.0 - sz) + 1.0 + sz / 2.0;
            let near =
                |at: i32, centre: f64, size: f64| ((f64::from(at) - centre) * 2.0 / size).powi(2);
            for x in 1..WIDTH - 1 {
                for z in 1..WIDTH - 1 {
                    for y in 1..HEIGHT - 1 {
                        if near(x, cx, sx) + near(y, cy, sy) + near(z, cz, sz) < 1.0 {
                            cells.0[Self::index(x, y, z)] = true;
                        }
                    }
                }
            }
        }
        cells
    }

    fn index(x: i32, y: i32, z: i32) -> usize {
        ((x * WIDTH + z) * HEIGHT + y) as usize
    }

    fn has(&self, (x, y, z): (i32, i32, i32)) -> bool {
        let inside = (0..WIDTH).contains(&x) && (0..HEIGHT).contains(&y) && (0..WIDTH).contains(&z);
        inside && self.0[Self::index(x, y, z)]
    }

    /// Whether a cell is beside, above or below the carved ones.
    fn is_shell(&self, (x, y, z): (i32, i32, i32)) -> bool {
        !self.has((x, y, z))
            && [
                (x + 1, y, z),
                (x - 1, y, z),
                (x, y, z + 1),
                (x, y, z - 1),
                (x, y + 1, z),
                (x, y - 1, z),
            ]
            .into_iter()
            .any(|cell| self.has(cell))
    }
}

/// `(x, y, z)` of every cell, in the order the world is written.
fn cells_of_box() -> impl Iterator<Item = (i32, i32, i32)> {
    (0..WIDTH).flat_map(|x| (0..WIDTH).flat_map(move |z| (0..HEIGHT).map(move |y| (x, y, z))))
}

/// `minecraft:sulfur_pool`: vanilla's lake of water in a bed of sulfur, open above,
/// in the first ground at or under `pos`, whatever it is of. It fails where the water would
/// run out or something liquid would run in.
///
/// The box is centred on that: the potent sulfur that follows is searched for
/// within 8 blocks to every side, which is that box.
pub fn sulfur_pool<W: BlockWorld>(ctx: &mut Ctx<'_, W>, pos: BlockPos) -> Option<BlockPos> {
    let mut ground = pos;
    while bb::air(ctx.get(ground)) && ground.y > ctx.world.min_y() + WATER_HEIGHT {
        ground = ground.below();
    }
    if ground.y <= ctx.world.min_y() + WATER_HEIGHT {
        return None;
    }
    let corner = ground.offset(-WIDTH / 2, -WATER_HEIGHT, -WIDTH / 2);
    let at = |(x, y, z): (i32, i32, i32)| corner.offset(x, y, z);
    let carved = Carved::draw(ctx.rng);
    for cell in cells_of_box().filter(|&cell| carved.is_shell(cell)) {
        let id = ctx.get(at(cell));
        let sound = if cell.1 >= WATER_HEIGHT {
            !props::is_liquid(id)
        } else {
            props::is_solid(id) || id == bb::WATER
        };
        if id == OUT_OF_BOUNDS || !sound {
            return None;
        }
    }
    for cell in cells_of_box().filter(|&cell| carved.has(cell)) {
        let inside = if cell.1 >= WATER_HEIGHT {
            bb::AIR
        } else {
            bb::WATER
        };
        let id = ctx.get(at(cell));
        if id != inside && !bb::pool_keeps(id) {
            ctx.set(at(cell), inside);
        }
    }
    for cell in cells_of_box().filter(|&cell| carved.is_shell(cell)) {
        if cell.1 >= WATER_HEIGHT && ctx.rng.next_int(2) == 0 {
            continue;
        }
        let id = ctx.get(at(cell));
        if props::is_solid(id) && !(bb::pool_keeps(id) || bb::leaves(id) || bb::logs(id)) {
            ctx.set(at(cell), bb::SULFUR);
        }
    }
    Some(pos)
}
