//! The structures of BDS's Overworld that no pack describes: where they start is
//! [`placement::overworld`]'s, their pieces are `unastar_noise`'s, as in the Nether.

use std::sync::LazyLock;

use unastar_noise::features::JavaState;
use unastar_noise::features::java_blocks::states;
use unastar_noise::java_biomes::JAVA_BIOMES;
use unastar_noise::structures::locate::ring_around;

use super::super::java_view::{self, JavaView};
use super::super::placement;
use super::super::world::BlockWorld;
use super::BedrockGenerator;
use crate::world::ChunkPos;
use crate::world::chunk::MIN_Y;
use crate::world::generator::locate::Conditions;
use crate::world::generator::structures::{JavaStructures, NativeStructureSource};
use crate::world::generator::{JavaDimension, JavaGenerator};

/// Java's biome for the ones only Bedrock has.
const WITHOUT_JAVA: [(&str, &str); 2] = [
    ("minecraft:dappled_forest", "minecraft:forest"),
    ("minecraft:sulfur_caves", "minecraft:dripstone_caves"),
];

/// Java's biome index by Bedrock id.
static JAVA_INDICES: LazyLock<Vec<Option<u8>>> = LazyLock::new(|| {
    let mut indices = vec![None; 256];
    let mut known = |id: u32, name: &str| {
        let index = JAVA_BIOMES.iter().position(|biome| biome.name == name);
        let index = index.and_then(|index| u8::try_from(index).ok());
        indices[id as usize] = Some(index.unwrap_or_else(|| panic!("Java has no biome {name}")));
    };
    for biome in &JAVA_BIOMES {
        known(biome.bedrock_id, biome.name);
    }
    for (bedrock, java) in WITHOUT_JAVA {
        let biome = unastar_data::biomes::iter()
            .find(|biome| biome.identifier == bedrock)
            .unwrap_or_else(|| panic!("Bedrock has no biome {bedrock}"));
        known(biome.id, java);
    }
    indices
});

/// Java's index of the biome with the Bedrock id `id`.
fn java_biome(id: u16) -> u8 {
    let index = JAVA_INDICES.get(usize::from(id)).copied().flatten();
    index.unwrap_or_else(|| panic!("the Bedrock-style Overworld has no biome {id}"))
}

/// How many rings of chunks are searched for a structure without a grid.
const RINGS: i32 = 100;

impl NativeStructureSource for BedrockGenerator {
    fn noise_biome(&self, quart_x: i32, quart_y: i32, quart_z: i32) -> u8 {
        java_biome(self.sample_biome(quart_x << 2, quart_y << 2, quart_z << 2))
    }

    /// Ground up to its highest solid block, then water up to the sea. Structures ask
    /// for heights alone, and those come from the cached terrain of the chunk.
    fn base_column(&self, x: i32, z: i32, out: &mut [JavaState]) {
        let ground = self.raw_height(x, z);
        for (state, y) in out.iter_mut().zip(MIN_Y..) {
            *state = if y < ground {
                states::STONE
            } else if y < JavaGenerator::SEA_LEVEL {
                states::WATER
            } else {
                states::AIR
            };
        }
    }
}

impl BedrockGenerator {
    /// The structures BDS builds in code, which came with version 3.
    pub(super) fn built_in_code() -> JavaStructures {
        JavaStructures::new(JavaDimension::Overworld).placed_by(placement::overworld)
    }

    /// Place what of them lies in the chunk `origin`.
    pub(super) fn place_built_in_code<W: BlockWorld>(&self, world: &mut W, origin: ChunkPos) {
        let Some(structures) = &self.built_in_code else {
            return;
        };
        let biome = |id: u16, _: i32, _: i32| java_biome(id);
        let mut view = JavaView::new(
            world,
            JavaDimension::Overworld,
            self.core.seed,
            origin,
            &biome,
        );
        java_view::place_structures(&mut view, structures, self, origin, 0);
    }

    /// Whether `name` is one of them that this world has.
    pub(super) fn builds_in_code(&self, name: &str) -> bool {
        self.built_in_code.is_some()
            && unastar_data::structure_names::java(name)
                .iter()
                .any(|name| name == "minecraft:mineshaft")
    }

    /// The mineshaft BDS names when asked in the block column `from`: the first in the
    /// square rings of chunks around it, by the corner of its chunk.
    pub(super) fn nearest_mineshaft(
        &self,
        from: (i32, i32),
        Conditions { accept, go_on }: Conditions<'_>,
    ) -> Option<(i32, i32)> {
        for ring in 0..=RINGS {
            if !go_on() {
                return None;
            }
            let found = ring_around(from.0 >> 4, from.1 >> 4, ring).find(|&(x, z)| {
                placement::overworld(self.core.seed, "minecraft:mineshafts", x, z).is_some()
                    && accept(ChunkPos::new(x, z))
            });
            if let Some((x, z)) = found {
                return Some((x * 16, z * 16));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::generated;
    use super::*;

    #[test]
    fn every_biome_of_the_climate_has_one_of_java() {
        let mut known = 0;
        for id in 0..256u16 {
            if JAVA_INDICES[usize::from(id)].is_some() {
                assert!(usize::from(java_biome(id)) < JAVA_BIOMES.len());
                known += 1;
            }
        }
        assert!(known > 55, "{known}");
        for (bedrock, java) in WITHOUT_JAVA {
            let biome = unastar_data::biomes::iter().find(|biome| biome.identifier == bedrock);
            let id = u16::try_from(biome.unwrap().id).unwrap();
            assert!(generated::biome(id).is_some());
            assert_eq!(JAVA_BIOMES[usize::from(java_biome(id))].name, java);
        }
    }

    /// Every question for a mineshaft at three seeds (`placement` has the same for the
    /// rule alone); older versions of the generator have none.
    #[test]
    fn mineshafts_are_located_as_by_bds() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/bds_1_26_51_overworld_structures.json"
        )))
        .unwrap();
        use crate::world::generator::Finder;
        for seed in [12345, 987_654_321, -7] {
            let generator = BedrockGenerator::new(seed);
            assert!(generator.makes("mineshaft"));
            for row in fixture[seed.to_string()]["mineshaft"].as_array().unwrap() {
                let at = |i: usize| row[i].as_i64().unwrap() as i32;
                let conditions = Conditions {
                    accept: &mut |_| true,
                    go_on: &|| true,
                };
                let found = generator.nearest_structure("mineshaft", (at(0), at(1)), conditions);
                assert_eq!(found, Some((at(2), at(3))), "seed {seed}: {row}");
            }
        }
        assert!(!BedrockGenerator::of_version(12345, 2).makes("mineshaft"));
    }
}
