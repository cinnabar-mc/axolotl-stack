//! Behaviour packs laid over the vanilla data before the registries freeze
//! (change `behaviour-packs`).
//!
//! | Folder | Documents are known by | What a pack can do |
//! |---|---|---|
//! | `entities` | identifier | replace a vanilla entity, but not the player; add one that names a vanilla class as `runtime_identifier` |
//! | `loot_tables` | path | replace and add |
//! | `trading` | path | replace and add economy trade tables |
//! | `spawn_rules` | identifier | replace those of vanilla entities |
//! | `recipes` | identifier | replace and add |
//! | `items` | identifier | replace a vanilla item that has a document itself, add one of format 1.16.100 or later |
//!
//! Of several documents with one name the topmost pack's counts, whole.
//! Provisional: that is how the vanilla stack resolves, and the order of a
//! world's list was not measured.
//!
//! A pack is a stranger's: whatever cannot be used is left out with a line that
//! names its file, and never stops the start. What the vanilla registries
//! `expect` of their own data is therefore checked before it reaches them.

mod items;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use unastar_data::actor_definitions::{self, ActorDefinition};
use unastar_data::item_components::{PackItem, parse_item_document};
use unastar_data::items::ItemData;
use unastar_data::recipes::{PackRecipe, RecipeRegistry, parse_recipe_document};
use unastar_data::spawn_rules::{self, SpawnRuleFile};
use unastar_packs::actor::{self, Loaded};
use unastar_packs::installed::PackDocument;

use super::entity::{ActorDefinitionRegistry, ActorDefinitionRegistryBuilder};
use super::tables::Tables;
use super::{BlockRegistry, EntityRegistry, ItemRegistry};
use crate::crafting::CraftingCatalog;
use crate::crafting::execution::CraftingExecutor;
use crate::entity::definition::families::FamilyRegistryBuilder;
use crate::entity::definition::properties::ActorPropertyRegistry;
use crate::entity::mob::MobRegistry;

/// The folders of a pack that are read.
pub const FOLDERS: [&str; 6] = [
    "entities",
    "items",
    "loot_tables",
    "recipes",
    "spawn_rules",
    "trading",
];
/// The most documents of all packs of a world.
const MAX_DOCUMENTS: usize = 20_000;
/// The longest identifier or path.
const MAX_NAME_BYTES: usize = 200;
/// Its definition is read in many places that do not know packs.
const PLAYER: &str = "minecraft:player";

/// The documents of one pack.
#[derive(Debug, Clone, Default)]
pub struct Pack {
    /// Where it lies, for messages.
    pub path: String,
    /// By their names in the pack.
    pub documents: Vec<PackDocument>,
}

/// What the packs of a world say, document by document.
#[derive(Debug, Default)]
pub struct Addons {
    /// With the file each is from.
    actors: BTreeMap<String, (String, Arc<ActorDefinition>)>,
    loot: BTreeMap<String, unastar_rules::loot::LootTable>,
    trades: BTreeMap<String, unastar_rules::trade::TradeTable>,
    spawn_rules: BTreeMap<String, SpawnRuleFile>,
    recipes: BTreeMap<String, PackRecipe>,
    items: BTreeMap<String, PackItem>,
    /// What was left out, and why.
    problems: Vec<String>,
}

/// Whether `name` can go into packets, files and commands.
fn check_identifier(name: &str) -> Result<(), String> {
    let known = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/');
    let whole = name
        .split_once(':')
        .is_some_and(|(space, name)| !space.is_empty() && !name.is_empty());
    let mut parts = name.splitn(2, ':');
    if !whole || name.len() > MAX_NAME_BYTES || !parts.all(|part| part.chars().all(known)) {
        return Err(format!("{name:?} is no identifier"));
    }
    Ok(())
}

impl Addons {
    /// Reads the documents of `packs`, the topmost first.
    pub fn read(packs: Vec<Pack>) -> Self {
        let mut addons = Self::default();
        let mut left = MAX_DOCUMENTS;
        for pack in packs {
            for (name, bytes) in &pack.documents {
                let origin = format!("{}/{name}", pack.path);
                if left == 0 {
                    let problem = format!("{origin}: more than {MAX_DOCUMENTS} documents");
                    addons.problems.push(problem);
                    return addons;
                }
                left -= 1;
                if let Err(problem) = addons.add(&origin, name, bytes) {
                    addons.problems.push(problem);
                }
            }
        }
        addons
    }

