//! `minecraft:structure_template_feature`: place a compiled structure
//! template after checking its constraints (Mojang's feature documentation).
//!
//! - The template layer `ground_level` is aligned with the input position
//!   (the template is lowered by `ground_level`).
//! - `facing_direction` picks the rotation (random by default). With
//!   `rotate_around_center` the rotated footprint is centred on the input;
//!   otherwise the rotated footprint starts at the input (its minimum corner).
//! - `adjustment_radius` searches horizontal offsets in rings of growing
//!   distance (dx ascending inside a ring) and places at the first valid one.
//! - Constraints: `block_intersection` requires every non-void template cell
//!   (only motion-blocking ones with
//!   `only_check_intersection_for_motion_blocking_blocks`) to cover an
//!   allowlisted world block; `unburied` requires air directly above every
//!   footprint column; `grounded` requires a solid block under every
//!   footprint column at the ground level; `leveled` samples the terrain
//!   halfway along each side of the footprint: a solid block with a
//!   non-solid block above must exist within `max_steepness` of the input y.

#[cfg(feature = "bedrock-worldgen")]
use super::super::generated::{self, bb, props};
#[cfg(not(feature = "bedrock-worldgen"))]
use super::super::runtime::{bb, props};
use super::super::world::{BlockPos, BlockWorld, Ctx};
use unastar_bedrock_codegen::structures::{KEEP_LAYER, rotate_offset};

/// Rotation choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Facing {
    Random,
    /// Clockwise quarter turns.
    Fixed(u8),
}

/// `block_intersection` constraint.
#[derive(Debug, Clone, Copy)]
pub struct Intersection<F = fn(u32) -> bool> {
    pub allowed: F,
    pub motion_blocking_only: bool,
}

/// Compiled feature parameters.
#[derive(Debug, Clone, Copy)]
pub struct Params<F = fn(u32) -> bool> {
    /// Index into `generated::STRUCTURE_TEMPLATES`.
    pub template: u16,
    pub adjustment_radius: i32,
    pub ground_level: i32,
    pub facing: Facing,
    pub rotate_around_center: bool,
    pub grounded: bool,
    pub unburied: bool,
    /// `leveled.max_steepness`, when the constraint is present.
    pub leveled: Option<i32>,
    pub intersection: Option<Intersection<F>>,
}

/// Integer square root of a non-negative value.
fn isqrt(v: i32) -> i32 {
    let mut r = (v as f64).sqrt() as i32;
    while r * r > v {
        r -= 1;
    }
    while (r + 1) * (r + 1) <= v {
        r += 1;
    }
    r
}

/// Geometry needed by the same constraints on packed and runtime templates.
pub(crate) trait Shape {
    fn size(&self) -> [i32; 3];
    fn blocks(&self, rotation: u8) -> impl Iterator<Item = ([i32; 3], u32)>;
    fn stamp<W: BlockWorld>(&self, ctx: &mut Ctx<'_, W>, origin: BlockPos, rotation: u8);
}

#[cfg(feature = "bedrock-worldgen")]
impl Shape for super::super::structures::Template {
    fn size(&self) -> [i32; 3] {
        self.size
    }
    fn blocks(&self, rotation: u8) -> impl Iterator<Item = ([i32; 3], u32)> {
        self.cells()
            .map(move |(_, cell, entry)| (cell, self.state(entry, rotation)[0]))
    }
    fn stamp<W: BlockWorld>(&self, ctx: &mut Ctx<'_, W>, origin: BlockPos, rotation: u8) {
        self.place(ctx, origin, rotation);
    }
}

/// World position of a rotated local cell.
pub(crate) fn at(origin: BlockPos, [x, y, z]: [i32; 3], rotation: u8) -> BlockPos {
    let (x, z) = rotate_offset(x, z, rotation);
    origin.offset(x, y, z)
}

struct Footprint {
    min: BlockPos,
    max: BlockPos,
}

impl Footprint {
    /// Inclusive extents, anchored at the unrotated template origin.
    fn new(origin: BlockPos, size: [i32; 3], rotation: u8) -> Self {
        let end = at(origin, size.map(|n| n - 1), rotation);
        Self {
            min: BlockPos::new(origin.x.min(end.x), origin.y, origin.z.min(end.z)),
            max: BlockPos::new(origin.x.max(end.x), end.y, origin.z.max(end.z)),
        }
    }

