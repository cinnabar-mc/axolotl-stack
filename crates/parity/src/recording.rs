//! `no_recording`: why a `done` row counts as checked although no recording of
//! BDS stands behind it (decision 0138). Each reason claims something this
//! module can look up; a claim it cannot prove is a problem, not a warning.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::Path;

use anyhow::Context as _;
use serde::Deserialize;
use unastar_data::recipes::{self, RecipeKind};
use unastar_data::{actor_picks, blocks, item_blocks};

use crate::catalog::{Domain, DomainRows, Row};
use crate::check::TestFiles;
use crate::sources::items::placed_block;
use crate::status::{Entry, Status, StatusFile};

const DROPS: &str = "crates/unastar-data/data/measured/block_drops";
const PICKS: &str = "crates/unastar-data/data/measured/block_picks.json";
/// What BDS sends, not the table our server sends: that one is of another
/// source, with items BDS hides.
const CREATIVE: &str = "crates/unastar-data/data/measured/creative_inventory.json";

/// Items a player makes in the world, which no table names: a book and quill
/// becomes a written book when it is signed.
const MADE_BY_HAND: &[&str] = &["minecraft:written_book"];

/// The accepted reasons, in the order of the README's table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoRecording {
    /// Nobody can get or make the item on BDS.
    Ungiven,
    /// Java Edition's generator, compared with frames of Java Edition.
    JavaEdition,
}

impl NoRecording {
    pub fn as_str(self) -> &'static str {
        match self {
            NoRecording::Ungiven => "ungiven",
            NoRecording::JavaEdition => "java_edition",
        }
    }
}

impl fmt::Display for NoRecording {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Items BDS gives nobody: `/replaceitem` refuses them and no committed table
/// shows another way to one.
///
/// A creative player can pick any placed block, so an item of a block counts
/// only when BDS was asked for the pick of that block (`block_picks.json`).
/// What a block drops or gives to a pick is no way to an item when only a
/// script can put the block into a world: a script can hand out any item.
#[derive(Default)]
pub struct Ungiven(Option<Result<HashSet<String>, String>>);

impl Ungiven {
    #[cfg(test)]
    fn of(items: &[&str]) -> Self {
        Ungiven(Some(Ok(items.iter().map(|&i| i.to_owned()).collect())))
    }

    /// Read on first use: most runs of the tests need no table.
    fn items(&mut self, root: &Path) -> Result<&HashSet<String>, String> {
        self.0
            .get_or_insert_with(|| unobtainable(root).map_err(|e| format!("{e:#}")))
            .as_ref()
            .map_err(Clone::clone)
    }
}

pub fn unobtainable(root: &Path) -> anyhow::Result<HashSet<String>> {
    let picks = BlockPicks::read(root)?;
    let mut found = dropped(&root.join(DROPS), &picks)?;
    found.extend(picks.given());
    found.extend(MADE_BY_HAND.iter().map(|&item| item.to_owned()));
    found.extend(
        actor_picks::vanilla()
            .items
            .values()
            .map(|pick| pick.item.clone()),
    );
    found.extend(creative_items(root)?);
    for recipe in recipes::decode_vanilla()? {
        match recipe.kind {
            RecipeKind::Shaped { results, .. } | RecipeKind::Shapeless { results, .. } => {
                found.extend(results.into_iter().map(|item| item.name));
            }
            RecipeKind::Furnace { output, .. } => {
                found.insert(output.name);
            }
            RecipeKind::SmithingTransform { result, .. } => {
                found.insert(result.name);
            }
            // These change an item's data, not which item it is.
            RecipeKind::BrewingMix { .. }
            | RecipeKind::BrewingContainer { .. }
            | RecipeKind::SmithingTrim { .. } => {}
        }
    }
    let refused = &item_blocks::item_blocks().not_given;
    Ok(refused
        .iter()
        .filter(|item| {
            let block = placed_block(item);
            !found.contains(*item) && (blocks::get(&block).is_none() || picks.asked(&block))
        })
        .cloned()
        .collect())
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> anyhow::Result<T> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

/// The items of the creative inventory BDS sends a joining player.
fn creative_items(root: &Path) -> anyhow::Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Inventory {
        items: Vec<Item>,
    }
    #[derive(Deserialize)]
    struct Item {
        item: String,
    }
    let inventory: Inventory = read(&root.join(CREATIVE))?;
    Ok(inventory.items.into_iter().map(|item| item.item).collect())
}

/// What a creative player's pick of a placed block gave on BDS.
#[derive(Deserialize)]
struct BlockPicks {
    blocks: BTreeMap<String, Picked>,
    /// Neither pick gave anything.
    no_item: Vec<String>,
    /// Neither a command nor a script keeps the block in a world.
    not_placed: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Picked {
    item: Option<String>,
    with_data: Option<Box<Picked>>,
    /// `script` for a block `/setblock` does not know.
    by: Option<String>,
}

impl BlockPicks {
    fn read(root: &Path) -> anyhow::Result<Self> {
        read(&root.join(PICKS))
    }