    /// Adds one document, unless a pack above has one of its name.
    fn add(&mut self, origin: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
        let refuse = |reason: String| format!("{origin}: {reason}");
        let document = unastar_packs::json::parse(origin, bytes).map_err(|e| e.to_string())?;
        let (folder, file) = name.split_once('/').unwrap_or((name, ""));
        match folder {
            "entities" => {
                let loaded = actor::load_value(origin, &document, actor_definitions::parser())
                    .map_err(|error| error.to_string())?;
                let definition = match loaded {
                    Loaded::Definition { definition, .. } => definition,
                    Loaded::Skipped { reason } => return Err(refuse(reason)),
                };
                check_identifier(definition.identifier()).map_err(refuse)?;
                if definition.identifier() == PLAYER {
                    return Err(refuse("players of packs are not supported".into()));
                }
                check_actor(&definition).map_err(refuse)?;
                let identifier = definition.identifier().to_owned();
                let definition = (origin.to_owned(), Arc::from(definition));
                self.actors.entry(identifier).or_insert(definition);
            }
            "loot_tables" => {
                let table = file.trim_end_matches(".json");
                let decoded = unastar_rules::loot::decode_table(table, origin, &document)
                    .map_err(|error| refuse(error.to_string()))?;
                self.loot.entry(table.to_owned()).or_insert(decoded);
            }
            "trading" => {
                // Tables of the old kind have the same form.
                let decoded = unastar_rules::trade::decode_table(name, &document)
                    .map_err(|error| refuse(error.to_string()))?;
                self.trades.entry(name.to_owned()).or_insert(decoded);
            }
            "spawn_rules" => {
                let decoded =
                    spawn_rules::decode(origin, &document).map_err(|error| error.to_string())?;
                let identifier = decoded.identifier().to_owned();
                self.spawn_rules.entry(identifier).or_insert(decoded);
            }
            "recipes" => {
                let decoded =
                    parse_recipe_document(origin, &document).map_err(|error| error.to_string())?;
                let identifier = decoded.identifier.clone();
                self.recipes.entry(identifier).or_insert(decoded);
            }
            "items" => {
                let decoded =
                    parse_item_document(origin, &document).map_err(|error| error.to_string())?;
                check_identifier(&decoded.identifier).map_err(refuse)?;
                let identifier = decoded.identifier.clone();
                self.items.entry(identifier).or_insert(decoded);
            }
            // Only the folders above are asked for.
            _ => {}
        }
        Ok(())
    }

    /// The loot and trade tables with those of the packs.
    pub fn tables(&mut self) -> Tables {
        if self.loot.is_empty() && self.trades.is_empty() {
            return Tables::vanilla();
        }
        let vanilla = Tables::vanilla();
        let mut loot = unastar_rules::loot::LootTables::default();
        for table in vanilla.loot.iter().cloned() {
            loot.insert(table);
        }
        for table in std::mem::take(&mut self.loot).into_values() {
            loot.insert(table);
        }
        let mut trades = vanilla.trades.clone();
        trades.append(&mut self.trades);
        Tables::merged(loot, trades)
    }

    /// The items with those of the packs. `usable` is what the server compiles
    /// from all items; it must hold for the vanilla ones.
    pub fn items(&mut self, usable: impl Fn(&ItemRegistry) -> Result<(), String>) -> ItemRegistry {
        let mut vanilla = ItemRegistry::new();
        vanilla.load_vanilla();
        if self.items.is_empty() {
            return vanilla;
        }
        let documents: HashSet<String> = unastar_data::item_components::decode_vanilla()
            .expect("embedded vanilla item documents decode")
            .into_iter()
            .map(|item| item.identifier)
            .collect();
        let mut next = vanilla.iter().map(|item| item.network_id()).max();
        let mut wanted = Vec::new();
        for (identifier, item) in std::mem::take(&mut self.items) {
            match self.item_row(&vanilla, &documents, &item, &mut next) {
                Ok(row) => wanted.push((row, item)),
                Err(reason) => self
                    .problems
                    .push(format!("{}: item {identifier}: {reason}", item.origin)),
            }
        }
        let load = |wanted: &[(Option<ItemData>, PackItem)]| -> Result<ItemRegistry, String> {
            let rows = wanted.iter().filter_map(|(row, _)| row.clone()).collect();
            let documents = wanted.iter().map(|(_, item)| item.clone()).collect();
            let mut items = ItemRegistry::new();
            items.load_addons(rows, documents)?;
            usable(&items)?;
            Ok(items)
        };
        let name = |(_, item): &(Option<ItemData>, PackItem)| item.origin.clone();
        let (accepted, problems) = accept(wanted, name, |wanted| load(wanted).map(|_| ()));
        self.problems.extend(problems);
        load(&accepted).unwrap_or(vanilla)
    }

