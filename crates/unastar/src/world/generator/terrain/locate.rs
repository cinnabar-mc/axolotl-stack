//! What the Java-style generator knows of places it has not generated.

use unastar_noise::features::Heightmap;
use unastar_noise::structures::context::StructureContext;
use unastar_noise::structures::locate::{Found, Limits, structure_named};
use unastar_noise::structures::start::StructureKind;

use super::{JavaDimension, JavaGenerator};
use crate::world::ChunkPos;
use crate::world::generator::Generator;
use crate::world::generator::locate::{Conditions, Finder};

/// 100 rings are what Java looks through for `/locate`.
const LIMITS: Limits = Limits {
    rings: 100,
    starts: 20_000,
};

/// The structures `name` stands for.
fn wanted(name: &str) -> Vec<u16> {
    unastar_data::structure_names::java(name)
        .iter()
        .filter_map(|name| structure_named(name))
        .collect()
}

impl JavaGenerator {
    /// The block column a found start is named by. Java names the corner of its chunk
    /// (buried treasure apart), where some have nothing: the first staircase of a
    /// stronghold and the first room of a mineshaft begin two blocks further in, a
    /// turned shipwreck lies beside it. Whoever digs there passes them by, so these are
    /// named by the middle of their first piece, as BDS names the structures its packs
    /// define.
    ///
    /// Where BDS names ruined portals and what the Nether and the End have is measured;
    /// [`crate::world::search`] does that from the chunk.
    fn named_at(&self, found: Found) -> (i32, i32) {
        let (chunk_x, chunk_z) = found.at.chunk;
        let (x, z) = found.at.block;
        let starts = self.structure_starts(chunk_x, chunk_z);
        let start = starts
            .iter()
            .find(|start| start.structure == found.structure);
        let Some(start) = start else {
            return (x, z);
        };
        let measured = self.options.dimension != JavaDimension::Overworld
            || matches!(start.def().kind, StructureKind::RuinedPortal { .. });
        let mut boxes = start.pieces.iter().map(|piece| piece.bbox());
        if measured || boxes.any(|piece| piece.intersects_xz(x, z, x, z)) {
            return (x, z);
        }
        let middle = start.pieces[0].bbox().center();
        (middle.x, middle.z)
    }
}

impl Finder for JavaGenerator {
    fn makes(&self, name: &str) -> bool {
        self.options.generate_structures && self.structures.manager.can_hold(&wanted(name))
    }

    fn nearest_structure(
        &self,
        name: &str,
        from: (i32, i32),
        conditions: Conditions<'_>,
    ) -> Option<(i32, i32)> {
        if !self.options.generate_structures {
            return None;
        }
        let context = self.structures.context(self.seed, self);
        let Conditions { accept, go_on } = conditions;
        self.structures
            .manager
            .nearest(
                &context,
                &wanted(name),
                from,
                LIMITS,
                &mut |x, z| accept(ChunkPos::new(x, z)),
                go_on,
            )
            .map(|found| self.named_at(found))
    }

    fn biome_at(&self, x: i32, y: i32, z: i32) -> u32 {
        self.bedrock_biome(self.sample_biome(x, y, z))
    }

    fn surface(&self, x: i32, z: i32) -> i32 {
        let context = self.structures.context(self.seed, self);
        context.base_height(x, z, Heightmap::WorldSurfaceWg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every Java structure a name stands for is one of the generator's.
    #[test]
    fn every_structure_name_is_a_structure() {
        for name in ["village", "temple", "ruined_portal", "buried_mineshaft"] {
            let known = unastar_data::structure_names::java(name).len();
            assert!(known > 1, "{name}");
            assert_eq!(wanted(name).len(), known, "{name}");
        }
    }
}