    fn asked(&self, block: &str) -> bool {
        self.blocks.contains_key(block)
            || self.not_placed.contains_key(block)
            || self.no_item.iter().any(|name| name == block)
    }

    fn only_by_script(&self, block: &str) -> bool {
        self.blocks
            .get(block)
            .is_some_and(|picked| picked.by.is_some())
    }

    /// Every item a pick gave, without and with the block's data, of the blocks
    /// a player can meet.
    fn given(&self) -> impl Iterator<Item = String> {
        self.blocks
            .values()
            .filter(|picked| picked.by.is_none())
            .flat_map(|picked| {
                let with_data = picked.with_data.as_ref();
                let with_data = with_data.and_then(|picked| picked.item.clone());
                picked.item.clone().into_iter().chain(with_data)
            })
    }
}

/// Every item a block a player can meet dropped on BDS, from the measured drop
/// tables.
fn dropped(dir: &Path, picks: &BlockPicks) -> anyhow::Result<HashSet<String>> {
    #[derive(Deserialize)]
    struct Table {
        block: String,
        cases: Vec<Case>,
    }
    #[derive(Deserialize)]
    struct Case {
        /// Per outcome (`item@data x count`, `;` between stacks) how often it came.
        observed: Option<BTreeMap<String, u64>>,
    }
    let mut items = HashSet::new();
    let files = std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))?;
    for file in files {
        let table: Table = read(&file?.path())?;
        if picks.only_by_script(&table.block) {
            continue;
        }
        for outcome in table
            .cases
            .iter()
            .filter_map(|case| case.observed.as_ref())
            .flat_map(|observed| observed.keys())
        {
            for stack in outcome.split(';') {
                let item = stack.split('@').next().unwrap_or(stack);
                if !items.contains(item) {
                    items.insert(item.to_owned());
                }
            }
        }
    }
    Ok(items)
}

/// Problems with the `no_recording` fields of one domain.
pub fn validate(
    root: &Path,
    rows: &DomainRows,
    entries: &StatusFile,
    files: &mut TestFiles,
    ungiven: &mut Ungiven,
) -> Vec<String> {
    let domain = rows.domain;
    let mut problems = Vec::new();
    for row in &rows.rows {
        let Some(entry) = entries.get(&row.id) else {
            continue;
        };
        let Some(reason) = entry.no_recording else {
            continue;
        };
        let result = if entry.status == Status::Done {
            match reason {
                NoRecording::Ungiven => proves_ungiven(root, domain, row, ungiven),
                NoRecording::JavaEdition => proves_java(root, domain, row, entry, files),
            }
        } else {
            Err(format!(
                "belongs on a `done` row, not on `{}`",
                entry.status.as_str()
            ))
        };
        if let Err(problem) = result {
            problems.push(format!(
                "{domain}: `{}`: `no_recording = \"{reason}\"` {problem}",
                row.id
            ));
        }
    }
    problems
}

fn proves_ungiven(
    root: &Path,
    domain: Domain,
    row: &Row,
    ungiven: &mut Ungiven,
) -> Result<(), String> {
    if domain != Domain::Items {
        return Err("is for items: no measured table names what else BDS never makes".to_owned());
    }
    let item = row.parent.as_deref().unwrap_or(&row.id);
    if ungiven.items(root)?.contains(item) {
        return Ok(());
    }
    Err(format!(
        "is not proven: `{item}` must be in `not_given` of item_blocks.json, the pick of its block \
         must be in block_picks.json, and neither the creative inventory, a recipe, a drop or a \
         pick of a block players can meet, an actor pick nor signing a book may give it"
    ))
}

