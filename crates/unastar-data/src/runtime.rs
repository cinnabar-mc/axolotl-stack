//! Base packs are installed once, before constructing any process-wide registry.
//! Add-ons continue to belong to individual servers.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use serde_json::Value;
use unastar_packs::actor::{self, ActorDefinition, ActorParser};
use unastar_packs::packs::{
    BASE_GAME_VERSION, ENTRY_LIMIT, Family, PackStack, checked_type, entries, vanilla_pack_version,
};
use unastar_rules::filter::FilterRegistry;
use unastar_rules::loot::LootTables;
use unastar_rules::trade::TradeTable;

use crate::{
    actor_components::ActorComponent, biomes, item_components, loot, map_colors, recipes,
    spawn_rules, trades,
};

type Result<T> = std::result::Result<T, String>;
pub(crate) type Documents = BTreeMap<String, Value>;
const FILE_LIMIT: u64 = 16 << 20;
const TOTAL_LIMIT: u64 = 128 << 20;
const PACK_VERSION: [u32; 3] = [1, 26, 70];

pub struct Data {
    root: Option<PathBuf>,
    pub(crate) parser: ActorParser<'static>,
    actors: Vec<Arc<ActorDefinition>>,
    pub(crate) biomes: Vec<biomes::BiomeData>,
    pub(crate) loot: LootTables,
    pub(crate) trades: BTreeMap<String, TradeTable>,
    pub(crate) items: Documents,
    pub(crate) recipes: Documents,
    pub(crate) spawn: Documents,
    pub(crate) lang: String,
    pub(crate) colors: map_colors::Table,
    pub(crate) schema: Arc<schema::Schema>,
}

static BASE: OnceLock<Data> = OnceLock::new();

/// Reject switching roots after any of the shared registries have been read.
pub fn install(root: Option<&Path>) -> Result<()> {
    install_checked(root, |_| Ok(()))
}

/// Publish the base pack only after downstream cross-references have passed.
pub fn install_checked<T>(
    root: Option<&Path>,
    check: impl FnOnce(&Data) -> Result<T>,
) -> Result<T> {
    let conflict = || "base data already initialized with another directory".to_string();
    if let Some(data) = BASE.get() {
        if data.root.as_deref() != root {
            return Err(conflict());
        }
        return check(data);
    }
    let candidate = Data::load(root).map_err(|e| match root {
        Some(dir) => format!("base data at {}: {e}", dir.display()),
        None => e,
    })?;
    let result = schema::with_schema(&candidate.schema, || check(&candidate))?;
    if BASE.set(candidate).is_err() && data().root.as_deref() != root {
        return Err(conflict());
    }
    Ok(result)
}

/// Library callers without a server config get just the native registries.
pub(crate) fn data() -> &'static Data {
    BASE.get_or_init(|| {
        #[cfg(any(test, feature = "test-samples"))]
        {
            if let Some(path) = std::env::var_os("UNASTAR_TEST_PACK") {
                return Data::load(Some(Path::new(&path))).expect("UNASTAR_TEST_PACK");
            }
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/vanilla_bp");
            if path.join("behavior_pack").is_dir() {
                return Data::load(Some(&path)).expect("pinned sample pack");
            }
        }
        Data::load(None).expect("built-in registry facts")
    })
}

pub(crate) use schema::schema_default;

/// Read one optional file, even if it grows between metadata and read.
pub fn read_optional(root: &Path, path: &Path, max_bytes: u64) -> Result<Option<Vec<u8>>> {
    if checked_type(root, path)
        .map_err(|e| e.to_string())?
        .is_none()
    {
        return Ok(None);
    }
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(err(e)),
    };
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() as u64 > max_bytes {
        return Err(format!("{} exceeds {max_bytes} bytes", path.display()));
    }
    Ok(Some(bytes))
}

/// Select all versioned vanilla layers in numeric order, excluding experiments.
pub fn stack(root: &Path) -> Result<PackStack> {
    let packs = root.join("behavior_packs");
    if checked_type(root, &packs)
        .map_err(|e| e.to_string())?
        .is_some()
    {
        let mut layers = Vec::new();
        let mut remaining = ENTRY_LIMIT;
        for (path, kind) in entries(root, &packs, &mut remaining).map_err(|e| e.to_string())? {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if let Some(version) = vanilla_pack_version(&name)
                && version.as_slice() <= PACK_VERSION.as_slice()
                && kind.is_dir()
            {
                layers.push((version, name, path));
            }
        }
        layers.sort();
        return Ok(PackStack {
            layers: layers
                .into_iter()
                .flat_map(|(_, name, path)| PackStack::single_pack(name, path).layers)
                .collect(),
        });
    }
    let pack = root.join("behavior_pack");
    Ok(PackStack::single_pack(
        "vanilla",
        if checked_type(root, &pack)
            .map_err(|e| e.to_string())?
            .is_some()
        {
            pack
        } else {
            root.to_owned()
        },
    ))
}