    /// Centre rounded towards the larger coordinate.
    fn center_xz(&self) -> (i32, i32) {
        (
            self.min.x + (self.max.x - self.min.x + 1) / 2,
            self.min.z + (self.max.z - self.min.z + 1) / 2,
        )
    }
}

/// Place the template; `Some(position)` of the accepted placement.
#[cfg(feature = "bedrock-worldgen")]
pub fn place<W: BlockWorld>(ctx: &mut Ctx<'_, W>, pos: BlockPos, p: &Params) -> Option<BlockPos> {
    let t = generated::STRUCTURE_TEMPLATES.get(p.template as usize)?;
    place_shape(ctx, pos, p, t)
}

/// Check the constraints at successive offsets before writing any cells.
pub(crate) fn place_shape<W: BlockWorld, F: Fn(u32) -> bool>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
    p: &Params<F>,
    t: &impl Shape,
) -> Option<BlockPos> {
    let rotation = match p.facing {
        Facing::Random => ctx.rng.next_int(4) as u8,
        Facing::Fixed(r) => r % 4,
    };
    let local = Footprint::new(BlockPos::new(0, 0, 0), t.size(), rotation);
    let (shift_x, shift_z) = if p.rotate_around_center {
        let (cx, cz) = local.center_xz();
        (-cx, -cz)
    } else {
        (-local.min.x, -local.min.z)
    };
    let r = p.adjustment_radius.max(0);
    for ring in 0..=r * r {
        for dx in -r..=r {
            let rest = ring - dx * dx;
            if rest < 0 {
                continue;
            }
            let dz = isqrt(rest);
            if dz * dz != rest {
                continue;
            }
            let options = if dz == 0 { 1 } else { 2 };
            for dz in [-dz, dz].into_iter().take(options) {
                let at = pos.offset(dx, 0, dz);
                let origin = BlockPos::new(at.x + shift_x, at.y - p.ground_level, at.z + shift_z);
                if fits(ctx, t, origin, rotation, at, p) {
                    t.stamp(ctx, origin, rotation);
                    return Some(at);
                }
            }
        }
    }
    None
}

/// Terrain surface sample at column `(x, z)`: a solid block with a non-solid
/// block above, searched within `steepness` of `y`.
fn level_sample<W: BlockWorld>(ctx: &Ctx<'_, W>, x: i32, y: i32, z: i32, steepness: i32) -> bool {
    (y.saturating_sub(steepness).max(ctx.world.min_y())
        ..=y.saturating_add(steepness).min(ctx.world.max_y()))
        .any(|top| {
            props::is_solid(ctx.get(BlockPos::new(x, top - 1, z)))
                && !props::is_solid(ctx.get(BlockPos::new(x, top, z)))
        })
}

fn fits<W: BlockWorld, F: Fn(u32) -> bool>(
    ctx: &mut Ctx<'_, W>,
    t: &impl Shape,
    origin: BlockPos,
    rotation: u8,
    at: BlockPos,
    p: &Params<F>,
) -> bool {
    let bbox = Footprint::new(origin, t.size(), rotation);
    if !ctx.in_height(bbox.min.y) || !ctx.in_height(bbox.max.y) {
        return false;
    }
    if let Some(steepness) = p.leveled {
        let (cx, cz) = bbox.center_xz();
        let samples = [
            (bbox.min.x, cz),
            (bbox.max.x, cz),
            (cx, bbox.min.z),
            (cx, bbox.max.z),
        ];
        if !samples
            .iter()
            .all(|&(x, z)| level_sample(ctx, x, at.y, z, steepness))
        {
            return false;
        }
    }
    if p.unburied {
        let y = bbox.max.y + 1;
        for x in bbox.min.x..=bbox.max.x {
            for z in bbox.min.z..=bbox.max.z {
                if ctx.get(BlockPos::new(x, y, z)) != bb::AIR {
                    return false;
                }
            }
        }
    }
    if p.grounded {
        for x in bbox.min.x..=bbox.max.x {
            for z in bbox.min.z..=bbox.max.z {
                if !props::is_solid(ctx.get(BlockPos::new(x, at.y - 1, z))) {
                    return false;
                }
            }
        }
    }
    if let Some(i) = &p.intersection {
        for (cell, primary) in t.blocks(rotation) {
            if i.motion_blocking_only && (primary == KEEP_LAYER || !props::blocks_motion(primary)) {
                continue;
            }
            if !(i.allowed)(ctx.get(self::at(origin, cell, rotation))) {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::isqrt;

    #[test]
    fn integer_square_roots() {
        for v in 0..2000 {
            let r = isqrt(v);
            assert!(r * r <= v && (r + 1) * (r + 1) > v, "{v}");
        }
    }
}
