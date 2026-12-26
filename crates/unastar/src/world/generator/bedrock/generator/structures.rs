//! The structures of BDS's Overworld that no pack describes: where they start is
//! [`placement::overworld`]'s, their pieces are `unastar_noise`'s, as in the Nether.

use std::sync::{Arc, LazyLock};

use unastar_noise::features::JavaState;
use unastar_noise::features::java_blocks::states;
use unastar_noise::java_biomes::JAVA_BIOMES;
use unastar_noise::overworld_biome_source::find_bedrock;
use unastar_noise::structures::locate::ring_around;

use super::super::java_view::{self, JavaView};
use super::super::world::BlockWorld;
use super::super::{locate, placement};
use super::BedrockGenerator;
use crate::world::ChunkPos;
use crate::world::chunk::MIN_Y;
use crate::world::generator::locate::Conditions;
use crate::world::generator::proto::WORLD_HEIGHT;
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

/// The biomes with villages, as the packs say.
static VILLAGE_BIOMES: LazyLock<Vec<u16>> = LazyLock::new(|| {
    unastar_data::biomes::iter()
        .filter(|biome| biome.components.contains_key("minecraft:village_type"))
        .filter_map(|biome| u16::try_from(biome.id).ok())
        .collect()
});

/// The biomes that have outposts beside those with villages. BDS's packs do not say so:
/// they are those of the 72 places `/locate` named, and stony peaks and the cherry
/// grove as in Java Edition.
const OUTPOST_BIOMES: [&str; 6] = [
    "minecraft:grove",
    "minecraft:snowy_slopes",
    "minecraft:jagged_peaks",
    "minecraft:frozen_peaks",
    "minecraft:stony_peaks",
    "minecraft:cherry_grove",
];

/// The other biomes with structures: those `/locate` found them in.
const BIOMES: [(&str, &[&str]); 4] = [
    ("minecraft:desert_pyramid", &["minecraft:desert"]),
    (
        "minecraft:jungle_pyramid",
        &["minecraft:jungle", "minecraft:bamboo_jungle"],
    ),
    ("minecraft:swamp_hut", &["minecraft:swampland"]),
    (
        "minecraft:buried_treasure",
        &["minecraft:beach", "minecraft:cold_beach"],
    ),
];

/// The ids of the biomes with the structure `name`.
fn biomes_with(name: &str) -> &'static [u16] {
    static KNOWN: LazyLock<Vec<(&str, Vec<u16>)>> = LazyLock::new(|| {
        let ids = |names: &[&str]| -> Vec<u16> {
            unastar_data::biomes::iter()
                .filter(|biome| names.contains(&biome.identifier.as_str()))
                .filter_map(|biome| u16::try_from(biome.id).ok())
                .collect()
        };
        let mut known: Vec<_> = (BIOMES.iter())
            .map(|(name, biomes)| (*name, ids(biomes)))
            .collect();
        let mut outposts = VILLAGE_BIOMES.clone();
        outposts.extend(ids(&OUTPOST_BIOMES));
        known.push(("minecraft:pillager_outpost", outposts));
        known.push(("minecraft:village", VILLAGE_BIOMES.clone()));
        known
    });
    (KNOWN.iter().find(|(known, _)| *known == name)).map_or(&[], |(_, biomes)| biomes)
}