/// Charge both the input and expanded archive entries to the startup budget.
fn check_inputs(root: &Path, stack: &PackStack, families: &[Family]) -> Result<()> {
    let mut left = TOTAL_LIMIT;
    let mut count = ENTRY_LIMIT;
    for &family in families {
        for path in stack.try_inputs(family).map_err(|e| e.to_string())? {
            let error = || {
                format!(
                    "{} exceeds the base pack size or file count limit",
                    path.display()
                )
            };
            let size = fs::metadata(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .len();
            if size > FILE_LIMIT {
                return Err(error());
            }
            left = left.checked_sub(size).ok_or_else(error)?;
            count = count.checked_sub(1).ok_or_else(error)?;
            if path.extension().is_some_and(|ext| ext == "brarchive") {
                let bytes = read_optional(root, &path, FILE_LIMIT)?.ok_or_else(error)?;
                // Validate expansion before PackStack allocates the archive's entries.
                if let Some(n) = bytes.get(8..12) {
                    let n = u32::from_le_bytes(n.try_into().unwrap()) as usize;
                    count = count.checked_sub(n).ok_or_else(error)?;
                    for entry in bytes
                        .get(16..)
                        .unwrap_or_default()
                        .chunks_exact(256)
                        .take(n)
                    {
                        let len = u32::from_le_bytes(entry[252..].try_into().unwrap());
                        left = left.checked_sub(u64::from(len)).ok_or_else(error)?;
                    }
                }
            } else if size == 0 {
                return Err(format!("{}: empty JSON document", path.display()));
            }
        }
    }
    Ok(())
}

/// Load path-keyed documents with the last layer winning.
pub(crate) fn documents(stack: &PackStack, family: Family) -> Result<Documents> {
    let mut docs = Documents::new();
    let mut opaque = 0;
    for file in stack.files(family).map_err(|e| e.to_string())? {
        if family == Family::Trading
            && file.bytes.starts_with(b"\x7fMCB")
            && stack.layers.iter().any(|layer| {
                layer
                    .root
                    .parent()
                    .is_some_and(|p| p.ends_with("behavior_packs"))
            })
        {
            opaque += 1;
            continue;
        }
        let value =
            unastar_packs::json::parse(&file.origin, &file.bytes).map_err(|e| e.to_string())?;
        docs.insert(file.entry, value);
    }
    if opaque > 0 {
        eprintln!("Skipping {opaque} opaque BDS trade documents (MCB)");
    }
    Ok(docs)
}

pub const STRUCTURE_LISTS: [&str; 4] =
    ["jigsaws", "processors", "structure_sets", "template_pools"];

/// Resolve named worldgen families for the join packet.
pub fn structures(root: &Path) -> Result<BTreeMap<String, Vec<Value>>> {
    use Family::*;
    let stack = stack(root)?;
    let families = [JigsawStructures, Processors, StructureSets, TemplatePools];
    check_inputs(root, &stack, &families)?;
    let mut result = BTreeMap::new();
    for (family, key) in families.into_iter().zip(STRUCTURE_LISTS) {
        let docs = stack.resolve(family).map_err(|e| e.to_string())?;
        result.insert(key.into(), docs.into_values().map(|doc| doc.body).collect());
    }
    Ok(result)
}

/// Retain origins for the manifest and for item and recipe diagnostics.
fn named(stack: &PackStack, family: Family, layered: bool) -> Result<Documents> {
    if layered {
        // BDS keeps the first recipe per identifier within each layer.
        let mut resolved = BTreeMap::new();
        let mut opaque = 0;
        for layer in &stack.layers {
            let one = PackStack {
                layers: vec![layer.clone()],
            };
            let mut current = BTreeMap::new();
            for file in one.files(family).map_err(|e| e.to_string())? {
                if family == Family::Items && file.bytes.starts_with(b"\x7fMCB") {
                    opaque += 1;
                    continue;
                }
                let doc = unastar_packs::packs::parse_document(&file.origin, &file.bytes)
                    .map_err(|e| e.to_string())?;
                let value = unastar_packs::json::parse(&file.origin, &file.bytes)
                    .map_err(|e| e.to_string())?;
                let entry = (file.origin, value);
                if family == Family::Recipes {
                    current.entry(doc.identifier).or_insert(entry);
                } else {
                    current.insert(doc.identifier, entry);
                }
            }
            resolved.extend(current);
        }
        if opaque > 0 {
            eprintln!("Skipping {opaque} opaque BDS item documents (MCB)");
        }
        return Ok(resolved.into_values().collect());
    }
    let mut docs = Documents::new();
    for file in stack.files(family).map_err(|e| e.to_string())? {
        let value =
            unastar_packs::json::parse(&file.origin, &file.bytes).map_err(|e| e.to_string())?;
        docs.insert(file.origin, value);
    }
    Ok(docs)
}

impl Data {
    /// Resolved definitions in identifier order.
    pub fn actors(&self) -> &[Arc<ActorDefinition>] {
        &self.actors
    }

    /// Item components before registry freeze.
    pub fn items(&self) -> Result<Vec<item_components::PackItem>> {
        item_components::decode_documents(&self.items).map_err(|e| e.to_string())
    }

    /// The recipes selected by pack and format version.
    pub fn recipes(&self) -> Result<Vec<recipes::PackRecipe>> {
        recipes::decode_documents(&self.recipes).map_err(|e| e.to_string())
    }

    fn load(root: Option<&Path>) -> Result<Self> {
        if let Some(path) = root
            && path.exists()
            && !path.is_dir()
        {
            return Err(format!("{} is not a directory", path.display()));
        }
        let stack = match root {
            Some(root) => stack(root)?,
            None => PackStack { layers: Vec::new() },
        };
        use Family::*;
        if let Some(root) = root {
            check_inputs(
                root,
                &stack,
                &[
                    Entities, Biomes, Items, LootTables, Trading, Recipes, SpawnRules,
                ],
            )?;
        }
        let schemas = schemas(root)?;
        let parser = parser(&schemas)?;
        let defaults = defaults(&schemas)?;
        let schema = Arc::new(schema::Schema { schemas, defaults });
        let resolved = actor::resolve_stack_through(&stack, &parser, PACK_VERSION)
            .map_err(|e| e.to_string())?;
        if stack.layers.len() == 1
            && let Some((origin, reason)) = resolved.skipped.first()
        {
            return Err(format!("{origin}: {reason}"));
        }
        let actors = resolved
            .definitions
            .into_values()
            .map(|d| {
                for name in &d.definition.ignored_components {
                    eprintln!(
                        "warning: {}: skipping unregistered base component {name}",
                        d.source
                    );
                }
                Arc::from(d.definition)
            })
            .collect();
        let layered = stack.layers.first().is_some_and(|layer| {
            layer
                .root
                .parent()
                .is_some_and(|p| p.ends_with("behavior_packs"))
        });
        let mut items = named(&stack, Items, layered)?;
        let mut recipes = named(&stack, Recipes, layered)?;
        let spawn = documents(&stack, SpawnRules)?;
        let mut skipped = Vec::new();
        for (path, value) in &items {
            let item =
                item_components::parse_item_document(path, value).map_err(|e| e.to_string())?;
            if item.format_version.0 > BASE_GAME_VERSION
                && crate::items::get(&item.identifier).is_none()
            {
                skipped.push(path.clone());
            }
        }
        for path in &skipped {
            items.remove(path);
        }
        let unavailable_items = skipped.len();
        skipped.clear();
        for (path, value) in &recipes {
            let recipe = recipes::parse_recipe_document(path, value).map_err(|e| e.to_string())?;
            // New BDS layers can ship legacy recipe formats and opaque item files.
            let newer_layer = path
                .split_once('/')
                .and_then(|(layer, _)| vanilla_pack_version(layer))
                .is_some_and(|version| version.as_slice() > BASE_GAME_VERSION.as_slice());
            if (newer_layer || unavailable_items > 0 || recipe.format_version.0 > BASE_GAME_VERSION)
                && !recipes::supported_result(recipe).map_err(|e| e.to_string())?
            {
                skipped.push(path.clone());
            }
        }
        for path in &skipped {
            recipes.remove(path);
        }
        if unavailable_items + skipped.len() > 0 {
            eprintln!(
                "Skipping {unavailable_items} newer items and {} recipes without native IDs",
                skipped.len()
            );
        }
        schema::with_schema(&schema, || {
            spawn.iter().try_for_each(|(path, value)| {
                spawn_rules::decode(path, value)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            })
        })?;
        let biomes = biomes::load(&stack)?;
        let colors = map_colors::load(root, &stack, &biomes)?;
        let mut lang = String::new();
        if let Some(root) = root {
            for dir in ["resource_pack", "resource_packs/vanilla"] {
                let path = root.join(dir).join("texts/en_US.lang");
                if let Some(bytes) = read_optional(root, &path, FILE_LIMIT)? {
                    lang =
                        String::from_utf8(bytes).map_err(|e| format!("{}: {e}", path.display()))?;
                    break;
                }
            }
        }
        Ok(Self {
            root: root.map(Path::to_owned),
            parser,
            actors,
            biomes,
            loot: loot::load(&stack)?,
            trades: trades::load(&stack)?,
            items,
            recipes,
            spawn,
            lang,
            colors,
            schema,
        })
    }
}

#[path = "runtime/schema.rs"]
mod schema;
use schema::{defaults, parser, schemas};

/// Run the optional pinned-pack comparisons only when the fixture is present.
#[cfg(test)]
pub(crate) fn test_pack() -> bool {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/vanilla_bp");
    if !path.join("behavior_pack").is_dir() {
        eprintln!("missing fixture: bedrock-samples at {}", path.display());
        return false;
    }
    install(Some(&path)).expect("pinned bedrock-samples");
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn newer_layers_can_use_legacy_recipe_formats_without_native_results() {
        let dir = tempfile::tempdir().unwrap();
        let recipes = dir.path().join("behavior_packs/vanilla_1.26.70/recipes");
        fs::create_dir_all(&recipes).unwrap();
        for (id, reagent) in [("freezing", "ice_ball"), ("swiftness", "sugar")] {
            let brew = serde_json::json!({"format_version":"1.12","minecraft:recipe_brewing_mix":{
                "description":{"identifier":format!("fixture:{id}")},
                "tags":["brewing_stand"], "input":"minecraft:potion_type:awkward",
                "reagent":format!("minecraft:{reagent}"), "output":format!("minecraft:potion_type:{id}")
            }});
            fs::write(recipes.join(format!("{id}.json")), brew.to_string()).unwrap();
        }
        let bake = |id: &str, output: &str| {
            serde_json::json!({"format_version":"1.12","minecraft:recipe_furnace":{
                "description":{"identifier":id}, "tags":["furnace"],
                "input":"minecraft:sand", "output":output
            }})
        };
        for (id, result) in [
            ("glass", "minecraft:glass"),
            ("bricks", "minecraft:packed_ice_bricks"),
        ] {
            fs::write(
                recipes.join(format!("{id}.json")),
                bake(id, result).to_string(),
            )
            .unwrap();
        }
        let data = Data::load(Some(dir.path())).unwrap();
        let recipes = data.recipes().unwrap();
        let ids: Vec<_> = recipes
            .iter()
            .map(|recipe| recipe.identifier.as_str())
            .collect();
        assert_eq!(ids, ["fixture:swiftness", "glass"]);
    }

    #[test]
    fn malformed_and_oversized_base_data_fail_with_a_path() {
        let dir = tempfile::tempdir().unwrap();
        let pack = dir.path().join("loot_tables");
        fs::create_dir(&pack).unwrap();
        let file = pack.join("broken.json");
        fs::write(&file, "{").unwrap();
        let load = || Data::load(Some(dir.path())).err().unwrap();
        assert!(load().contains("broken.json"));
        fs::File::create(file)
            .unwrap()
            .set_len(FILE_LIMIT + 1)
            .unwrap();
        let error = load();
        assert!(
            error.contains("broken.json") && error.contains("size"),
            "{error}"
        );
    }

    #[test]
    #[cfg(unix)]
    fn reject_links_in_pack_trees_and_optional_inputs() {
        use std::os::unix::fs::symlink;
        let outside = tempfile::tempdir().unwrap();
        let file = outside.path().join("outside.json");
        fs::write(&file, r#"{"pools":[]}"#).unwrap();
        for (path, target) in [
            ("loot_tables/loop", Path::new(".")),
            ("loot_tables/probe.json", file.as_path()),
            ("behavior_pack", outside.path()),
            ("behavior_packs/vanilla", outside.path()),
            ("metadata", outside.path()),
            ("resource_pack/texts", outside.path()),
            ("blocks", outside.path()),
            ("__brarchive", outside.path()),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let link = dir.path().join(path);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            symlink(target, &link).unwrap();
            let error = Data::load(Some(dir.path())).err().unwrap_or_default();
            assert!(
                error.contains("symlink") && error.contains(path),
                "{path}: {error}"
            );
        }
    }

    #[test]
    fn reject_deep_tree_before_collecting_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("loot_tables").join("a/".repeat(33))).unwrap();
        assert!(
            Data::load(Some(dir.path()))
                .err()
                .unwrap_or_default()
                .contains("depth")
        );
    }
}
