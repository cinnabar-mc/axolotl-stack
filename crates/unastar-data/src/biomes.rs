//! Native biome identities/measurements with behaviour-pack enrichment.

use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use unastar_packs::packs::{Family, PackStack};

/// Native biome definition enriched with the complete pack components.
#[derive(Debug, Clone, PartialEq)]
pub struct BiomeData {
    pub id: u32,
    pub identifier: String,
    pub native_definition_json: String,
    pub format_version: String,
    pub source_file: String,
    pub climate: Option<BiomeClimate>,
    pub tags: Vec<String>,
    pub component_names: Vec<String>,
    pub components: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiomeClimate {
    pub temperature: f32,
    pub downfall: f32,
    /// Native `rain`: rain or snow falls here at all.
    pub rain: bool,
    pub snow_accumulation: Option<(f32, f32)>,
}

#[derive(Deserialize)]
struct Row {
    id: u32,
    identifier: String,
    native_definition: Value,
}

pub(crate) fn load(stack: &PackStack) -> Result<Vec<BiomeData>, String> {
    let rows: Vec<Row> =
        serde_json::from_slice(include_bytes!(concat!(env!("OUT_DIR"), "/biomes.json")))
            .map_err(|e| e.to_string())?;
    let mut docs = stack.resolve(Family::Biomes).map_err(|e| e.to_string())?;
    let mut biomes = Vec::with_capacity(rows.len());
    for row in rows {
        let doc = docs.remove(&row.identifier);
        let source_file = doc
            .as_ref()
            .and_then(|doc| doc.source.split_once(':'))
            .map(|(_, file)| file.to_owned())
            .unwrap_or_default();
        let components: BTreeMap<String, Value> = doc
            .as_ref()
            .and_then(|doc| doc.body.get("components"))
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|e| format!("{source_file}: {e}"))?
            .unwrap_or_default();
        let format_version = doc.map(|d| d.format_version).unwrap_or_default();
        let n = &row.native_definition;
        let number = |field: &str| {
            n[field]
                .as_f64()
                .unwrap_or_else(|| panic!("{}: missing native {field}", row.identifier))
                as f32
        };
        let snow_accumulation = match (n["minSnowLevel"].as_f64(), n["maxSnowLevel"].as_f64()) {
            (Some(min), Some(max)) => Some((min as f32, max as f32)),
            _ => components
                .get("minecraft:climate")
                .and_then(|c| c["snow_accumulation"].as_array())
                .filter(|a| a.len() == 2)
                .and_then(|a| Some((a[0].as_f64()? as f32, a[1].as_f64()? as f32))),
        };
        let climate = Some(BiomeClimate {
            temperature: number("temperature"),
            downfall: number("downfall"),
            rain: n["rain"]
                .as_bool()
                .unwrap_or_else(|| panic!("{}: missing native rain", row.identifier)),
            snow_accumulation,
        });
        let mut tags: Vec<String> = components
            .get("minecraft:tags")
            .and_then(|c| c["tags"].as_array())
            .map(|a| {
                a.iter()
                    .map(|v| {
                        v.as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| format!("{source_file}: expected biome tag string"))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .unwrap_or_default();
        tags.sort();
        tags.dedup();
        biomes.push(BiomeData {
            id: row.id,
            identifier: row.identifier,
            native_definition_json: row.native_definition.to_string(),
            format_version,
            source_file,
            climate,
            tags,
            component_names: components.keys().cloned().collect(),
            components,
        });
    }
    for (name, doc) in docs {
        if crate::item_components::FormatVersion::parse(&doc.format_version)
            .is_none_or(|v| v.0 <= unastar_packs::packs::BASE_GAME_VERSION)
        {
            return Err(format!("{}: unknown native biome {name}", doc.source));
        }
        eprintln!(
            "{}: skipping newer biome {name} without a native ID",
            doc.source
        );
    }
    Ok(biomes)
}

pub fn vanilla() -> &'static [BiomeData] {
    &crate::runtime::data().biomes
}

pub fn get(identifier: &str) -> Option<&'static BiomeData> {
    let rows = vanilla();
    rows.binary_search_by(|row| row.identifier.as_str().cmp(identifier))
        .ok()
        .map(|i| &rows[i])
}

pub fn iter() -> impl Iterator<Item = &'static BiomeData> {
    vanilla().iter()
}