/// Whether the biome in the middle of a chunk has the structure `name`.
fn suits(core: &JavaGenerator, name: &str, at: ChunkPos) -> bool {
    // High up there are no caves, whose biomes are not the surface's.
    let top = MIN_Y + WORLD_HEIGHT;
    let id = find_bedrock(&core.sample_climate(at.x * 16 + 8, top, at.z * 16 + 8));
    biomes_with(name).contains(&id)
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
    /// With the structures BDS builds in code, which came with version 3.
    pub(super) fn with_structures_built_in_code(mut self) -> Self {
        let village = |at: ChunkPos| suits(&self.core, "minecraft:village", at);
        self.strongholds = placement::strongholds_below_villages(self.core.seed, &village);
        let (below_villages, core) = (self.strongholds.clone(), Arc::clone(&self.core));
        let structures = JavaStructures::new(JavaDimension::Overworld)
            .placed_by(move |seed, set, x, z| {
                let suits = |name: &str, at: ChunkPos| suits(&core, name, at);
                placement::overworld(seed, &below_villages, &suits, (set, x, z))
            })
            .drawn_by(placement::chunk_random);
        self.built_in_code = Some(structures);
        self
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
                .any(|name| {
                    name == "minecraft:mineshaft"
                        || name == "minecraft:stronghold"
                        || placement::overworld_grid(name).is_some()
                })
    }

    /// Where BDS says that one of them is: a mineshaft by the corner of its chunk, a
    /// stronghold by its stairs.
    pub(super) fn nearest_built_in_code(
        &self,
        name: &str,
        from: (i32, i32),
        conditions: Conditions<'_>,
    ) -> Option<(i32, i32)> {
        if name.trim_start_matches("minecraft:") == "mineshaft" {
            return self.nearest_mineshaft(from, conditions);
        }
        let Conditions { accept, go_on } = conditions;
        let (seed, near) = (self.core.seed, &self.strongholds);
        let names = unastar_data::structure_names::java(name);
        if let Some(grid) = names
            .iter()
            .find_map(|name| placement::overworld_grid(name))
        {
            let from = ChunkPos::new(from.0 >> 4, from.1 >> 4);
            let mut starts =
                |at: ChunkPos| names.iter().any(|name| suits(&self.core, name, at)) && accept(at);
            let at = locate::first(grid, seed, from, false, &mut starts, go_on)?;
            return Some((at.x * 16 + 8, at.z * 16 + 8));
        }
        let at = placement::nearest_stronghold(seed, near, from, accept, go_on)?;
        Some((at.x * 16 + 2, at.z * 16 + 2))
    }

    /// The mineshaft BDS names when asked in the block column `from`: the first in the
    /// square rings of chunks around it, by the corner of its chunk.
    fn nearest_mineshaft(
        &self,
        from: (i32, i32),
        Conditions { accept, go_on }: Conditions<'_>,
    ) -> Option<(i32, i32)> {
        for ring in 0..=RINGS {
            if !go_on() {
                return None;
            }
            let found = ring_around(from.0 >> 4, from.1 >> 4, ring).find(|&(x, z)| {
                placement::mineshaft(self.core.seed, x, z).is_some() && accept(ChunkPos::new(x, z))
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
    }

    /// Every question for a temple, a hut or a treasure at three seeds.
    #[test]
    fn temples_and_treasures_are_located_as_by_bds() {
        use crate::world::generator::Finder;
        let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/bds_1_26_51_overworld_structures.json"
        )))
        .unwrap();
        let mut wrong = std::collections::BTreeMap::new();
        for seed in [12345, 987_654_321, -7] {
            let generator = BedrockGenerator::new(seed);
            for (kind, rows) in fixture[seed.to_string()].as_object().unwrap() {
                let name = kind.split(' ').next().unwrap();
                if name != "temple" && name != "buried_treasure" {
                    continue;
                }
                for row in rows.as_array().unwrap() {
                    let at = |i: usize| row[i].as_i64().unwrap() as i32;
                    let conditions = Conditions {
                        accept: &mut |_| true,
                        go_on: &|| true,
                    };
                    let found = generator.nearest_structure(name, (at(0), at(1)), conditions);
                    let count = wrong.entry(name).or_insert((0, Vec::new()));
                    count.0 += 1;
                    if found != Some((at(2), at(3))) {
                        count.1.push((seed, row.clone(), found));
                    }
                }
            }
        }
        for (name, (asked, wrong)) in wrong {
            println!("{name}: {} of {asked} otherwise: {wrong:?}", wrong.len());
            assert!(wrong.is_empty(), "{name}: {wrong:?}");
        }
    }

    /// Worlds that began before version 3 have none of them, neither in their chunks nor
    /// for `/locate` (decision 0163).
    #[test]
    fn older_worlds_have_no_structures_built_in_code() {
        use crate::world::generator::{Finder, Generator};
        let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/bds_1_26_51_overworld_structures.json"
        )))
        .unwrap();
        for version in 1..=3 {
            let generator = BedrockGenerator::of_version(12345, version);
            for name in ["mineshaft", "stronghold", "pillager_outpost"] {
                assert_eq!(generator.makes(name), version == 3, "{name} in {version}");
                let row = &fixture["12345"][name][0];
                let at = |i: usize| row[i].as_i64().unwrap() as i32;
                let conditions = Conditions {
                    accept: &mut |_| true,
                    go_on: &|| true,
                };
                let found = generator.nearest_structure(name, (at(0), at(1)), conditions);
                assert_eq!(found.is_some(), version == 3, "{name} in {version}");
                let chunk = ChunkPos::new(at(2) >> 4, at(3) >> 4);
                let there = generator.structures_in(chunk);
                let there = (there.iter()).any(|one| one.name.ends_with(name));
                assert_eq!(there, version == 3, "{name} in {version}");
            }
        }
    }

    /// The strongholds below villages at three seeds: the one of -7 that is missing has
    /// a village on its way that BDS does not have.
    #[test]
    fn strongholds_lie_below_the_villages_bds_has_them_below() {
        for (seed, known) in [
            (12345, [(91, -52), (17, 177), (151, 218)]),
            (987_654_321, [(-60, -27), (-54, 50), (52, -181)]),
            (-7, [(51, 11), (16, 123), (-125, 88)]),
        ] {
            let generator = BedrockGenerator::new(seed);
            let found: Vec<_> = (generator.strongholds.iter())
                .map(|at| (at.x, at.z))
                .collect();
            let missing = known.iter().filter(|at| !found.contains(at)).count();
            assert_eq!(missing, usize::from(seed == -7), "seed {seed}: {found:?}");
        }
    }

    /// `/locate stronghold`, with the ten questions BDS answers otherwise.
    #[test]
    fn strongholds_are_located_nearly_as_by_bds() {
        use crate::world::generator::Finder;
        let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/bds_1_26_51_overworld_structures.json"
        )))
        .unwrap();
        let (mut asked, mut right) = (0, 0);
        for seed in [12345, 987_654_321] {
            let generator = BedrockGenerator::new(seed);
            for row in fixture[seed.to_string()]["stronghold"].as_array().unwrap() {
                let at = |i: usize| row[i].as_i64().unwrap() as i32;
                let conditions = Conditions {
                    accept: &mut |_| true,
                    go_on: &|| true,
                };
                let found = generator.nearest_structure("stronghold", (at(0), at(1)), conditions);
                asked += 1;
                right += usize::from(found == Some((at(2), at(3))));
            }
        }
        assert_eq!(asked, 102);
        assert!(right >= 92, "{right} of {asked}");
    }
}
