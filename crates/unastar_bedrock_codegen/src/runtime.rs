//! Worldgen data resolved at startup, without a protocolgen checkout or emitted Rust.

mod source;
#[cfg(test)]
mod tests;

use crate::blocks::BlockPalette;
pub use crate::emit::features::complex::structure_template::{
    TemplateFeature, from_pack as template_feature,
};
pub use crate::emit::rules::rule_hash;
use crate::ir::{Biome, Feature, FeatureRule, Schema};
use crate::model::Model;
use crate::structures::{StructureData, Templates};
use crate::{Error, Result};
use source::Inputs;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use unastar_packs::brarchive;
use unastar_packs::packs::{Document, Family, in_order, parse_document};
use unastar_packs::zip::checked_name;

const MAX_ENTRY: u64 = 8 << 20;

/// Limit loose files and nested gzip streams independently of archive metadata.
/// `expected` only makes room.
pub(crate) fn read_limited(origin: &str, reader: impl Read, expected: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(expected.min(MAX_ENTRY) as usize + 1);
    reader
        .take(MAX_ENTRY + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| Error::io(origin, e))?;
    if bytes.len() as u64 > MAX_ENTRY {
        return Err(Error::data(origin, "worldgen entry exceeds size limit"));
    }
    Ok(bytes)
}

/// Data version reported by a distribution name or the newest vanilla pack.
/// An extracted pack identifies its release but usually omits the build number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    pub release: [u32; 3],
    pub build: Option<u32>,
}

impl Version {
    /// Accept both the official ZIP name and a version-named install directory.
    fn parse(name: &str) -> Option<Self> {
        let name = name.strip_suffix(".zip").unwrap_or(name);
        let mut parts = name
            .strip_prefix("bedrock-server-")
            .unwrap_or(name)
            .split('.');
        let release = [
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        ];
        let build = match parts.next() {
            Some(n) => Some(n.parse().ok()?),
            None => None,
        };
        parts.next().is_none().then_some(Self { release, build })
    }

    /// Prefer explicit metadata over the install name. Pack versions omit hotfix builds.
    fn detect(path: &Path, inputs: &Inputs) -> Result<Option<Self>> {
        if let Some(bytes) = &inputs.metadata {
            let value = unastar_packs::json::parse("version.json", bytes)?;
            let name = value
                .get("version")
                .or_else(|| value.get("name"))
                .unwrap_or(&value);
            return name
                .as_str()
                .and_then(Self::parse)
                .map(Some)
                .ok_or_else(|| Error::data("version.json", "expected a numeric BDS version"));
        }
        let named = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(Self::parse);
        Ok(named.or_else(|| {
            let layer = inputs.layers.keys().next_back()?.as_ref()?;
            Some(Self {
                release: [
                    *layer.first()?,
                    *layer.get(1)?,
                    layer.get(2).copied().unwrap_or(0),
                ],
                build: layer.get(3).copied(),
            })
        }))
    }
}

/// The same IR as the build-time model. No archive, file or directory remains open.
pub struct Worldgen {
    pub version: Option<Version>,
    pub model: Model,
    /// Biomes newer than the server registry, kept out of numeric lookups.
    pub unbound_biomes: Vec<Biome>,
    /// SHA-256 of the names and contents of every file that was read.
    pub digest: [u8; 32],
}

type Documents = BTreeMap<Family, BTreeMap<String, Document>>;

/// Everything of an install but its biomes, which wait for the numbers of the server's registry.
pub struct Unbound {
    path: PathBuf,
    biomes: BTreeMap<String, Document>,
    worldgen: Worldgen,
}

/// Resolve the requested families against the server's block and biome registries.
pub fn load(path: &Path, palette: BlockPalette, ids: &BTreeMap<String, u16>) -> Result<Worldgen> {
    read(path, palette)?.bind(ids)
}

