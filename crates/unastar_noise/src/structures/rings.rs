//! Demand-resolved concentric-ring placements. Each point keeps the exact fork
//! drawn by Java's sequential ring walk; biome relocation is independent per point.
//!
//! A 112-block biome search around `(chunk * 16 + 8)` visits quart offsets
//! `[-28, 28]` around `chunk * 4 + 2`. Converting the selected quart to a chunk
//! therefore moves each axis by at most seven chunks, including negative positions.
//! Only points inside that square can possibly answer a placement query.

use super::context::StructureContext;
use super::placement::PlacementKind;
use crate::features::random::LegacyRandom;
use std::sync::OnceLock;

/// Per-dimension, single-flight ring positions, resolved only where requested.
pub struct RingPositions {
    cells: Vec<OnceLock<SetRings>>,
}

impl RingPositions {
    pub fn new(set_count: usize) -> Self {
        Self {
            cells: (0..set_count).map(|_| OnceLock::new()).collect(),
        }
    }

    pub fn contains(&self, set: usize, ctx: &dyn StructureContext, x: i32, z: i32) -> bool {
        self.set(set, ctx).contains(ctx, x, z)
    }

    /// Where the points of a ring set lie before each moves to a fitting
    /// biome, by at most [`MOVED`] chunks along each axis.
    pub fn unmoved(&self, set: usize, ctx: &dyn StructureContext) -> Vec<(i32, i32)> {
        let rings = self.set(set, ctx);
        rings.points.iter().map(|point| point.chunk).collect()
    }

    /// Where the `index`th point of a ring set lies.
    pub fn position(&self, set: usize, ctx: &dyn StructureContext, index: usize) -> (i32, i32) {
        let rings = self.set(set, ctx);
        rings.points[index].position(ctx, rings.preferred)
    }

    /// The placement of `set` whose chunk's corner is nearest to a block.
    pub fn nearest(
        &self,
        set: usize,
        ctx: &dyn StructureContext,
        x: i32,
        z: i32,
    ) -> Option<(i32, i32)> {
        self.set(set, ctx).nearest(ctx, x, z)
    }

    fn set(&self, set: usize, ctx: &dyn StructureContext) -> &SetRings {
        self.cells[set].get_or_init(
            || match super::generated::STRUCTURE_SETS[set].placement.kind {
                PlacementKind::ConcentricRings {
                    distance,
                    spread,
                    count,
                    preferred_biomes,
                } => SetRings::new(ctx.seed(), distance, spread, count, preferred_biomes),
                PlacementKind::RandomSpread { .. } => {
                    panic!("ring query for random-spread set")
                }
            },
        )
    }
}

/// How far a point moves to a fitting biome, in chunks along each axis (see
/// the module docs).
pub const MOVED: i32 = 7;

struct RingPoint {
    chunk: (i32, i32),
    random: LegacyRandom,
    relocated: OnceLock<(i32, i32)>,
}

impl RingPoint {
    fn position(&self, ctx: &dyn StructureContext, preferred: u128) -> (i32, i32) {
        *self
            .relocated
            .get_or_init(|| relocate(ctx, self.chunk, preferred, &mut self.random.clone()))
    }
}

struct SetRings {
    points: Vec<RingPoint>,
    preferred: u128,
}

impl SetRings {
    fn new(seed: i64, distance: i32, spread: i32, count: i32, preferred: u128) -> Self {
        let mut points = Vec::with_capacity(count as usize);
        let mut random = LegacyRandom::new(seed);
        let mut angle = random.next_double() * std::f64::consts::PI * 2.0;
        let mut in_ring = 0;
        let mut ring = 0;
        let mut per_ring = spread;
        for j in 0..count {
            let dist = (4 * distance + distance * ring * 6) as f64
                + (random.next_double() - 0.5) * distance as f64 * 2.5;
            // Java Math.round: floor(x + 0.5), not Rust's ties-away rounding.
            let cx = (angle.cos() * dist + 0.5).floor() as i32;
            let cz = (angle.sin() * dist + 0.5).floor() as i32;
            points.push(RingPoint {
                chunk: (cx, cz),
                random: random.fork(),
                relocated: OnceLock::new(),
            });
            angle += std::f64::consts::PI * 2.0 / per_ring as f64;
            in_ring += 1;
            if in_ring == per_ring {
                ring += 1;
                in_ring = 0;
                per_ring += 2 * per_ring / (ring + 1);
                per_ring = per_ring.min(count - j);
                angle += random.next_double() * std::f64::consts::PI * 2.0;
            }
        }
        Self { points, preferred }
    }

    fn contains(&self, ctx: &dyn StructureContext, x: i32, z: i32) -> bool {
        self.points.iter().any(|point| {
            x.abs_diff(point.chunk.0) <= MOVED as u32
                && z.abs_diff(point.chunk.1) <= MOVED as u32
                && point.position(ctx, self.preferred) == (x, z)
        })
    }

    /// Relocates as few points as it can: the nearest by their places before,
    /// until no other can come nearer than the best.
    fn nearest(&self, ctx: &dyn StructureContext, x: i32, z: i32) -> Option<(i32, i32)> {
        let away = |chunk: (i32, i32)| {
            let far = |chunk: i32, at: i32| f64::from(chunk) * 16.0 - f64::from(at);
            far(chunk.0, x).hypot(far(chunk.1, z))
        };
        let mut points: Vec<(f64, &RingPoint)> = self
            .points
            .iter()
            .map(|point| (away(point.chunk), point))
            .collect();
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        let moves = f64::from(MOVED) * 16.0 * std::f64::consts::SQRT_2;
        let mut best: Option<(f64, (i32, i32))> = None;
        for (before, point) in points {
            if best.is_some_and(|(least, _)| before - moves > least) {
                break;
            }
            let chunk = point.position(ctx, self.preferred);
            let distance = away(chunk);
            if best.is_none_or(|(least, _)| distance < least) {
                best = Some((distance, chunk));
            }
        }
        best.map(|(_, chunk)| chunk)
    }
}