    /// The registry row of an item, `None` for the vanilla one.
    fn item_row(
        &mut self,
        vanilla: &ItemRegistry,
        documents: &HashSet<String>,
        item: &PackItem,
        last: &mut Option<i32>,
    ) -> Result<Option<ItemData>, String> {
        let legacy = item.format_version.is_legacy();
        let row = match vanilla.get_by_name(&item.identifier) {
            _ if documents.contains(&item.identifier) && legacy => return Ok(None),
            Some(row) if documents.contains(&item.identifier) => {
                items::replacing_row(row.data(), item)?
            }
            Some(_) => {
                return Err("the game has this item in code, a pack cannot replace it".into());
            }
            None if item.identifier.starts_with("minecraft:") => {
                return Err("only the game adds items to the minecraft namespace".into());
            }
            None if legacy => {
                return Err("a new item needs format_version 1.16.100 or later".into());
            }
            None => {
                let number = last.unwrap_or(0) + 1;
                if i16::try_from(number).is_err() {
                    return Err("there are no numbers left for items".into());
                }
                let row = items::new_row(item, number)?;
                *last = Some(number);
                row
            }
        };
        if !row.untold.is_empty() {
            self.problems.push(format!(
                "{}: item {} is used, but clients are not told of {}",
                item.origin,
                item.identifier,
                row.untold.join(", ")
            ));
        }
        let ignored = items::ignored(&item.components);
        if vanilla.get_by_name(&item.identifier).is_none() && !ignored.is_empty() {
            self.problems.push(format!(
                "{}: item {} is used, but the server does nothing with {}",
                item.origin,
                item.identifier,
                ignored.join(", ")
            ));
        }
        Ok(Some(row.data))
    }

    /// The recipes with those of the packs, and what is compiled from them.
    pub fn recipes(
        &mut self,
        items: &ItemRegistry,
        blocks: &BlockRegistry,
        usable: impl Fn(&CraftingCatalog) -> Result<(), String>,
    ) -> (RecipeRegistry, CraftingCatalog, CraftingExecutor) {
        let vanilla =
            unastar_data::recipes::decode_vanilla().expect("embedded vanilla recipes decode");
        let rows: Vec<ItemData> = items.iter().map(|item| item.data().clone()).collect();
        let compile = |packs: &[PackRecipe]| -> Result<_, String> {
            // The first of an identifier counts.
            let recipes = packs.iter().chain(&vanilla).cloned().collect();
            let recipes =
                RecipeRegistry::with_items(recipes, &rows).map_err(|error| error.to_string())?;
            let catalog = CraftingCatalog::new(&recipes, items, blocks)
                .map_err(|error| format!("{error:#}"))?;
            let executor =
                CraftingExecutor::new(&catalog, items).map_err(|error| format!("{error:#}"))?;
            if !packs.is_empty() {
                usable(&catalog)?;
            }
            Ok((recipes, catalog, executor))
        };
        let wanted: Vec<PackRecipe> = std::mem::take(&mut self.recipes).into_values().collect();
        let name = |recipe: &PackRecipe| recipe.origin.clone();
        let (accepted, problems) = accept(wanted, name, |packs| compile(packs).map(|_| ()));
        self.problems.extend(problems);
        compile(&accepted).expect("vanilla recipes compile against the item registry")
    }

