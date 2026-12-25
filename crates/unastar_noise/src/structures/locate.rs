//! The nearest start of a structure, found without generating a chunk.
//!
//! A set's placement names one chunk per region of the world, so a search walks
//! the regions in square rings around where it begins, tries the chunks of a
//! ring from the nearest to the farthest, and stops when no farther ring can
//! hold a nearer start. Whether a structure really starts in a chunk is decided
//! by the code that generates it ([`super::manager`]).
//!
//! Java walks rings too but takes the first start of a ring, which need not be
//! the nearest one. What BDS does is not measured, so this is the plain answer.
//!
//! Starts tried on the way are not kept: the start cache of a dimension lives
//! as long as its world. The one that is found is kept, so that the chunk
//! generates what the search promised.

use super::context::StructureContext;
use super::generated::{STRUCTURE_SETS, STRUCTURES};
use super::manager::{StructureManager, start_of_set};
use super::placement::{PlacementKind, is_structure_chunk};
use super::rings::MOVED;

/// How much a search may do.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Rings of regions looked through around the first one, for each set.
    pub rings: i32,
    /// Chunks in which a start is tried, for all sets together.
    pub starts: usize,
}

/// A chunk a placement picked, and the block column commands and maps point to
/// for a start in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Candidate {
    pub block: (i32, i32),
    pub chunk: (i32, i32),
}

/// A chunk with a start of a wanted structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    /// Its index in the structure table.
    pub structure: u16,
    pub at: Candidate,
}

/// The index of the structure called `name`.
pub fn structure_named(name: &str) -> Option<u16> {
    let at = STRUCTURES.iter().position(|def| def.name == name)?;
    u16::try_from(at).ok()
}

/// The regions `ring` steps around (`x`, `z`), row by row.
pub fn ring_around(x: i32, z: i32, ring: i32) -> impl Iterator<Item = (i32, i32)> {
    (-ring..=ring).flat_map(move |dx| {
        let step = if dx.abs() == ring { 1 } else { 2 * ring };
        (-ring..=ring)
            .step_by(step.max(1) as usize)
            .map(move |dz| (x + dx, z + dz))
    })
}

/// The nearest of what a search tried so far.
pub struct Nearest<T> {
    /// The block column the search begins at.
    from: (i32, i32),
    /// Starts it may still try.
    starts: usize,
    best: Option<(i64, T)>,
}

impl<T> Nearest<T> {
    pub fn new(from: (i32, i32), starts: usize) -> Self {
        Self {
            from,
            starts,
            best: None,
        }
    }

    pub fn into_best(self) -> Option<T> {
        self.best.map(|(_, best)| best)
    }

    /// The squared distance to a candidate.
    fn distance(&self, candidate: Candidate) -> i64 {
        let [dx, dz] = [
            i64::from(candidate.block.0) - i64::from(self.from.0),
            i64::from(candidate.block.1) - i64::from(self.from.1),
        ];
        dx * dx + dz * dz
    }

    /// Whether something at least `blocks` away can still be the nearest.
    fn can_improve(&self, blocks: i64) -> bool {
        self.best
            .as_ref()
            .is_none_or(|(best, _)| blocks <= 0 || blocks * blocks < *best)
    }

    /// Try `start` at `candidate`. `false` when the search has done all it may.
    fn attempt(
        &mut self,
        candidate: Candidate,
        start: &mut dyn FnMut((i32, i32)) -> Option<T>,
    ) -> bool {
        let distance = self.distance(candidate);
        if self
            .best
            .as_ref()
            .is_some_and(|(best, _)| distance >= *best)
        {
            return true;
        }
        if self.starts == 0 {
            return false;
        }
        self.starts -= 1;
        if let Some(found) = start(candidate.chunk) {
            self.best = Some((distance, found));
        }
        true
    }

    /// Walk the regions of `spacing` chunks in `rings` rings. `candidate` gives
    /// the chunk the placement picked in a region, `start` what starts there.
    /// `false` when the search has done all it may, or `go_on` ended it.
    pub fn regions(
        &mut self,
        (spacing, rings): (i32, i32),
        candidate: &dyn Fn(i32, i32) -> Option<Candidate>,
        start: &mut dyn FnMut((i32, i32)) -> Option<T>,
        go_on: &dyn Fn() -> bool,
    ) -> bool {
        let region = |block: i32| (block >> 4).div_euclid(spacing);
        let (x, z) = (region(self.from.0), region(self.from.1));
        for ring in 0..=rings {
            // The nearest any chunk of this ring can be.
            let nearest = (i64::from(ring) - 1) * i64::from(spacing) * 16;
            if !self.can_improve(nearest) {
                return true;
            }
            if !go_on() {
                return false;
            }
            let mut candidates: Vec<_> = ring_around(x, z, ring)
                .filter_map(|(x, z)| candidate(x, z))
                .collect();
            candidates.sort_by_key(|candidate| (self.distance(*candidate), *candidate));
            for candidate in candidates {
                if !self.attempt(candidate, start) {
                    return false;
                }
            }
        }
        true
    }
}