/// Resolve what needs only the block registry.
pub fn read(path: &Path, palette: BlockPalette) -> Result<Unbound> {
    let inputs = Inputs::open(path)?;
    let version = Version::detect(path, &inputs)?;
    let digest = inputs.digest();
    let mut docs = Documents::new();
    let (mut templates, mut template_bytes) = (BTreeMap::new(), BTreeMap::new());
    for (layer, entries) in inputs.layers {
        if let (Some(layer), Some(version)) = (&layer, version)
            && layer.as_slice() > version.release.as_slice()
        {
            continue;
        }
        let mut overrides = Documents::new();
        let mut sources = Vec::new();
        let mut paths = BTreeMap::new();
        for (name, bytes) in entries {
            let path = name.strip_prefix("behavior_packs/").unwrap_or(&name);
            let Some((layer, relative)) = path.split_once('/') else {
                continue;
            };
            if let Some(template) = relative.strip_prefix("structures/") {
                let key = template.rsplit_once('.').map_or(template, |(k, _)| k);
                if paths.insert(key.to_owned(), PathBuf::from(&name)).is_some() {
                    return Err(Error::data(name, "duplicate template in one layer"));
                }
                template_bytes.insert(PathBuf::from(name), bytes);
            } else if let Some((family, entry)) = source::family(relative) {
                let origin = format!("{layer}/{}", family.path());
                if relative.starts_with("__brarchive/") {
                    let prefix = entry
                        .strip_suffix(".brarchive")
                        .map_or(String::new(), |p| format!("{p}/"));
                    for member in archive_documents(&name, &bytes)? {
                        let key = checked_name(&member.name).map_err(|e| Error::data(&name, e))?;
                        if key.ends_with(".json") && !member.data.is_empty() {
                            sources.push((family, format!("{origin}:{prefix}{key}"), member.data));
                        }
                    }
                } else {
                    sources.push((family, format!("{origin}:{entry}"), bytes));
                }
            }
        }
        let parsed = in_order(&sources, |(family, origin, bytes)| {
            worldgen_document(*family, origin, bytes)
        })?;
        for ((family, origin, _), doc) in sources.iter().zip(parsed) {
            insert(overrides.entry(*family).or_default(), origin, doc)?;
        }
        for (family, layer) in overrides {
            docs.entry(family).or_default().extend(layer);
        }
        templates.extend(paths);
    }
    let mut files = Templates::new(templates, template_bytes);
    let mut take = |family| docs.remove(&family).unwrap_or_default();
    let biomes = take(Family::Biomes);
    let rules = take(Family::FeatureRules)
        .into_iter()
        .map(|(key, doc)| Ok((key, FeatureRule::parse_with(&doc, Schema::Runtime)?)))
        .collect::<Result<_>>()?;
    let features: BTreeMap<_, _> = take(Family::Features)
        .into_iter()
        .map(|(key, doc)| Ok((key, Feature::parse(&doc)?)))
        .collect::<Result<_>>()?;
    let mut depths = BTreeMap::new();
    for feature in features.values() {
        check_depth(feature, &features, &mut depths, 0)?;
    }
    let structures =
        StructureData::resolve(&palette, &features, &mut files, |family| Ok(take(family)))?;
    let model = Model {
        palette,
        biomes: Vec::new(),
        rules,
        features,
        structures,
        spawn_rules: BTreeMap::new(),
        inputs: Vec::new(),
    };
    Ok(Unbound {
        path: path.to_owned(),
        biomes,
        worldgen: Worldgen {
            version,
            model,
            unbound_biomes: Vec::new(),
            digest,
        },
    })
}

impl Unbound {
    /// Number the biomes. Those the registry does not have are kept apart.
    pub fn bind(self, ids: &BTreeMap<String, u16>) -> Result<Worldgen> {
        let mut worldgen = self.worldgen;
        let palette = &worldgen.model.palette;
        for doc in self.biomes.values() {
            if ids.contains_key(&doc.identifier) {
                let biome = Biome::parse_with(doc, palette, ids, Schema::Runtime)?;
                worldgen.model.biomes.push(biome);
            } else {
                let unbound = BTreeMap::from([(doc.identifier.clone(), u16::MAX)]);
                let biome = Biome::parse_with(doc, palette, &unbound, Schema::Runtime)?;
                worldgen.unbound_biomes.push(biome);
            }
        }
        if worldgen.model.biomes.is_empty() {
            return Err(Error::data(
                self.path.display().to_string(),
                "no BDS biomes match the server registry",
            ));
        }
        Ok(worldgen)
    }
}

/// Reject cycles and bound recursion before publishing the feature graph.
fn check_depth<'a>(
    feature: &'a Feature,
    features: &'a BTreeMap<String, Feature>,
    depths: &mut BTreeMap<&'a str, usize>,
    ancestors: usize,
) -> Result<usize> {
    const MAX_DEPTH: usize = 32;
    let name = feature.identifier.as_str();
    if ancestors >= MAX_DEPTH {
        return Err(Error::data(&feature.source, "feature chain is too deep"));
    }
    if let Some(&depth) = depths.get(name) {
        if depth == 0 {
            return Err(Error::data(&feature.source, "cyclic feature reference"));
        }
        return Ok(depth);
    }
    depths.insert(name, 0);
    let mut depth = 1;
    for child in feature.refs.iter().filter_map(|id| features.get(id)) {
        depth = depth.max(1 + check_depth(child, features, depths, ancestors + 1)?);
    }
    if depth > MAX_DEPTH {
        return Err(Error::data(&feature.source, "feature chain is too deep"));
    }
    depths.insert(name, depth);
    Ok(depth)
}

/// Parse one document and check that its family can use it.
fn worldgen_document(family: Family, origin: &str, bytes: &[u8]) -> Result<Document> {
    let doc = parse_document(origin, bytes)?;
    if doc.identifier.is_empty()
        || match family {
            Family::Biomes => doc.kind != "minecraft:biome",
            Family::Features => {
                !doc.kind.ends_with("_feature") && doc.kind != "minecraft:conditional_list"
            }
            _ => false,
        }
    {
        return Err(Error::data(origin, "invalid worldgen document"));
    }
    Ok(doc)
}

/// Reject repeated identifiers within one layer before applying pack overrides.
fn insert(docs: &mut BTreeMap<String, Document>, origin: &str, doc: Document) -> Result<()> {
    if let Some(previous) = docs.insert(doc.identifier.clone(), doc) {
        return Err(Error::data(
            origin,
            format!("duplicate identifier from {}", previous.source),
        ));
    }
    Ok(())
}

/// Bound repeated references to the same payload before the pack reader copies them.
fn archive_documents(origin: &str, bytes: &[u8]) -> Result<Vec<brarchive::Entry>> {
    if let Some(header) = bytes.get(8..12) {
        let count = u32::from_le_bytes(header.try_into().expect("four bytes"));
        let sizes = bytes[16.min(bytes.len())..]
            .chunks_exact(256)
            .take(count as usize)
            .map(|row| {
                u64::from(u32::from_le_bytes(
                    row[252..].try_into().expect("four bytes"),
                ))
            });
        if sizes.sum::<u64>() > bytes.len() as u64 {
            return Err(Error::data(origin, "oversized brarchive payloads"));
        }
    }
    brarchive::parse(bytes).map_err(|e| Error::data(origin, e))
}
