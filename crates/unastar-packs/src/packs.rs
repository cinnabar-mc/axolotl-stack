//! Version-stack resolution of Bedrock behaviour packs.
//!
//! BDS loads data for a world from a stack of layers, later layers overriding
//! earlier ones by identifier:
//!
//! 1. `definitions/<family>/*.json` (only `features` and `feature_rules` exist
//!    there; they are the oldest copies, every overlap is overridden by a pack),
//! 2. `behavior_packs/vanilla`, then every `behavior_packs/vanilla_<version>`
//!    in ascending version order up to the world's base game version.
//!
//! Experimental, chemistry, editor and library packs are not part of a default
//! world and are ignored. Inside one layer a family is read from
//! `__brarchive/<family>.brarchive`, nested `__brarchive/<family>/**.brarchive`
//! archives, and loose `<family>/**.json` files, in that order. The same
//! identifier twice in one layer is an error.
//!
//! The base game version is fixed to the BDS release unastar targets; the
//! source layer of every resolved document is kept so emitted code and reports
//! can cite it.
//!
//! A plain behaviour pack (for example bedrock-samples' `behavior_pack`, which
//! keeps every family as loose JSON) is a one-layer stack, see
//! [`PackStack::single_pack`]. Families whose documents are not keyed by
//! `description.identifier` (or whose loaders apply their own parsing rules,
//! such as actor definitions) read raw entries with [`PackStack::files`].

use crate::brarchive;
use crate::error::{Error, Result};
use crate::json;
use rayon::prelude::*;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, FileType};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// Base game version unastar's Bedrock-style generator reproduces.
pub const BASE_GAME_VERSION: [u32; 3] = [1, 26, 70];

/// A pack data family, named by its path below the pack root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Family {
    Biomes,
    FeatureRules,
    Features,
    SpawnRules,
    /// `worldgen/structures`: jigsaw structure definitions.
    JigsawStructures,
    /// `worldgen/structure_sets`: placement of jigsaw structures.
    StructureSets,
    /// `worldgen/template_pools`: jigsaw template pools.
    TemplatePools,
    /// `worldgen/processors`: structure processor lists.
    Processors,
    /// `entities`: actor definitions (`minecraft:entity`).
    Entities,
    /// `loot_tables`: loot tables, keyed by path rather than identifier.
    LootTables,
    /// `trading`: trade tables, keyed by path.
    Trading,
    /// Native and addon item documents (`minecraft:item`).
    Items,
    /// Pack recipe documents (`minecraft:recipe_*`).
    Recipes,
}

impl Family {
    /// Path of the family below a pack root (and below `__brarchive`).
    pub fn path(self) -> &'static str {
        match self {
            Self::Biomes => "biomes",
            Self::FeatureRules => "feature_rules",
            Self::Features => "features",
            Self::SpawnRules => "spawn_rules",
            Self::JigsawStructures => "worldgen/structures",
            Self::StructureSets => "worldgen/structure_sets",
            Self::TemplatePools => "worldgen/template_pools",
            Self::Processors => "worldgen/processors",
            Self::Entities => "entities",
            Self::LootTables => "loot_tables",
            Self::Trading => "trading",
            Self::Items => "items",
            Self::Recipes => "recipes",
        }
    }

    /// Every family the worldgen generator ingests.
    pub const WORLDGEN: [Family; 8] = [
        Self::Biomes,
        Self::FeatureRules,
        Self::Features,
        Self::SpawnRules,
        Self::JigsawStructures,
        Self::StructureSets,
        Self::TemplatePools,
        Self::Processors,
    ];
}

/// One resolved document.
#[derive(Debug, Clone)]
pub struct Document {
    /// `description.identifier` of the document, e.g. `minecraft:coal_ore_feature`.
    pub identifier: String,
    /// Top-level schema key, e.g. `minecraft:ore_feature` or `minecraft:biome`.
    pub kind: String,
    /// `format_version` as written (empty when absent).
    pub format_version: String,
    /// Layer and entry the winning copy came from, e.g. `vanilla_1.18.0/features.brarchive:coal_ore_feature.json`.
    pub source: String,
    /// The schema object (`document[kind]`).
    pub body: Value,
}

