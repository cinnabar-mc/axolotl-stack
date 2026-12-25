//! Survivability of placed blocks (`enforce_survivability_rules` /
//! `enforce_placement_rules`).
//!
//! BDS keeps these rules in each block's behaviour, not in pack data, so the
//! ground of a plant comes from the soils measured on BDS. The emitted code
//! tests the supporting block with a compiled `matches!`. A feature that
//! enforces the rules of a block we know no rule for fails the build.

use crate::blocks::{BlockPalette, IdSet, StateValue};
use crate::error::{Error, Result};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// What a placed block needs to stay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Survival {
    /// No support rule.
    Any,
    /// The block below must be in the set.
    Below(IdSet),
    /// The block above must be in the set.
    Above(IdSet),
}

/// The blocks each plant stays on, measured on BDS 1.26.51 (method in the
/// file; `crates/unastar-data/data/measured/README.md`).
const PLANT_SOILS: &str =
    include_str!("../../../unastar-data/data/measured/block_updates/plant_soils.json");

#[derive(serde::Deserialize)]
struct PlantSoils {
    plants: BTreeMap<String, Vec<String>>,
}

fn plant_soils() -> &'static BTreeMap<String, Vec<String>> {
    static SOILS: LazyLock<PlantSoils> =
        LazyLock::new(|| serde_json::from_str(PLANT_SOILS).expect("measured plant soils decode"));
    &SOILS.plants
}

/// The measured plant that stands in for one the sweep left out: its own
/// family, as the server's block updates pair them
/// (`crates/unastar/src/server/game/block_update/support.rs`).
fn measured_as(name: &str) -> &str {
    match name {
        "minecraft:fern" | "minecraft:tall_grass" | "minecraft:large_fern" => {
            "minecraft:short_grass"
        }
        "minecraft:sunflower" => "minecraft:dandelion",
        "minecraft:tall_dry_grass" => "minecraft:short_dry_grass",
        "minecraft:warped_fungus" => "minecraft:crimson_fungus",
        "minecraft:warped_roots" => "minecraft:crimson_roots",
        other => other,
    }
}

/// Blocks hanging from a solid ceiling.
const CEILING_PLANTS: &[&str] = &["minecraft:spore_blossom", "minecraft:hanging_roots"];

/// Blocks that stay without any neighbour (`block_updates/support.json`).
const FREE_STANDING: &[&str] = &["minecraft:bee_nest"];

/// Survival class of the block placed with runtime id `id`.
pub fn classify(palette: &BlockPalette, origin: &str, id: u32) -> Result<Survival> {
    let Some((name, first, state)) = palette.describe(id) else {
        return Ok(Survival::Any);
    };
    // The upper half of a double plant stands on its own lower half.
    if state.get("upper_block_bit") == Some(&StateValue::Int(1)) {
        let len = palette.states_of(name).map(Iterator::count).unwrap_or(0) as u32;
        return Ok(Survival::Below(IdSet::from_ids(first..first + len)));
    }
    if let Some(soils) = plant_soils().get(measured_as(name)) {
        let soils: Vec<&str> = soils.iter().map(String::as_str).collect();
        return Ok(Survival::Below(palette.all_states(origin, &soils)?));
    }
    if CEILING_PLANTS.contains(&name) {
        return Ok(Survival::Above(palette.ids_where(|f| f.solid)));
    }
    if FREE_STANDING.contains(&name) {
        return Ok(Survival::Any);
    }
    Err(Error::data(
        origin,
        format!("the support rule of {name} is not known, but the feature enforces it"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::BlockDescriptor;
    use std::path::Path;

    /// The ground a plant may be placed on, by block name, on the real palette.
    fn ground(plant: &str) -> Vec<String> {
        let native = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../valentine_gen/protocolgen/data/source/inputs/1.26.51/native");
        let palette = BlockPalette::load(&native).unwrap();
        let id = palette
            .resolve("test", &BlockDescriptor::named(plant))
            .unwrap();
        let Survival::Below(soils) = classify(&palette, "test", id).unwrap() else {
            panic!("{plant} needs ground");
        };
        let mut names: Vec<String> = soils
            .iter()
            .map(|id| palette.describe(id).unwrap().0.to_owned())
            .collect();
        names.dedup();
        names.sort();
        names
    }

    #[test]
    fn plants_stand_on_the_ground_bds_measured() {
        let shrub = ground("minecraft:red_shrub");
        assert!(shrub.contains(&"minecraft:podzol".to_owned()));
        for sand in ["minecraft:sand", "minecraft:hardened_clay"] {
            assert!(!shrub.contains(&sand.to_owned()), "a red shrub on {sand}");
        }
        for plant in ["minecraft:warped_roots", "minecraft:nether_sprouts"] {
            let ground = ground(plant);
            assert!(ground.contains(&"minecraft:soul_soil".to_owned()));
            assert!(ground.contains(&"minecraft:crimson_nylium".to_owned()));
            assert!(!ground.contains(&"minecraft:netherrack".to_owned()));
        }
        assert!(ground("minecraft:tall_dry_grass").contains(&"minecraft:sand".to_owned()));
    }

    #[test]
    fn an_enforced_block_without_a_known_rule_fails() {
        let palette = BlockPalette::from_parts(
            vec![("minecraft:chorus_flower".to_owned(), BTreeMap::new())],
            BTreeMap::new(),
        )
        .unwrap();
        let err = classify(&palette, "test", 0).unwrap_err().to_string();
        assert!(err.contains("minecraft:chorus_flower"), "{err}");
    }
}