/// Where a start of `set` in `chunk` is said to be.
fn candidate(set: usize, chunk: (i32, i32)) -> Candidate {
    let [x, _, z] = STRUCTURE_SETS[set].placement.locate_offset;
    Candidate {
        block: (chunk.0 * 16 + x, chunk.1 * 16 + z),
        chunk,
    }
}

impl StructureManager {
    /// Whether this dimension can hold one of the `wanted` structures.
    pub fn can_hold(&self, wanted: &[u16]) -> bool {
        self.sets_with(wanted).next().is_some()
    }

    fn sets_with<'a>(&'a self, wanted: &'a [u16]) -> impl Iterator<Item = usize> + 'a {
        self.possible_sets.iter().copied().filter(move |set| {
            STRUCTURE_SETS[*set]
                .structures
                .iter()
                .any(|(structure, _)| wanted.contains(structure))
        })
    }

    /// The nearest start of one of `wanted` to the block column `from`.
    ///
    /// `accept` may turn a chunk with a start down (one that was generated
    /// before, or outside the world); `go_on` is asked before every ring and
    /// ends the search when it answers no.
    pub fn nearest(
        &self,
        ctx: &dyn StructureContext,
        wanted: &[u16],
        from: (i32, i32),
        limits: Limits,
        accept: &mut dyn FnMut(i32, i32) -> bool,
        go_on: &dyn Fn() -> bool,
    ) -> Option<Found> {
        let mut nearest = Nearest::new(from, limits.starts);
        for set in self.sets_with(wanted) {
            let mut start = |chunk: (i32, i32)| {
                let start = start_of_set(ctx, set, chunk.0, chunk.1)?;
                (wanted.contains(&start.structure) && accept(chunk.0, chunk.1)).then(|| Found {
                    structure: start.structure,
                    at: candidate(set, chunk),
                })
            };
            let placement = &STRUCTURE_SETS[set].placement;
            let done = match placement.kind {
                PlacementKind::RandomSpread { spacing, .. } => {
                    let picked = |x: i32, z: i32| {
                        let chunk = placement.potential_chunk(ctx.seed(), x * spacing, z * spacing);
                        is_structure_chunk(&self.rings, set, ctx, chunk.0, chunk.1)
                            .then(|| candidate(set, chunk))
                    };
                    nearest.regions((spacing, limits.rings), &picked, &mut start, go_on)
                }
                PlacementKind::ConcentricRings { .. } => {
                    self.nearest_point(&mut nearest, ctx, set, &mut start, go_on)
                }
            };
            if !done {
                break;
            }
        }
        let found = nearest.into_best()?;
        let (x, z) = found.at.chunk;
        self.starts_in_chunk(ctx, x, z);
        Some(found)
    }