/// A layer of the stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    /// `definitions` or the pack directory name.
    pub name: String,
    /// Directory the family paths are resolved against.
    pub root: PathBuf,
    /// `true` for the `definitions` layer, whose families live directly below `root`.
    pub is_definitions: bool,
}

/// The ordered layer stack of a BDS install.
#[derive(Debug, Clone, Default)]
pub struct PackStack {
    pub layers: Vec<Layer>,
    /// The families [`Self::read`] holds.
    held: BTreeMap<Family, Vec<PackFile>>,
}

/// The most that [`PackStack::read`] takes in.
#[derive(Debug, Clone, Copy)]
pub struct ReadLimits {
    /// Bytes of one file.
    pub file: u64,
    /// Bytes of all files and of what their archives list.
    pub total: u64,
    /// Files and archive entries.
    pub entries: usize,
}

/// Parse `vanilla` / `vanilla_<a.b.c>` pack names into a sortable version.
/// `vanilla` itself is the base layer (version `[]`).
pub fn vanilla_pack_version(name: &str) -> Option<Vec<u32>> {
    if name == "vanilla" {
        return Some(Vec::new());
    }
    let version = name.strip_prefix("vanilla_")?;
    version.split('.').map(|part| part.parse().ok()).collect()
}

impl PackStack {
    /// A stack of `layers`, the oldest first.
    pub fn new(layers: Vec<Layer>) -> Self {
        Self {
            layers,
            held: BTreeMap::new(),
        }
    }

