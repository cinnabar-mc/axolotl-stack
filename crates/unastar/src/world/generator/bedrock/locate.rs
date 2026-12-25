//! What the Bedrock-style Nether and End know of places they have not generated.
//!
//! BDS does not name the nearest structure. It walks the cells of a structure's grid
//! in square rings around the one it is asked in, each ring by x and then by z, and
//! takes the first with a start; for a fortress it walks chunks in the same way. So
//! all 548 answers of `/locate structure` recorded at seed 12345 come out
//! (`tests/fixtures/bds_1_26_51_seed_12345_structures.json`).
//!
//! Provisional: how far it looks. Ours is 100 cells.

use std::ops::Range;

use unastar_noise::structures::locate::ring_around;

use super::JavaDimension;
use super::placement::{self, Grid};
use super::{BedrockEnd, BedrockNether};
use crate::world::ChunkPos;
use crate::world::generator::Generator;
use crate::world::generator::locate::{Conditions, Finder};
use crate::world::generator::structures::{JavaStructures, NativeStructureSource};

const RINGS: i32 = 100;
/// Places looked at between two questions whether to go on.
const PLACES: usize = 256;

/// The grid of the structure `name` and its full name, if `dimension` has it.
fn wanted(dimension: JavaDimension, name: &str) -> Option<(&'static Grid, &'static str)> {
    unastar_data::structure_names::java(name)
        .iter()
        .find_map(|name| placement::grid_of(dimension, name))
}

/// The chunk of the start BDS names first when asked in the chunk `from`; `starts`
/// says whether the wanted structure starts in a chunk of the grid.
pub(super) fn first(
    grid: &Grid,
    seed: i64,
    from: ChunkPos,
    by_chunks: bool,
    starts: &mut dyn FnMut(ChunkPos) -> bool,
    go_on: &dyn Fn() -> bool,
) -> Option<ChunkPos> {
    let cell = |chunk: i32| chunk.div_euclid(grid.spacing);
    // The ring of chunks a start is in, and it.
    let mut best: Option<(i32, ChunkPos)> = None;
    let mut places = 0;
    for ring in 0..=RINGS {
        // No chunk of this ring of cells is in a nearer ring of chunks.
        let nearest = (ring - 1) * grid.spacing + 1;
        if best.is_some_and(|(away, _)| away < nearest) {
            break;
        }
        for (x, z) in ring_around(cell(from.x), cell(from.z), ring) {
            if places % PLACES == 0 && !go_on() {
                return None;
            }
            places += 1;
            let at = grid.start(seed, x, z);
            let away = (at.x - from.x).abs().max((at.z - from.z).abs());
            let rank = (away, at.x, at.z);
            if best.is_some_and(|(away, best)| (away, best.x, best.z) <= rank) || !starts(at) {
                continue;
            }
            if !by_chunks {
                return Some(at);
            }
            best = Some((away, at));
        }
    }
    best.map(|(_, at)| at)
}

fn nearest<S: NativeStructureSource>(
    (dimension, seed): (JavaDimension, i64),
    structures: &JavaStructures,
    source: &S,
    name: &str,
    from: (i32, i32),
    conditions: Conditions<'_>,
) -> Option<(i32, i32)> {
    let (grid, wanted) = wanted(dimension, name)?;
    let Conditions { accept, go_on } = conditions;
    let context = structures.context(seed, source);
    let mut starts = |at: ChunkPos| {
        placement::structure(seed, grid.set, at.x, at.z)
            .is_some_and(|placed| placed.structure == wanted)
            && (structures.manager.starts_in_chunk(&context, at.x, at.z))
                .iter()
                .any(|start| start.def().name == wanted)
            && accept(at)
    };
    let fortress = wanted == "minecraft:fortress";
    let from = ChunkPos::new(from.0 >> 4, from.1 >> 4);
    let at = first(grid, seed, from, fortress, &mut starts, go_on)?;
    // The corner of a fortress's chunk, the middle of the others'.
    let within = if fortress { 0 } else { 8 };
    Some((at.x * 16 + within, at.z * 16 + within))
}

/// One above the highest block of a column.
fn ground<S: NativeStructureSource>(source: &S, x: i32, z: i32, heights: Range<i32>) -> i32 {
    let mut column = vec![unastar_noise::features::java_blocks::states::AIR; heights.len()];
    source.base_column(x, z, &mut column);
    let top = column.iter().rposition(|state| !state.is_air());
    top.map_or(heights.start, |top| heights.start + top as i32 + 1)
}

impl Finder for BedrockNether {
    fn makes(&self, name: &str) -> bool {
        wanted(JavaDimension::Nether, name).is_some()
    }

    fn nearest_structure(
        &self,
        name: &str,
        from: (i32, i32),
        conditions: Conditions<'_>,
    ) -> Option<(i32, i32)> {
        let world = (JavaDimension::Nether, self.seed());
        nearest(world, self.structures(), self, name, from, conditions)
    }

    fn biome_at(&self, x: i32, _y: i32, z: i32) -> u32 {
        self.block_biome(x, z)
    }

    fn surface(&self, x: i32, z: i32) -> i32 {
        ground(self, x, z, self.world_bounds())
    }
}

impl Finder for BedrockEnd {
    fn makes(&self, name: &str) -> bool {
        wanted(JavaDimension::End, name).is_some()
    }

    fn nearest_structure(
        &self,
        name: &str,
        from: (i32, i32),
        conditions: Conditions<'_>,
    ) -> Option<(i32, i32)> {
        let world = (JavaDimension::End, self.seed());
        nearest(world, self.structures(), self, name, from, conditions)
    }

    /// BDS's End is one biome.
    fn biome_at(&self, _x: i32, _y: i32, _z: i32) -> u32 {
        unastar_noise::java_biomes::JavaBiome::TheEnd
            .data()
            .bedrock_id
    }

    fn surface(&self, x: i32, z: i32) -> i32 {
        ground(self, x, z, self.world_bounds())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every question of the recording, for all four structures.
    #[test]
    fn locate_answers_as_bds() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/bds_1_26_51_seed_12345_structures.json"
        )))
        .unwrap();
        let (nether, end) = (BedrockNether::new(12345), BedrockEnd::new(12345));
        let mut wrong = Vec::new();
        let mut asked = 0;
        for name in ["fortress", "bastion_remnant", "ruined_portal", "end_city"] {
            let finder: &dyn Finder = if name == "end_city" { &end } else { &nether };
            assert!(finder.makes(name));
            for row in fixture[name]["asked"].as_array().unwrap() {
                let at = |i: usize| row[i].as_i64().unwrap() as i32;
                let conditions = Conditions {
                    accept: &mut |_| true,
                    go_on: &|| true,
                };
                let found = finder.nearest_structure(name, (at(0), at(1)), conditions);
                asked += 1;
                if found != Some((at(2), at(3))) {
                    wrong.push((name, at(0), at(1), (at(2), at(3)), found));
                }
            }
        }
        assert_eq!(asked, 548);
        assert!(wrong.is_empty(), "{} wrong: {wrong:?}", wrong.len());
        // Whoever asked may go away: it asks at the start and every 256 places.
        let asked = std::cell::Cell::new(0);
        let conditions = Conditions {
            accept: &mut |_| false,
            go_on: &|| asked.replace(asked.get() + 1) < 3,
        };
        assert_eq!(
            nether.nearest_structure("fortress", (0, 0), conditions),
            None
        );
        assert_eq!(asked.get(), 4);
        // Structures of other dimensions are not here.
        assert!(!nether.makes("end_city") && !nether.makes("village") && !end.makes("fortress"));
    }
}