/// Java `findBiomeHorizontal`: reservoir-sample matching quarts in scan order.
fn relocate(
    ctx: &dyn StructureContext,
    chunk: (i32, i32),
    preferred: u128,
    random: &mut LegacyRandom,
) -> (i32, i32) {
    let qx = ((chunk.0 << 4) + 8) >> 2;
    let qz = ((chunk.1 << 4) + 8) >> 2;
    let mut found = None;
    let mut matches = 0;
    for dz in -28..=28 {
        for dx in -28..=28 {
            let bx = qx + dx;
            let bz = qz + dz;
            let biome = ctx.noise_biome(bx, 0, bz);
            if preferred & (1u128 << biome) != 0 {
                if found.is_none() || random.next_int_bounded(matches + 1) == 0 {
                    found = Some((bx >> 2, bz >> 2));
                }
                matches += 1;
            }
        }
    }
    found.unwrap_or(chunk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::{Heightmap, JavaState};
    use std::collections::BTreeSet;

    struct Climate(i64);
    impl StructureContext for Climate {
        fn seed(&self) -> i64 {
            self.0
        }
        fn min_y(&self) -> i32 {
            -64
        }
        fn height(&self) -> i32 {
            384
        }
        fn sea_level(&self) -> i32 {
            63
        }
        fn noise_biome(&self, x: i32, _: i32, z: i32) -> u8 {
            u8::from((x ^ z) & 3 == 0)
        }
        fn base_height(&self, _: i32, _: i32, _: Heightmap) -> i32 {
            panic!("ring relocation does not query terrain")
        }
        fn base_column(&self, _: i32, _: i32, _: &mut [JavaState]) {
            panic!("ring relocation does not query terrain")
        }
    }

    #[test]
    fn selective_rings_equal_eager_relocation_at_both_square_boundaries() {
        for seed in [0, 12345, -91827364] {
            let ctx = Climate(seed);
            for preferred in [0, 1 << 1] {
                let eager = SetRings::new(seed, 32, 3, 128, preferred);
                let expected: BTreeSet<_> = eager
                    .points
                    .iter()
                    .map(|point| relocate(&ctx, point.chunk, preferred, &mut point.random.clone()))
                    .collect();
                let mut queries = BTreeSet::new();
                for point in &eager.points {
                    // Include the +/-7 reachable edges and +/-8 rejected edges,
                    // covering both signs without relying on a particular seed layout.
                    for dx in -8..=8 {
                        for dz in -8..=8 {
                            queries.insert((point.chunk.0 + dx, point.chunk.1 + dz));
                        }
                    }
                }
                let selective = SetRings::new(seed, 32, 3, 128, preferred);
                let actual: BTreeSet<_> = queries
                    .iter()
                    .rev()
                    .copied()
                    .filter(|&(x, z)| selective.contains(&ctx, x, z))
                    .collect();
                assert_eq!(actual, expected, "seed={seed}, preferred={preferred}");
                // The same independent point forks must survive concurrent access.
                let parallel = SetRings::new(seed, 32, 3, 128, preferred);
                let queries: Vec<_> = queries.into_iter().collect();
                let actual: BTreeSet<_> = std::thread::scope(|scope| {
                    let handles: Vec<_> = queries
                        .chunks(queries.len().div_ceil(4))
                        .map(|part| {
                            let (parallel, ctx) = (&parallel, &ctx);
                            scope.spawn(move || {
                                part.iter()
                                    .copied()
                                    .filter(|&(x, z)| parallel.contains(ctx, x, z))
                                    .collect::<Vec<_>>()
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .flat_map(|handle| handle.join().unwrap())
                        .collect()
                });
                assert_eq!(
                    actual, expected,
                    "parallel seed={seed}, preferred={preferred}"
                );
            }
        }
    }

    /// Looking at few points finds what looking at all of them does.
    #[test]
    fn the_nearest_ring_position_is_nearest_of_all() {
        for seed in [0, 12345, -91827364] {
            let ctx = Climate(seed);
            let eager = SetRings::new(seed, 32, 3, 128, 1 << 1);
            let all: Vec<(i32, i32)> = eager
                .points
                .iter()
                .map(|point| point.position(&ctx, eager.preferred))
                .collect();
            for at in [(0, 0), (1500, -900), (-20_000, 7), (400_000, 400_000)] {
                let away = |chunk: (i32, i32)| {
                    let (x, z) = (chunk.0 * 16 - at.0, chunk.1 * 16 - at.1);
                    i64::from(x).pow(2) + i64::from(z).pow(2)
                };
                let few = SetRings::new(seed, 32, 3, 128, 1 << 1);
                let found = few.nearest(&ctx, at.0, at.1).unwrap();
                let least = all.iter().map(|&chunk| away(chunk)).min().unwrap();
                assert_eq!(away(found), least, "seed={seed}, at={at:?}");
            }
        }
        let empty = SetRings::new(12345, 32, 3, 0, 1);
        assert_eq!(empty.nearest(&Climate(12345), 0, 0), None);
    }

    #[test]
    fn empty_ring_set_never_places_even_at_coordinate_extremes() {
        let empty = SetRings::new(12345, 32, 3, 0, 1);
        for (x, z) in [(0, 0), (i32::MIN, i32::MAX), (i32::MAX, i32::MIN)] {
            assert!(!empty.contains(&Climate(12345), x, z));
        }
    }
}