    /// Build the stack for a BDS server directory (the one holding
    /// `bedrock_server(.exe)`, `definitions/` and `behavior_packs/`).
    pub fn open(server_dir: &Path) -> Result<Self> {
        let definitions = server_dir.join("definitions");
        let packs_dir = server_dir.join("behavior_packs");
        for dir in [&definitions, &packs_dir] {
            if !dir.is_dir() {
                return Err(Error::data(
                    server_dir.display().to_string(),
                    format!("not a BDS server directory: {} is missing", dir.display()),
                ));
            }
        }
        let mut packs = Vec::new();
        for entry in std::fs::read_dir(&packs_dir).map_err(|e| Error::io(&packs_dir, e))? {
            let entry = entry.map_err(|e| Error::io(&packs_dir, e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(version) = vanilla_pack_version(&name)
                && version.as_slice() <= BASE_GAME_VERSION.as_slice()
                && entry.path().is_dir()
            {
                packs.push((version, name, entry.path()));
            }
        }
        if !packs.iter().any(|(_, name, _)| name == "vanilla") {
            return Err(Error::data(
                packs_dir.display().to_string(),
                "no `vanilla` behaviour pack",
            ));
        }
        packs.sort();
        let mut layers = vec![Layer {
            name: "definitions".to_owned(),
            root: definitions,
            is_definitions: true,
        }];
        layers.extend(packs.into_iter().map(|(_, name, root)| Layer {
            name,
            root,
            is_definitions: false,
        }));
        Ok(Self::new(layers))
    }

    /// A one-layer stack for a single behaviour pack directory (families live
    /// below `root`, loose or in `__brarchive`).
    pub fn single_pack(name: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        Self::new(vec![Layer {
            name: name.into(),
            root: root.into(),
            is_definitions: false,
        }])
    }

    /// Read `families` once within `limits`; [`Self::files`] and [`Self::resolve`] then answer
    /// from memory. Nothing an archive lists is copied before all of it was charged.
    pub fn read(&mut self, families: &[Family], limits: ReadLimits) -> Result<()> {
        let refuse = |path: &Path| {
            Error::data(
                path.display().to_string(),
                "exceeds the pack size or file count limit",
            )
        };
        let (mut bytes, mut entries) = (limits.total, limits.entries);
        let mut paths = Paths::default();
        let mut found = Vec::new();
        for &family in families {
            let mut remaining = ENTRY_LIMIT;
            for layer in &self.layers {
                for (path, source) in layer_sources(layer, family, &mut remaining, &mut paths)? {
                    let size = fs::metadata(&path).map_err(|e| Error::io(&path, e))?.len();
                    let left = bytes.checked_sub(size).filter(|_| size <= limits.file);
                    bytes = left.ok_or_else(|| refuse(&path))?;
                    entries = entries.checked_sub(1).ok_or_else(|| refuse(&path))?;
                    if size == 0 && matches!(source, SourceKind::LooseJson) {
                        return Err(Error::data(
                            path.display().to_string(),
                            "empty JSON document",
                        ));
                    }
                    found.push((family, layer, path, source, size));
                }
            }
        }
        let contents = in_order(&found, |(_, _, path, _, size)| {
            let io = |e| Error::io(path, e);
            let mut contents = Vec::with_capacity(*size as usize + 1);
            File::open(path)
                .map_err(io)?
                .take(limits.file.saturating_add(1))
                .read_to_end(&mut contents)
                .map_err(io)?;
            if contents.len() as u64 > limits.file {
                return Err(refuse(path));
            }
            Ok(contents)
        })?;
        for ((_, _, path, source, _), contents) in found.iter().zip(&contents) {
            if matches!(source, SourceKind::Archive) {
                for size in brarchive::listed_sizes(contents) {
                    entries = entries.checked_sub(1).ok_or_else(|| refuse(path))?;
                    bytes = bytes.checked_sub(size.into()).ok_or_else(|| refuse(path))?;
                }
            }
        }
        let read = found.iter().zip(contents).collect::<Vec<_>>();
        let files = in_order(&read, |((family, layer, path, source, _), contents)| {
            let entries = source.entries(path, contents, layer, *family)?;
            Ok(pack_files(entries, layer, *family).collect::<Vec<_>>())
        })?;
        let mut held: BTreeMap<_, Vec<_>> = families.iter().map(|&f| (f, Vec::new())).collect();
        for ((family, ..), files) in found.iter().zip(files) {
            held.entry(*family).or_default().extend(files);
        }
        self.held.extend(held);
        Ok(())
    }

    /// Every non-empty `.json` entry of `family`, layer by layer in stack order.
    /// Archives and loose paths are sorted; entries within an archive retain
    /// their stored order. Nested archive names prefix their entries.
    /// The origin names layer, family and entry, e.g. `vanilla_1.26.50/entities:cow.json`.
    pub fn files(&self, family: Family) -> Result<Vec<PackFile>> {
        if let Some(held) = self.held.get(&family) {
            return Ok(held.clone());
        }
        let mut out = Vec::new();
        let mut remaining = ENTRY_LIMIT;
        let mut paths = Paths::default();
        for layer in &self.layers {
            for (path, source) in layer_sources(layer, family, &mut remaining, &mut paths)? {
                let contents = fs::read(&path).map_err(|e| Error::io(&path, e))?;
                let entries = source.entries(&path, &contents, layer, family)?;
                out.extend(pack_files(entries, layer, family));
            }
        }
        Ok(out)
    }

    /// Every file this stack reads for `family`, for `rerun-if-changed`.
    pub fn inputs(&self, family: Family) -> Vec<PathBuf> {
        let mut remaining = ENTRY_LIMIT;
        let mut paths = Paths::default();
        let sources = |layer| {
            layer_sources(layer, family, &mut remaining, &mut paths).expect("valid build inputs")
        };
        let sources = self.layers.iter().flat_map(sources);
        sources.map(|(path, _)| path).collect()
    }

    /// Resolve `family` over the stack: the last layer defining an identifier wins.
    pub fn resolve(&self, family: Family) -> Result<BTreeMap<String, Document>> {
        let files = self.files(family)?;
        let documents = in_order(&files, |file| parse_document(&file.origin, &file.bytes))?;
        let mut resolved = BTreeMap::new();
        let mut in_layer: HashMap<(String, String), String> = HashMap::new();
        for (file, doc) in files.into_iter().zip(documents) {
            let key = (file.layer, doc.identifier.clone());
            if let Some(previous) = in_layer.insert(key, file.origin.clone()) {
                return Err(Error::data(
                    file.origin,
                    format!(
                        "{} already defined in the same layer by {previous}",
                        doc.identifier
                    ),
                ));
            }
            resolved.insert(doc.identifier.clone(), doc);
        }
        Ok(resolved)
    }
}

/// One raw entry of a pack family, see [`PackStack::files`].
#[derive(Debug, Clone)]
pub struct PackFile {
    /// `<layer>/<family>:<entry>`.
    pub origin: String,
    /// Layer (pack directory) name.
    pub layer: String,
    /// Entry name: archive entry or path below the family directory.
    pub entry: String,
    /// Raw bytes (JSON with comments).
    pub bytes: Arc<Vec<u8>>,
}

/// The JSON documents among `entries`, as [`PackStack::files`] gives them.
fn pack_files(
    entries: Vec<(String, Vec<u8>)>,
    layer: &Layer,
    family: Family,
) -> impl Iterator<Item = PackFile> {
    entries
        .into_iter()
        .filter(|(entry, bytes)| entry.ends_with(".json") && !bytes.is_empty())
        .map(move |(entry, bytes)| PackFile {
            origin: format!("{}/{}:{entry}", layer.name, family.path()),
            layer: layer.name.clone(),
            entry,
            bytes: bytes.into(),
        })
}

/// `work` on every item at once. Of several errors the first item's is returned.
pub fn in_order<T: Sync, U: Send, E: Send>(
    items: &[T],
    work: impl Fn(&T) -> Result<U, E> + Sync + Send,
) -> Result<Vec<U>, E> {
    let done: Vec<Result<U, E>> = items.par_iter().map(work).collect();
    done.into_iter().collect()
}

/// Where a layer stores a family.
enum SourceKind {
    Archive,
    LooseJson,
}

impl SourceKind {
    /// The named payloads in the `contents` of the file at `path`.
    fn entries(
        &self,
        path: &Path,
        contents: &[u8],
        layer: &Layer,
        family: Family,
    ) -> Result<Vec<(String, Vec<u8>)>> {
        match self {
            Self::Archive => {
                let nested_root = layer.root.join("__brarchive").join(family.path());
                let prefix = path
                    .strip_prefix(&nested_root)
                    .ok()
                    .map(|relative| {
                        let relative = relative.with_extension("");
                        format!("{}/", relative.to_string_lossy().replace('\\', "/"))
                    })
                    .unwrap_or_default();
                Ok(brarchive::parse(contents)
                    .map_err(|reason| Error::Brarchive {
                        path: path.to_path_buf(),
                        reason,
                    })?
                    .into_iter()
                    .map(|entry| {
                        (
                            format!("{prefix}{}", entry.name.replace('\\', "/")),
                            entry.data,
                        )
                    })
                    .collect())
            }
            Self::LooseJson => {
                let name = path
                    .strip_prefix(layer.root.join(family.path()))
                    .expect("loose family input is below the family directory")
                    .to_string_lossy()
                    .replace('\\', "/");
                Ok(vec![(name, contents.to_vec())])
            }
        }
    }
}

pub const ENTRY_LIMIT: usize = 32_768;
const DEPTH_LIMIT: usize = 32;

/// What lies at the paths of one scan. Families share most of their folders, so each path is
/// looked up once.
#[derive(Default)]
struct Paths(HashMap<PathBuf, Option<FileType>>);

impl Paths {
    /// [`checked_type`] from memory. A path is inside `root` when it is made of plain names and
    /// nothing on the way below `root` is a link.
    fn kind(&mut self, root: &Path, path: &Path) -> Result<Option<FileType>> {
        let outside = || Error::data(path.display().to_string(), "outside pack root");
        let mut current = root.to_owned();
        let mut kind = None;
        for part in path.strip_prefix(root).map_err(|_| outside())?.components() {
            let Component::Normal(name) = part else {
                return Err(outside());
            };
            current.push(name);
            kind = match self.0.get(&current) {
                Some(known) => *known,
                None => {
                    let found = match fs::symlink_metadata(&current) {
                        Ok(meta) => Some(meta.file_type()),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                        Err(e) => return Err(Error::io(&current, e)),
                    };
                    if let Some(found) = found {
                        check_kind(&current, found)?;
                    }
                    self.0.insert(current.clone(), found);
                    found
                }
            };
            if kind.is_none() {
                return Ok(None);
            }
        }
        Ok(kind)
    }
}

/// Resolve optional pack inputs without following links below the selected root.
pub fn checked_type(root: &Path, path: &Path) -> Result<Option<FileType>> {
    let outside = || Error::data(path.display().to_string(), "outside pack root");
    let mut current = root.to_owned();
    let mut kind = None;
    for part in path.strip_prefix(root).map_err(|_| outside())?.components() {
        let Component::Normal(name) = part else {
            return Err(outside());
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                check_kind(&current, meta.file_type())?;
                kind = Some(meta.file_type());
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(Error::io(&current, e)),
        }
    }
    let base = root.canonicalize().map_err(|e| Error::io(root, e))?;
    if !path
        .canonicalize()
        .map_err(|e| Error::io(path, e))?
        .starts_with(base)
    {
        return Err(outside());
    }
    Ok(kind)
}

/// On Windows a junction is a symlink here too. Other reparse points, such as files a sync client
/// fetches when they are read, lead nowhere else and are allowed.
fn check_kind(path: &Path, kind: FileType) -> Result<()> {
    if kind.is_symlink() {
        return Err(Error::data(path.display().to_string(), "symlink in pack"));
    }
    if !kind.is_file() && !kind.is_dir() {
        return Err(Error::data(
            path.display().to_string(),
            "expected regular file or directory",
        ));
    }
    Ok(())
}

/// Charge every entry, including directories and files with unrelated extensions.
pub fn entries(root: &Path, dir: &Path, remaining: &mut usize) -> Result<Vec<(PathBuf, FileType)>> {
    if checked_type(root, dir)?.is_none() {
        return Ok(Vec::new());
    }
    list(dir, remaining)
}

/// The entries of a folder that was checked, by name.
fn list(dir: &Path, remaining: &mut usize) -> Result<Vec<(PathBuf, FileType)>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| Error::io(dir, e))? {
        let entry = entry.map_err(|e| Error::io(dir, e))?;
        *remaining = remaining
            .checked_sub(1)
            .ok_or_else(|| Error::data(dir.display().to_string(), "pack entry limit exceeded"))?;
        let kind = entry.file_type().map_err(|e| Error::io(entry.path(), e))?;
        check_kind(&entry.path(), kind)?;
        entries.push((entry.path(), kind));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(entries)
}

fn layer_sources(
    layer: &Layer,
    family: Family,
    remaining: &mut usize,
    paths: &mut Paths,
) -> Result<Vec<(PathBuf, SourceKind)>> {
    let mut out = Vec::new();
    if !layer.is_definitions {
        let archive_root = layer.root.join("__brarchive");
        let archive = archive_root.join(format!("{}.brarchive", family.path()));
        let kind = paths.kind(&layer.root, &archive)?;
        if kind.is_some_and(|kind| kind.is_file()) {
            *remaining = remaining.checked_sub(1).ok_or_else(|| {
                Error::data(archive.display().to_string(), "pack entry limit exceeded")
            })?;
            out.push((archive, SourceKind::Archive));
        }
        let mut nested = Vec::new();
        collect_files(
            &layer.root,
            &archive_root.join(family.path()),
            "brarchive",
            &mut nested,
            0,
            remaining,
            paths,
        )?;
        out.extend(nested.into_iter().map(|p| (p, SourceKind::Archive)));
    }
    let mut loose = Vec::new();
    collect_files(
        &layer.root,
        &layer.root.join(family.path()),
        "json",
        &mut loose,
        0,
        remaining,
        paths,
    )?;
    out.extend(loose.into_iter().map(|p| (p, SourceKind::LooseJson)));
    Ok(out)
}

fn collect_files(
    root: &Path,
    dir: &Path,
    extension: &str,
    out: &mut Vec<PathBuf>,
    depth: usize,
    remaining: &mut usize,
    paths: &mut Paths,
) -> Result<()> {
    if depth > DEPTH_LIMIT {
        return Err(Error::data(
            dir.display().to_string(),
            "pack depth limit exceeded",
        ));
    }
    if paths.kind(root, dir)?.is_none() {
        return Ok(());
    }
    for (path, kind) in list(dir, remaining)? {
        if kind.is_dir() {
            collect_files(root, &path, extension, out, depth + 1, remaining, paths)?;
        } else if path.extension().is_some_and(|ext| ext == extension) {
            out.push(path);
        }
    }
    Ok(())
}

/// The identifier of a parsed pack document, refused as [`parse_document`] would.
pub fn document_identifier<'a>(origin: &str, value: &'a Value) -> Result<&'a str> {
    let Value::Object(map) = value else {
        return Err(Error::data(origin, "document is not an object"));
    };
    let mut schema = map.iter().filter(|(k, _)| *k != "format_version");
    let (Some((kind, body)), None) = (schema.next(), schema.next()) else {
        return Err(Error::data(
            origin,
            "expected exactly one schema key besides format_version",
        ));
    };
    body.pointer("/description/identifier")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::data(origin, format!("{kind} has no description.identifier")))
}

