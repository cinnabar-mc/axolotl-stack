//! What the native tables of 1.26.70 no longer say: a block's material and an
//! item's use animation.
//!
//! The dump behind protocolgen's inputs has had neither since 1.26.60. A block or
//! item 1.26.51 had keeps the value measured there, and its row says so
//! (`material_source`, `use_animation_source`). A newer data-driven block names its
//! material in the behaviour pack; `solid` is the ordinal every solid pack block of
//! 1.26.51 has. The few newer blocks no pack describes are listed, with the reason,
//! in `data/overrides/block_materials.json`. A newer item has no animation unless
//! its registry components name one, which stops the generator: none does today.

use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// The last release whose native tables had both.
pub const LAST_MEASURED: &str = "1.26.51";
pub const MEASURED_SOURCE: &str = "protocolgen_native_1_26_51";
/// Below `data/overrides`.
pub const OVERRIDES_FILE: &str = "block_materials.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Overrides {
    #[allow(dead_code)]
    source: String,
    /// The older block whose material a newer one is given.
    like: BTreeMap<String, String>,
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> miette::Result<T> {
    let bytes = std::fs::read(path).map_err(|e| miette::miette!("{}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| miette::miette!("{}: {e}", path.display()))
}

/// The native table `name` of [`LAST_MEASURED`], beside `native_dir`.
fn measured(native_dir: &Path, name: &str) -> miette::Result<BTreeMap<String, Value>> {
    read_json(
        &native_dir
            .join("../..")
            .join(LAST_MEASURED)
            .join("native")
            .join(name),
    )
}

/// The materials of the pack's data-driven blocks by name.
fn pack_materials(pack_blocks: &Path) -> miette::Result<BTreeMap<String, String>> {
    let mut materials = BTreeMap::new();
    let entries = std::fs::read_dir(pack_blocks)
        .map_err(|e| miette::miette!("{}: {e}", pack_blocks.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| miette::miette!("{e}"))?.path();
        let document: Value = read_json(&path)?;
        let description = &document["minecraft:block"]["description"];
        let field = |value: &Value| value.as_str().map(str::to_owned);
        let (Some(name), Some(material)) = (
            field(&description["identifier"]),
            field(&description["internal_vanilla_data"]["material"]),
        ) else {
            return Err(miette::miette!("{}: no name or material", path.display()));
        };
        materials.insert(name, material);
    }
    Ok(materials)
}

/// The material of every one of `blocks`, and where it is from.
pub fn materials<'a>(
    native_dir: &Path,
    pack_blocks: &Path,
    overrides_dir: &Path,
    blocks: impl Iterator<Item = &'a String>,
) -> miette::Result<BTreeMap<String, (Value, &'static str)>> {
    let old: BTreeMap<String, Value> = measured(native_dir, "block_properties_table.json")?
        .into_iter()
        .map(|(name, mut block)| (name, block["material"].take()))
        .collect();
    let overrides: Overrides = read_json(&overrides_dir.join(OVERRIDES_FILE))?;
    resolve(&old, &pack_materials(pack_blocks)?, &overrides, blocks)
}

fn resolve<'a>(
    old: &BTreeMap<String, Value>,
    pack: &BTreeMap<String, String>,
    overrides: &Overrides,
    blocks: impl Iterator<Item = &'a String>,
) -> miette::Result<BTreeMap<String, (Value, &'static str)>> {
    // What a material name of the pack is in the measured table.
    let mut named: BTreeMap<&str, &Value> = BTreeMap::new();
    for (block, material) in pack {
        if let Some(measured) = old.get(block)
            && *named.entry(material).or_insert(measured) != measured
        {
            return Err(miette::miette!("pack material {material} is two materials"));
        }
    }
    let mut materials = BTreeMap::new();
    for name in blocks {
        let like = overrides.like.get(name);
        if like.is_some() && (old.contains_key(name) || pack.contains_key(name)) {
            return Err(miette::miette!("{OVERRIDES_FILE}: {name} is known"));
        }
        let material = if let Some(material) = old.get(name) {
            (material, MEASURED_SOURCE)
        } else if let Some(material) = pack.get(name).and_then(|name| named.get(name.as_str())) {
            (*material, "behavior_pack")
        } else if let Some(material) = like.and_then(|like| old.get(like)) {
            (material, "unmeasured_like_an_older_block")
        } else {
            return Err(miette::miette!("{name} has no known material"));
        };
        materials.insert(name.clone(), (material.0.clone(), material.1));
    }
    if let Some(unused) = overrides.like.keys().find(|n| !materials.contains_key(*n)) {
        return Err(miette::miette!("{OVERRIDES_FILE}: {unused} is no block"));
    }
    Ok(materials)
}

/// The use animation of every item [`LAST_MEASURED`] had.
pub fn use_animations(native_dir: &Path) -> miette::Result<BTreeMap<String, i64>> {
    measured(native_dir, "item_properties_table.json")?
        .into_iter()
        .map(|(name, item)| {
            let animation = item["useAnimation"]
                .as_i64()
                .ok_or_else(|| miette::miette!("{name} has no useAnimation"))?;
            Ok((name, animation))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn strings(rows: &[(&str, &str)]) -> BTreeMap<String, String> {
        rows.iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    #[test]
    fn a_material_is_measured_or_named_by_the_pack_or_listed() {
        let old = BTreeMap::from([
            ("slab".to_owned(), json!({"type": 23})),
            ("ice".to_owned(), json!({"type": 13})),
        ]);
        let pack = strings(&[("slab", "solid"), ("brick", "solid"), ("jelly", "goo")]);
        let overrides = |like| Overrides {
            source: String::new(),
            like: strings(like),
        };
        let blocks = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        let known = resolve(
            &old,
            &pack,
            &overrides(&[("thin_ice", "ice")]),
            blocks(&["slab", "brick", "thin_ice"]).iter(),
        )
        .unwrap();
        assert_eq!(known["slab"], (json!({"type": 23}), MEASURED_SOURCE));
        assert_eq!(known["brick"], (json!({"type": 23}), "behavior_pack"));
        assert_eq!(known["thin_ice"].0, json!({"type": 13}));
        // Nothing is made up for a block or a material nobody describes, and a
        // measured block is not overridden.
        for (like, names) in [
            (&[][..], &["thin_ice"][..]),
            (&[], &["jelly"]),
            (&[("slab", "ice")], &["slab"]),
            (&[("gone", "ice")], &["slab"]),
        ] {
            assert!(resolve(&old, &pack, &overrides(like), blocks(names).iter()).is_err());
        }
    }
}
