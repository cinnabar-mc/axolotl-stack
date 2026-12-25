//! `manifest.json`: which pack this is.
//!
//! Formats 1 and 2 write a version as three numbers, format 3 as text; the
//! wire has text. Members nobody here uses are let through, as packs carry
//! many (`metadata`, `settings`, `header.pack_scope`).

use serde::Deserialize;

use crate::error::{Error, Result};
use crate::json;

/// The most a manifest may be, in bytes.
pub const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
/// The longest name, version or subpack that is passed on, in bytes.
const MAX_TEXT_BYTES: usize = 256;

/// A version, as the wire writes it: `1.2.3`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "VersionJson")]
pub struct Version(String);

#[derive(Deserialize)]
#[serde(untagged)]
enum VersionJson {
    Numbers([u32; 3]),
    Text(String),
}

impl TryFrom<VersionJson> for Version {
    type Error = &'static str;

    fn try_from(json: VersionJson) -> Result<Self, &'static str> {
        let text = match json {
            VersionJson::Numbers([major, minor, patch]) => format!("{major}.{minor}.{patch}"),
            VersionJson::Text(text) => text,
        };
        // Three numbers, and perhaps `-beta` or `+build` after them.
        let numbers = text.split(['-', '+']).next().unwrap_or_default();
        let parts: Vec<&str> = numbers.split('.').collect();
        let is_number = |part: &&str| part.parse::<u32>().is_ok();
        if parts.len() != 3 || !parts.iter().all(is_number) || text.len() > MAX_TEXT_BYTES {
            return Err("a version is three numbers, as [1, 0, 0] or \"1.0.0\"");
        }
        let known = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+');
        if !text.chars().all(known) {
            return Err("a version has a character it may not have");
        }
        Ok(Self(text))
    }
}

impl Version {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Its three numbers.
    pub fn numbers(&self) -> [u32; 3] {
        let mut numbers = [0; 3];
        let text = self.0.split(['-', '+']).next().unwrap_or_default();
        for (number, part) in numbers.iter_mut().zip(text.split('.')) {
            *number = part.parse().unwrap_or(0);
        }
        numbers
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A pack's id: a UUID in lower case.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct PackId(String);

impl TryFrom<String> for PackId {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, &'static str> {
        let dash = |at| matches!(at, 8 | 13 | 18 | 23);
        let fits = |(at, byte): (usize, u8)| {
            if dash(at) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        };
        if text.len() != 36 || !text.bytes().enumerate().all(fits) {
            return Err("a pack's id is a UUID");
        }
        Ok(Self(text.to_ascii_lowercase()))
    }
}

impl PackId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for PackId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What the server needs of a manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub id: PackId,
    /// As written: often a translation key such as `pack.name`.
    pub name: String,
    pub version: Version,
    /// The oldest game it is for.
    pub min_engine_version: Option<Version>,
    /// The kinds of its modules (`resources`, `data`, `script`, ...).
    pub modules: Vec<String>,
    /// The folders of its subpacks.
    pub subpacks: Vec<String>,
    pub ray_traced: bool,
    /// Half of an add-on: `metadata.product_type` is `addon`.
    pub is_addon: bool,
}

#[derive(Deserialize)]
struct ManifestJson {
    header: HeaderJson,
    #[serde(default)]
    modules: Vec<ModuleJson>,
    #[serde(default)]
    subpacks: Vec<SubpackJson>,
    /// A list of names, or in old packs a table.
    #[serde(default)]
    capabilities: serde_json::Value,
    #[serde(default)]
    metadata: MetadataJson,
}

#[derive(Deserialize)]
struct HeaderJson {
    uuid: PackId,
    #[serde(default)]
    name: String,
    version: Version,
    #[serde(default)]
    min_engine_version: Option<Version>,
}

#[derive(Deserialize)]
struct ModuleJson {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct SubpackJson {
    folder_name: String,
}

#[derive(Deserialize, Default)]
struct MetadataJson {
    #[serde(default)]
    product_type: String,
}

impl Manifest {
    /// Reads a manifest; `origin` names it in errors.
    pub fn parse(origin: &str, bytes: &[u8]) -> Result<Self> {
        let json: ManifestJson = serde_json::from_value(json::parse(origin, bytes)?)
            .map_err(|error| Error::data(origin, error.to_string()))?;
        let texts = json.subpacks.iter().map(|subpack| &subpack.folder_name);
        if texts
            .chain([&json.header.name])
            .any(|text| text.len() > MAX_TEXT_BYTES)
        {
            return Err(Error::data(origin, "a name is too long"));
        }
        let ray_traced = json
            .capabilities
            .as_array()
            .is_some_and(|names| names.iter().any(|name| name == "raytraced"));
        Ok(Self {
            id: json.header.uuid,
            name: json.header.name,
            version: json.header.version,
            min_engine_version: json.header.min_engine_version,
            modules: json.modules.into_iter().map(|module| module.kind).collect(),
            subpacks: json
                .subpacks
                .into_iter()
                .map(|subpack| subpack.folder_name)
                .collect(),
            ray_traced,
            is_addon: json.metadata.product_type == "addon",
        })
    }

    pub fn has_module(&self, kind: &str) -> bool {
        self.modules.iter().any(|module| module == kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0FBA4063-dba1-4281-9b89-ff9390653530";

    fn manifest(version: &str) -> Result<Manifest> {
        let json = format!(
            r#"{{
                // Packs have comments.
                "format_version": 2,
                "header": {{ "uuid": "{ID}", "name": "pack.name", "version": {version},
                             "min_engine_version": [1, 21, 0], "pack_scope": "world" }},
                "modules": [{{ "type": "resources", "uuid": "x", "version": [1, 0, 0] }}],
                "capabilities": ["chemistry", "raytraced"],
                "subpacks": [{{ "folder_name": "low", "name": "Low", "memory_tier": 0 }}],
                "metadata": {{ "product_type": "addon" }}
            }}"#
        );
        Manifest::parse("p/manifest.json", json.as_bytes())
    }

    #[test]
    fn versions_are_numbers_or_text() {
        for version in ["[1, 20, 3]", "\"1.20.3\""] {
            let manifest = manifest(version).unwrap();
            assert_eq!(manifest.version.as_str(), "1.20.3");
            assert_eq!(manifest.version.numbers(), [1, 20, 3]);
            let engine = manifest.min_engine_version.as_ref().unwrap();
            assert_eq!(engine.numbers(), [1, 21, 0]);
            assert_eq!(manifest.id.as_str(), ID.to_lowercase());
            assert!(manifest.has_module("resources") && !manifest.has_module("data"));
            assert!(manifest.ray_traced && manifest.is_addon);
            assert_eq!(manifest.subpacks, ["low"]);
        }
        assert_eq!(
            manifest("\"1.0.0-beta\"").unwrap().version.as_str(),
            "1.0.0-beta"
        );
    }

    #[test]
    fn a_manifest_that_names_no_pack_is_refused_with_its_path() {
        for version in [
            "[1, 0]",
            "[1, 0, -1]",
            "[1, 0, 4294967296]",
            "\"1.0\"",
            "\"\"",
            "\"1.0.0 x\"",
            "null",
        ] {
            let error = manifest(version).unwrap_err().to_string();
            assert!(error.starts_with("p/manifest.json"), "{error}");
        }
        for json in [
            "",
            "[]",
            "{}",
            r#"{"header": {"uuid": "x", "version": [1, 0, 0]}}"#,
        ] {
            assert!(Manifest::parse("p", json.as_bytes()).is_err(), "{json}");
        }
    }
}