/// Split a pack document into identifier, schema key and body.
pub fn parse_document(origin: &str, bytes: &[u8]) -> Result<Document> {
    let value = json::parse(origin, bytes)?;
    let identifier = document_identifier(origin, &value)?.to_owned();
    let Value::Object(map) = value else {
        unreachable!("it has an identifier");
    };
    let format_version = match map.get("format_version") {
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    };
    let (kind, body) = map
        .into_iter()
        .find(|(k, _)| k != "format_version")
        .expect("it has an identifier");
    Ok(Document {
        identifier,
        kind,
        format_version,
        source: origin.to_owned(),
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brarchive::{Entry, encode};

    fn feature(id: &str, count: u32) -> Vec<u8> {
        format!(
            "// header comment\n{{\"format_version\":\"1.13.0\",\"minecraft:ore_feature\":{{\"description\":{{\"identifier\":\"{id}\"}},\"count\":{count}}}}}"
        )
        .into_bytes()
    }

    fn write_archive(dir: &Path, family: &str, entries: &[(&str, Vec<u8>)]) {
        let path = dir.join("__brarchive").join(format!("{family}.brarchive"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let entries: Vec<Entry> = entries
            .iter()
            .map(|(n, d)| Entry {
                name: n.to_string(),
                data: d.clone(),
            })
            .collect();
        std::fs::write(path, encode(&entries)).unwrap();
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "unastar_bedrock_codegen_{name}_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("definitions/features")).unwrap();
        std::fs::create_dir_all(dir.join("behavior_packs/vanilla")).unwrap();
        dir
    }

    #[test]
    fn collection_budget_counts_subdirectories_and_non_json_files() {
        let root = scratch("budget");
        let family = root.join("definitions/features");
        std::fs::create_dir(family.join("a")).unwrap();
        std::fs::write(family.join("a/file.txt"), "").unwrap();
        let mut remaining = 1;
        let error = collect_files(
            &root,
            &family,
            "json",
            &mut Vec::new(),
            0,
            &mut remaining,
            &mut Paths::default(),
        )
        .unwrap_err();
        std::fs::remove_dir_all(root).unwrap();
        assert!(error.to_string().contains("entry limit"));
    }

    #[test]
    fn pack_versions_sort_numerically_and_vanilla_is_base() {
        let mut names = [
            "vanilla_1.21.100",
            "vanilla_1.21.20",
            "vanilla",
            "vanilla_1.9",
        ];
        names.sort_by_key(|n| vanilla_pack_version(n).unwrap());
        assert_eq!(
            names,
            [
                "vanilla",
                "vanilla_1.9",
                "vanilla_1.21.20",
                "vanilla_1.21.100"
            ]
        );
        assert_eq!(vanilla_pack_version("experimental_vanilla_shapes"), None);
        assert_eq!(vanilla_pack_version("vanilla_beta"), None);
    }

    #[test]
    fn later_layers_override_and_newer_than_base_version_is_ignored() {
        let dir = scratch("override");
        std::fs::write(
            dir.join("definitions/features/coal.json"),
            feature("minecraft:coal", 1),
        )
        .unwrap();
        std::fs::write(
            dir.join("definitions/features/iron.json"),
            feature("minecraft:iron", 2),
        )
        .unwrap();
        for (pack, count) in [
            ("vanilla_1.18.0", 10),
            ("vanilla_1.17.0", 5),
            ("vanilla_9.0.0", 99),
        ] {
            let pack = dir.join("behavior_packs").join(pack);
            write_archive(
                &pack,
                "features",
                &[("coal.json", feature("minecraft:coal", count))],
            );
        }
        let stack = PackStack::open(&dir).unwrap();
        let names: Vec<_> = stack.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(
            names,
            ["definitions", "vanilla", "vanilla_1.17.0", "vanilla_1.18.0"]
        );
        let docs = stack.resolve(Family::Features).unwrap();
        assert_eq!(docs["minecraft:coal"].body["count"], 10);
        assert_eq!(docs["minecraft:coal"].kind, "minecraft:ore_feature");
        assert!(docs["minecraft:coal"].source.starts_with("vanilla_1.18.0/"));
        assert_eq!(docs["minecraft:iron"].body["count"], 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn duplicate_identifier_in_one_layer_is_an_error() {
        let dir = scratch("dup");
        write_archive(
            &dir.join("behavior_packs/vanilla"),
            "features",
            &[
                ("a.json", feature("minecraft:x", 1)),
                ("b.json", feature("minecraft:x", 2)),
            ],
        );
        let err = PackStack::open(&dir)
            .unwrap()
            .resolve(Family::Features)
            .unwrap_err();
        assert!(err.to_string().contains("same layer"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    const ROOM: ReadLimits = ReadLimits {
        file: 1 << 20,
        total: 1 << 20,
        entries: 100,
    };

    /// Archived, nested and loose documents in three layers, with overrides.
    fn layered(name: &str) -> (PathBuf, PackStack) {
        let dir = scratch(name);
        let packs = dir.join("behavior_packs");
        std::fs::write(
            dir.join("definitions/features/coal.json"),
            feature("t:coal", 1),
        )
        .unwrap();
        let two = [("b.json", feature("t:b", 2)), ("a.json", feature("t:a", 3))];
        write_archive(&packs.join("vanilla"), "features", &two);
        let newer = packs.join("vanilla_1.18.0");
        write_archive(&newer, "features/deep", &[("a.json", feature("t:a", 4))]);
        std::fs::create_dir_all(newer.join("features/x")).unwrap();
        std::fs::write(newer.join("features/x/coal.json"), feature("t:coal", 5)).unwrap();
        let stack = PackStack::open(&dir).unwrap();
        (dir, stack)
    }

    #[test]
    fn families_that_were_read_answer_as_the_files_do() {
        let (dir, stack) = layered("read");
        let mut read = stack.clone();
        read.read(&[Family::Features, Family::Biomes], ROOM)
            .unwrap();
        let of = |stack: &PackStack| {
            let files = stack.files(Family::Features).unwrap();
            let files = files
                .into_iter()
                .map(|f| (f.origin, f.layer, f.entry, f.bytes));
            let docs = stack.resolve(Family::Features).unwrap();
            let docs = docs.into_values().map(|d| (d.identifier, d.source, d.body));
            (files.collect::<Vec<_>>(), docs.collect::<Vec<_>>())
        };
        let from_files = of(&stack);
        assert_eq!(from_files.0.len(), 5);
        assert_eq!(of(&read), from_files);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(of(&read), from_files, "nothing is read again");
        assert!(read.files(Family::Biomes).unwrap().is_empty());
    }

    #[test]
    fn reading_stops_at_each_limit() {
        let (dir, stack) = layered("limits");
        let families = [Family::Features];
        let refusal = |limits| stack.clone().read(&families, limits).unwrap_err();
        // Four files, of which two archives list three entries.
        let few = |entries| ReadLimits { entries, ..ROOM };
        stack.clone().read(&families, few(7)).unwrap();
        for entries in [0, 3, 6] {
            let error = refusal(few(entries)).to_string();
            assert!(error.contains("file count limit"), "{error}");
        }
        for limits in [
            ReadLimits { file: 10, ..ROOM },
            ReadLimits { total: 10, ..ROOM },
        ] {
            assert!(refusal(limits).to_string().contains("size"));
        }
        // The payload of an archive counts besides its file.
        let sizes = stack.inputs(Family::Features);
        let sizes = sizes.iter().map(|path| path.metadata().unwrap().len());
        let total = sizes.sum();
        assert!(
            refusal(ReadLimits { total, ..ROOM })
                .to_string()
                .contains("size")
        );

        let empty = dir.join("definitions/features/empty.json");
        std::fs::write(empty, "").unwrap();
        assert!(refusal(ROOM).to_string().contains("empty JSON document"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_does_not_lead_out_of_the_pack() {
        let (dir, _) = layered("junction");
        let outside = scratch("junction-target");
        std::fs::write(outside.join("coal.json"), feature("t:out", 1)).unwrap();
        for link in ["features/linked", "__brarchive/features/linked", "features"] {
            let pack = dir.join("behavior_packs/vanilla_1.19.0");
            // `mklink` takes a slash for a switch.
            let link: PathBuf = pack.join(link).components().collect();
            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .args([&link, &outside])
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
            let mut stack = PackStack::open(&dir).unwrap();
            let error = stack.read(&[Family::Features], ROOM).unwrap_err();
            assert!(error.to_string().contains("symlink"), "{error}");
            std::fs::remove_dir(&link).unwrap();
            std::fs::remove_dir_all(pack).unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn missing_layout_names_the_missing_directory() {
        let dir = std::env::temp_dir().join(format!(
            "unastar_bedrock_codegen_none_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let err = PackStack::open(&dir).unwrap_err().to_string();
        assert!(err.contains("definitions"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn loose_path_keyed_families_preserve_subdirectories() {
        let root = std::env::temp_dir().join(format!("unastar-packs-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for family in ["entities", "chests"] {
            let dir = root.join("loot_tables").join(family);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("shared.json"), "{}").unwrap();
        }
        let files = PackStack::single_pack("test", &root)
            .files(Family::LootTables)
            .unwrap();
        let entries: Vec<_> = files.iter().map(|file| file.entry.as_str()).collect();
        assert_eq!(entries, ["chests/shared.json", "entities/shared.json"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn nested_archives_and_loose_files_share_family_relative_paths() {
        use crate::brarchive::{Entry, encode};

        let root =
            std::env::temp_dir().join(format!("unastar-packs-nested-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let archives = root.join("__brarchive/loot_tables");
        std::fs::create_dir_all(archives.join("equipment")).unwrap();
        for (archive, marker) in [
            ("chests.brarchive", "chest"),
            ("entities.brarchive", "entity"),
            ("equipment/trials.brarchive", "equipment"),
        ] {
            let entries = [
                Entry {
                    name: "z.json".into(),
                    data: format!("{{\"marker\":\"{marker}\"}}").into_bytes(),
                },
                Entry {
                    name: "shared.json".into(),
                    data: b"{}".to_vec(),
                },
            ];
            std::fs::write(archives.join(archive), encode(&entries)).unwrap();
        }
        std::fs::create_dir_all(root.join("loot_tables/chests")).unwrap();
        std::fs::write(
            root.join("loot_tables/chests/shared.json"),
            b"{\"loose\":true}",
        )
        .unwrap();
        let files = PackStack::single_pack("test", &root)
            .files(Family::LootTables)
            .unwrap();
        let entries: Vec<_> = files.iter().map(|file| file.entry.as_str()).collect();
        assert_eq!(
            entries,
            [
                "chests/z.json",
                "chests/shared.json",
                "entities/z.json",
                "entities/shared.json",
                "equipment/trials/z.json",
                "equipment/trials/shared.json",
                "chests/shared.json",
            ]
        );
        assert_eq!(
            crate::json::parse(&files[6].origin, &files[6].bytes).unwrap()["loose"],
            true
        );
        assert_eq!(files[4].origin, "test/loot_tables:equipment/trials/z.json");
        std::fs::remove_dir_all(root).unwrap();
    }
}
