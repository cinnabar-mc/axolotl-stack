//! What the Bedrock-style generator knows of places it has not generated. Its
//! structures are the jigsaw ones of the packs; the others BDS builds in code
//! are not made, so none of them is found.

use unastar_noise::structures::locate::{Candidate, Nearest};

use super::super::generated::{JIGSAW_STRUCTURE_NAMES, JIGSAW_STRUCTURES, STRUCTURE_SETS};
use super::super::structures::{StructureSet, Tables, generate_start};
use super::BedrockGenerator;
use crate::world::ChunkPos;
use crate::world::chunk::MIN_Y;
use crate::world::generator::locate::{Conditions, Finder};
use crate::world::generator::proto::WORLD_HEIGHT;

/// Rings of regions looked through, and starts tried: each needs the finished
/// surface of a chunk.
const RINGS: i32 = 100;
const STARTS: usize = 2_000;

/// The index of the jigsaw structure `name` in the generated tables.
fn structure(name: &str) -> Option<u16> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let at = JIGSAW_STRUCTURE_NAMES
        .iter()
        .position(|known| known.strip_prefix("minecraft:") == Some(name))?;
    u16::try_from(at).ok()
}

fn sets_with(wanted: u16) -> impl Iterator<Item = &'static StructureSet> {
    STRUCTURE_SETS
        .iter()
        .filter(move |set| set.structures.iter().any(|(index, _)| *index == wanted))
}

impl Finder for BedrockGenerator {
    fn makes(&self, name: &str) -> bool {
        structure(name).is_some_and(|wanted| sets_with(wanted).next().is_some())
    }

    fn nearest_structure(
        &self,
        name: &str,
        from: (i32, i32),
        conditions: Conditions<'_>,
    ) -> Option<(i32, i32)> {
        let wanted = structure(name)?;
        let Conditions { accept, go_on } = conditions;
        let seed = self.core.seed;
        let mut nearest = Nearest::new(from, STARTS);
        for set in sets_with(wanted) {
            let region = |x: i32, z: i32| {
                let (x, z, _) = set.start_chunk(seed, x, z);
                Some(Candidate {
                    block: (x * 16, z * 16),
                    chunk: (x, z),
                })
            };
            let mut start = |(x, z): (i32, i32)| {
                let region = |chunk: i32| chunk.div_euclid(set.spacing);
                let (_, _, mut rng) = set.start_chunk(seed, region(x), region(z));
                let (index, pieces) = generate_start(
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
                )?;
                // BDS names the middle of the first piece, which stands with a corner in
                // the chunk's: 2 to 4 blocks from it for all 32 camps and trail ruins it
                // was asked for (`bds_1_26_51_seed_*_camps.json`).
                let first = pieces.first()?;
                (index == usize::from(wanted) && accept(ChunkPos::new(x, z)))
                    .then(|| first.bbox.center_xz())
            };
            if !nearest.regions((set.spacing, RINGS), &region, &mut start, go_on) {
                break;
            }
        }
        nearest.into_best()
    }

    fn biome_at(&self, x: i32, y: i32, z: i32) -> u32 {
        u32::from(self.sample_biome(x, y, z))
    }

    fn surface(&self, x: i32, z: i32) -> i32 {
        self.surface_height(x, z)
    }
}
