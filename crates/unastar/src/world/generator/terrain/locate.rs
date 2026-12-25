//! What the Java-style generator knows of places it has not generated.

use unastar_noise::features::Heightmap;
use unastar_noise::structures::context::StructureContext;
use unastar_noise::structures::locate::{Limits, structure_named};

use super::JavaGenerator;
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
            .map(|found| found.at.block)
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