fn proves_java(
    root: &Path,
    domain: Domain,
    row: &Row,
    entry: &Entry,
    files: &mut TestFiles,
) -> Result<(), String> {
    if domain != Domain::Worldgen || !row.id.starts_with("java/") {
        return Err("is for the `java/` rows of worldgen".to_owned());
    }
    // The committed frames of Java Edition carry its version in their names.
    let name = entry.evidence.rsplit('/').next().unwrap_or_default();
    if !name.contains("1_21_11") || !root.join(&entry.evidence).is_file() {
        return Err("needs `evidence` naming committed frames of Java Edition 1.21.11".to_owned());
    }
    match files.is_tracked(root, &entry.evidence) {
        Ok(true) if files.reads(root, entry) => Ok(()),
        Ok(true) => Err(format!(
            "names `{}`, which no test of the row reads",
            entry.evidence
        )),
        Ok(false) => Err(format!("names `{}`, not tracked by git", entry.evidence)),
        Err(problem) => Err(problem.unwrap_or_else(|| "cannot be checked without git".to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository() -> &'static Path {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
    }

    fn done(reason: NoRecording) -> Entry {
        Entry {
            status: Status::Done,
            no_recording: Some(reason),
            ..Entry::missing()
        }
    }

    fn check(domain: Domain, rows: Vec<(Row, Entry)>, root: &Path) -> Vec<String> {
        let entries = rows
            .iter()
            .map(|(row, entry)| (row.id.clone(), entry.clone()))
            .collect();
        let rows = DomainRows::new(domain, rows.into_iter().map(|(row, _)| row).collect());
        validate(
            root,
            &rows.unwrap(),
            &entries,
            &mut TestFiles::default(),
            &mut Ungiven::of(&["minecraft:portfolio"]),
        )
    }

    /// The one problem of a single row, or "" when its reason holds.
    fn one(domain: Domain, row: Row, entry: Entry) -> String {
        let problems = check(domain, vec![(row, entry)], repository());
        assert!(problems.len() <= 1, "{problems:?}");
        problems.into_iter().next().unwrap_or_default()
    }

    #[test]
    fn an_item_counts_as_ungiven_only_while_no_table_shows_a_way_to_it() {
        let mut ungiven = Ungiven::default();
        let items = ungiven.items(repository()).unwrap();
        for item in [
            "minecraft:portfolio",
            "minecraft:agent_spawn_egg",
            // Its block gives the slab.
            "minecraft:oak_double_slab",
            // Its block gives the seeds.
            "minecraft:item.wheat",
            // Its block gives itself, but only a script places it.
            "minecraft:element_0",
        ] {
            assert!(items.contains(item), "{item}");
        }
        for (item, way) in [
            ("minecraft:stone", "/give knows it"),
            ("minecraft:daylight_detector_inverted", "its block gives it"),
            ("minecraft:npc_spawn_egg", "picking an NPC gives it"),
            ("minecraft:written_book", "signing makes it"),
        ] {
            assert!(!items.contains(item), "{item}: {way}");
        }
    }

    #[test]
    fn ungiven_covers_the_item_and_its_sub_rows_and_no_other_domain() {
        let folio = Row::new("minecraft:portfolio", "materials_misc");
        let entry = || done(NoRecording::Ungiven);
        let used = Row::child(&folio, "use");
        assert_eq!(one(Domain::Items, used, entry()), "");
        assert_eq!(one(Domain::Items, folio.clone(), entry()), "");
        assert!(one(Domain::Blocks, folio, entry()).contains("is for items"));
        let stone = Row::new("minecraft:stone", "blocks");
        assert!(one(Domain::Items, stone, entry()).contains("is not proven"));
    }

    #[test]
    fn only_done_rows_need_a_reason() {
        for status in [
            Status::Missing,
            Status::Partial,
            Status::Verified,
            Status::NotApplicable,
        ] {
            let entry = Entry {
                status,
                ..done(NoRecording::Ungiven)
            };
            let problem = one(Domain::Items, Row::new("minecraft:portfolio", "b"), entry);
            assert!(problem.contains("belongs on a `done` row"), "{problem}");
        }
    }

    #[test]
    fn java_rows_need_committed_frames_of_java_edition() {
        let java = || Row::new("java/overworld/carver/cave", "java");
        let by = |file: &str, evidence: &str| Entry {
            evidence: evidence.to_owned(),
            tests: vec![format!("crates/unastar/tests/{file}::name")],
            ..done(NoRecording::JavaEdition)
        };
        let with = |evidence: &str| by("worldgen_parity.rs", evidence);
        let frames = "crates/unastar/tests/fixtures/java_1_21_11_seed_12345.json";
        let unread = one(Domain::Worldgen, java(), by("persistence.rs", frames));
        assert!(unread.contains("no test of the row reads"), "{unread}");
        assert_eq!(one(Domain::Worldgen, java(), with(frames)), "");
        for evidence in [
            "",
            "none",
            "absent_1_21_11.json",
            "crates/unastar-data/data/measured/fuel_burn_ticks.json",
        ] {
            let problem = one(Domain::Worldgen, java(), with(evidence));
            assert!(problem.contains("frames of Java Edition"), "{problem}");
        }
        let bedrock = Row::new("bedrock/overworld/carver/cave", "bedrock");
        assert!(one(Domain::Worldgen, bedrock, with(frames)).contains("`java/` rows"));
    }
}
