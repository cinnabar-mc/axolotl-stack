//! Which jigsaw structures reach into a chunk, from the seed alone: the starts
//! [`place_in_chunk`](super::super::structures::place_in_chunk) places there.

use super::super::generated::{JIGSAW_STRUCTURE_NAMES, JIGSAW_STRUCTURES, STRUCTURE_SETS};
use super::super::structures::{BoundingBox, Tables, generate_start};
use super::BedrockGenerator;
use crate::world::ChunkPos;
use crate::world::chunk::MIN_Y;
use crate::world::generator::proto::WORLD_HEIGHT;
use crate::world::known_structures::{BlockBox, KnownStructure};

fn block_box(from: &BoundingBox) -> BlockBox {
    BlockBox {
        min: glam::IVec3::new(from.min.x, from.min.y, from.min.z),
        max: glam::IVec3::new(from.max.x, from.max.y, from.max.z),
    }
}

impl BedrockGenerator {
    pub(super) fn known_structures(&self, pos: ChunkPos) -> Vec<KnownStructure> {
        let mut known = Vec::new();
        for set in STRUCTURE_SETS.iter() {
            let reach = set
                .structures
                .iter()
                .map(|&(index, _)| JIGSAW_STRUCTURES[usize::from(index)].reach)
                .max()
                .unwrap_or(0);
            let regions = |chunk: i32| {
                (chunk - reach).div_euclid(set.spacing)..=(chunk + reach).div_euclid(set.spacing)
            };
            for region_x in regions(pos.x) {
                for region_z in regions(pos.z) {
                    let (x, z, mut rng) = set.start_chunk(self.core.seed, region_x, region_z);
                    if (x - pos.x).abs() > reach || (z - pos.z).abs() > reach {
                        continue;
                    }
                    let start = generate_start(
                        Tables::vanilla(),
                        &JIGSAW_STRUCTURES,
                        set,
                        &mut rng,
                        x,
                        z,
                        &|x, z| self.surface_height(x, z),
                        &|x, y, z| self.sample_biome(x, y, z),
                        MIN_Y,
                        MIN_Y + WORLD_HEIGHT,
                    );
                    let Some((index, pieces)) = start else {
                        continue;
                    };
                    let boxes = || pieces.iter().map(|piece| block_box(&piece.bbox));
                    let Some(bounds) = boxes().reduce(|a, b| BlockBox {
                        min: a.min.min(b.min),
                        max: a.max.max(b.max),
                    }) else {
                        continue;
                    };
                    let name = JIGSAW_STRUCTURE_NAMES[index];
                    known.extend(KnownStructure::of(pos, name, bounds, boxes()));
                }
            }
        }
        known
    }
}