    /// The actors with those of the packs. A vanilla one whose replacement
    /// cannot be compiled stays; a new one that cannot is left out.
    pub fn mobs(
        &mut self,
        items: &Arc<ItemRegistry>,
        tables: Tables,
    ) -> (ActorDefinitionRegistry, ActorPropertyRegistry, MobRegistry) {
        let actors = std::mem::take(&mut self.actors);
        let mut left_out = BTreeSet::new();
        loop {
            let packs: Vec<(&String, &(String, Arc<ActorDefinition>))> = actors
                .iter()
                .filter(|(identifier, _)| !left_out.contains(*identifier))
                .collect();
            let mut builder = ActorDefinitionRegistryBuilder::default();
            builder.load_vanilla();
            for (_, (_, definition)) in &packs {
                builder.register(Arc::clone(definition));
            }
            let definitions = builder.freeze();
            let properties = ActorPropertyRegistry::compile(&definitions)
                .expect("vanilla actor property schemas, and checked ones of packs");
            let mobs = tables
                .while_compiling(|| MobRegistry::compile(&definitions, &properties, items))
                .expect("vanilla mob component kinds and families, and checked ones of packs");
            let broken: Vec<(String, String, String)> = packs
                .iter()
                .filter_map(|&(identifier, (origin, _))| {
                    let reason = mobs.unsupported_reason(identifier)?;
                    Some((identifier.clone(), origin.clone(), reason))
                })
                .collect();
            if broken.is_empty() {
                return (definitions, properties, mobs);
            }
            for (identifier, origin, reason) in broken {
                let kept = if actor_definitions::get(&identifier).is_some() {
                    "; the vanilla one stays"
                } else {
                    ""
                };
                self.problems.push(format!(
                    "{origin}: entity {identifier} is left out: {reason}{kept}"
                ));
                left_out.insert(identifier);
            }
        }
    }

    /// Lists the new actors for clients, and returns their names.
    pub fn list_actors(
        entities: &mut EntityRegistry,
        definitions: &ActorDefinitionRegistry,
    ) -> Vec<String> {
        let mut new = Vec::new();
        for definition in definitions.iter() {
            let identifier = definition.identifier();
            if entities.get_by_name(identifier).is_none()
                && actor_definitions::get(identifier).is_none()
            {
                entities.register_addon(definition);
                new.push(identifier.to_owned());
            }
        }
        new
    }

    /// The spawn rules with those of the packs.
    pub fn spawn_rules(&mut self) -> Vec<SpawnRuleFile> {
        let mut packs = std::mem::take(&mut self.spawn_rules);
        let vanilla = spawn_rules::vanilla().iter();
        let mut rules: Vec<SpawnRuleFile> = vanilla
            .map(|file| {
                packs
                    .remove(file.identifier())
                    .unwrap_or_else(|| file.clone())
            })
            .collect();
        for (identifier, file) in packs {
            if actor_definitions::get(&identifier).is_none() {
                self.problems.push(format!(
                    "{}: spawn rules of the new entity {identifier} are not supported",
                    file.source
                ));
                continue;
            }
            rules.push(file);
        }
        rules
    }

    /// What was left out so far, one line each.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }
}

/// Checks what the registries of all actors ask of each one.
fn check_actor(definition: &ActorDefinition) -> Result<(), String> {
    ActorPropertyRegistry::check(definition).map_err(|error| error.to_string())?;
    FamilyRegistryBuilder::default()
        .register_definition(definition)
        .map_err(|error| error.to_string())
}

/// Those of `wanted` that `usable` takes together, and a line about each other.
/// All at once if that works; else each is tried with those before it, and what
/// was refused again until nothing more is taken: it may need one that came later.
fn accept<T: Clone>(
    wanted: Vec<T>,
    name: impl Fn(&T) -> String,
    usable: impl Fn(&[T]) -> Result<(), String>,
) -> (Vec<T>, Vec<String>) {
    if wanted.is_empty() || usable(&wanted).is_ok() {
        return (wanted, Vec::new());
    }
    let mut accepted = Vec::with_capacity(wanted.len());
    let mut left = wanted;
    loop {
        let before = accepted.len();
        let mut refused = Vec::new();
        // Halves, so that a few broken ones among thousands are found quickly.
        let mut parts = vec![std::mem::take(&mut left)];
        while let Some(mut part) = parts.pop() {
            let sure = accepted.len();
            accepted.extend(part.iter().cloned());
            let Err(reason) = usable(&accepted) else {
                continue;
            };
            accepted.truncate(sure);
            if part.len() == 1 {
                refused.extend(part.pop().map(|one| (one, reason)));
                continue;
            }
            let second = part.split_off(part.len() / 2);
            parts.push(second);
            parts.push(part);
        }
        if refused.is_empty() || accepted.len() == before {
            // It says itself where it lies, or its reason does.
            let say = |(one, reason): &(T, String)| format!("{}: {reason}", name(one));
            return (accepted, refused.iter().map(say).collect());
        }
        left = refused.into_iter().map(|(one, _)| one).collect();
    }
}