    /// Look at the points of a ring set from the nearest on. `false` when the
    /// search has done all it may.
    fn nearest_point(
        &self,
        nearest: &mut Nearest<Found>,
        ctx: &dyn StructureContext,
        set: usize,
        start: &mut dyn FnMut((i32, i32)) -> Option<Found>,
        go_on: &dyn Fn() -> bool,
    ) -> bool {
        // A point can come this much nearer when it moves.
        const NEARER: i64 = MOVED as i64 * 16 * 2;
        let mut points: Vec<_> = self
            .rings
            .unmoved(set, ctx)
            .into_iter()
            .enumerate()
            .map(|(index, chunk)| (nearest.distance(candidate(set, chunk)).isqrt(), index))
            .collect();
        points.sort_unstable();
        for (distance, index) in points {
            if !nearest.can_improve(distance - NEARER) {
                return true;
            }
            let chunk = self.rings.position(set, ctx, index);
            if !go_on() || !nearest.attempt(candidate(set, chunk), start) {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::generated::{OVERWORLD_BIOMES, biome_index};
    use crate::features::java_blocks::states;
    use crate::features::{Heightmap, JavaState};
    use std::cell::Cell;
    use std::collections::BTreeSet;

    /// Flat land at y 64 with `biome` in every other 512 blocks, plains between.
    struct Stripes {
        seed: i64,
        biome: u8,
    }

    impl StructureContext for Stripes {
        fn seed(&self) -> i64 {
            self.seed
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
        fn noise_biome(&self, x: i32, _: i32, _: i32) -> u8 {
            if (x >> 7) & 1 == 0 {
                self.biome
            } else {
                biome_index("minecraft:plains").unwrap()
            }
        }
        fn base_height(&self, _: i32, _: i32, _: Heightmap) -> i32 {
            64
        }
        fn base_column(&self, _: i32, _: i32, out: &mut [JavaState]) {
            for (i, state) in out.iter_mut().enumerate() {
                *state = if i < 128 { states::STONE } else { states::AIR };
            }
        }
    }

    const FAR: Limits = Limits {
        rings: 100,
        starts: 100_000,
    };

    fn context(biome: &str) -> Stripes {
        Stripes {
            seed: 12345,
            biome: biome_index(biome).unwrap(),
        }
    }

    /// Structures every build can make, whether it has Java's templates or not.
    const CASES: [(&str, &str, i32); 3] = [
        // Random spread, several sets in one place.
        ("minecraft:swamp", "minecraft:swamp_hut", 70),
        // A chance in every chunk.
        ("minecraft:plains", "minecraft:mineshaft", 24),
        // Concentric rings.
        ("minecraft:plains", "minecraft:stronghold", 0),
    ];

    /// The Overworld with no structures but `wanted`: the others may need the
    /// templates.
    fn only(wanted: &[u16]) -> StructureManager {
        let mut manager = StructureManager::new(OVERWORLD_BIOMES);
        manager.possible_sets = manager.sets_with(wanted).collect();
        manager
    }

    #[test]
    fn a_search_finds_the_nearest_start_there_is() {
        for (biome, name, reach) in CASES {
            let ctx = context(biome);
            let wanted = [structure_named(name).unwrap()];
            let manager = only(&wanted);
            for from in [(0, 0), (-700, 300), (513, -1290)] {
                let found = manager
                    .nearest(&ctx, &wanted, from, FAR, &mut |_, _| true, &|| true)
                    .unwrap_or_else(|| panic!("no {name}"));
                assert_eq!(found.structure, wanted[0]);
                let starts = manager.starts_in_chunk(&ctx, found.at.chunk.0, found.at.chunk.1);
                assert!(
                    starts.iter().any(|start| start.structure == wanted[0]),
                    "{name} at {found:?} is what the chunk generates"
                );
                let away = |(x, z): (i32, i32)| {
                    i64::from(x - from.0).pow(2) + i64::from(z - from.1).pow(2)
                };
                // Every chunk around, asked one by one.
                let (cx, cz) = (from.0 >> 4, from.1 >> 4);
                for x in cx - reach..=cx + reach {
                    for z in cz - reach..=cz + reach {
                        let starts = manager.starts_in_chunk(&ctx, x, z);
                        if starts.iter().any(|start| start.structure == wanted[0]) {
                            assert!(
                                away(found.at.block) <= away((x * 16, z * 16)),
                                "{name}: ({x}, {z}) is nearer to {from:?} than {found:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_search_leaves_no_starts_behind_but_the_one_it_found() {
        let ctx = context("minecraft:swamp");
        let manager = StructureManager::new(OVERWORLD_BIOMES);
        let wanted = [structure_named("minecraft:swamp_hut").unwrap()];
        let first = manager.nearest(&ctx, &wanted, (0, 0), FAR, &mut |_, _| true, &|| true);
        assert_eq!(manager.known_chunks(), 1);
        // The next nearest, when the first is turned down.
        let taken = first.unwrap().at.chunk;
        let second = manager
            .nearest(
                &ctx,
                &wanted,
                (0, 0),
                FAR,
                &mut |x, z| (x, z) != taken,
                &|| true,
            )
            .unwrap();
        assert_ne!(second.at.chunk, taken);
        assert_eq!(manager.known_chunks(), 2);
    }

    #[test]
    fn a_search_stops_at_its_limits() {
        let ctx = context("minecraft:plains");
        let manager = StructureManager::new(OVERWORLD_BIOMES);
        // No desert anywhere.
        let wanted = [structure_named("minecraft:desert_pyramid").unwrap()];
        let asked = Cell::new(0);
        let limits = Limits {
            rings: 4,
            starts: usize::MAX,
        };
        let count = || {
            asked.set(asked.get() + 1);
            true
        };
        let mut any = |_, _| true;
        assert_eq!(
            manager.nearest(&ctx, &wanted, (0, 0), limits, &mut any, &count),
            None
        );
        assert_eq!(asked.get(), 5, "the first region and four rings");
        let none = Limits {
            rings: 100,
            starts: 0,
        };
        asked.set(0);
        assert_eq!(
            manager.nearest(&ctx, &wanted, (0, 0), none, &mut any, &count),
            None
        );
        assert_eq!(asked.get(), 1);
        assert_eq!(
            manager.nearest(&ctx, &wanted, (0, 0), FAR, &mut any, &|| false),
            None
        );
        let end_city = [structure_named("minecraft:end_city").unwrap()];
        assert!(!manager.can_hold(&end_city));
        assert!(manager.can_hold(&wanted));
    }

    #[test]
    fn rings_cover_the_plane_once() {
        let mut seen = BTreeSet::new();
        for ring in 0..=6 {
            for region in ring_around(-3, 8, ring) {
                assert!(seen.insert(region), "{region:?} twice");
            }
        }
        assert_eq!(seen.len(), 13 * 13);
    }
}
