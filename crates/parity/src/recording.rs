//! `no_recording`: why a `done` row counts as checked although no recording of
//! BDS stands behind it (decision 0138). Each reason claims something this
//! module can look up; a claim it cannot prove is a problem, not a warning.

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::path::Path;

use anyhow::Context as _;
use serde::Deserialize;
use unastar_data::recipes::{self, RecipeKind};
use unastar_data::{actor_picks, creative, item_blocks};

use crate::catalog::{Domain, DomainRows, Row};
use crate::check::TestFiles;
use crate::status::{Entry, Status, StatusFile};

const DROPS: &str = "crates/unastar-data/data/measured/block_drops";

/// Items a player makes in the world, which no table names: a book and quill
/// becomes a written book when it is signed.
const MADE_BY_HAND: &[&str] = &["minecraft:written_book"];

/// The accepted reasons, in the order of the README's table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoRecording {
    /// Nobody can get or make the item on BDS.
    Ungiven,
    /// The pack's own data, which one test compares for every row at once.
    PackData,
    /// Java Edition's generator, compared with frames of Java Edition.
    JavaEdition,
    /// The whole row is a limit of ours, named in `limits`.
    OurLimit,
}

impl NoRecording {
    pub fn as_str(self) -> &'static str {
        match self {
            NoRecording::Ungiven => "ungiven",
            NoRecording::PackData => "pack_data",
            NoRecording::JavaEdition => "java_edition",
            NoRecording::OurLimit => "our_limit",
        }
    }
}

impl fmt::Display for NoRecording {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Items BDS gives nobody: `/replaceitem` refuses them, and no committed table
/// shows another way to one.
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

fn unobtainable(root: &Path) -> anyhow::Result<HashSet<String>> {
    let mut found = dropped(&root.join(DROPS))?;
    found.extend(MADE_BY_HAND.iter().map(|&item| item.to_owned()));
    found.extend(
        actor_picks::vanilla()
            .items
            .values()
            .map(|pick| pick.item.clone()),
    );
    for (_, groups) in creative::CreativeInventoryData::load().all_groups_ordered() {
        let items = groups.iter().flat_map(|group| group.items);
        found.extend(items.map(|item| item.name.to_owned()));
    }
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
        .filter(|item| !found.contains(*item))
        .cloned()
        .collect())
}

/// Every item a block dropped on BDS, from the measured drop tables.
fn dropped(dir: &Path) -> anyhow::Result<HashSet<String>> {
    #[derive(Deserialize)]
    struct Table {
        cases: Vec<Case>,
    }
    #[derive(Deserialize)]
    struct Case {
        /// Per outcome (`item@data x count`, `;` between stacks) how often it came.
        observed: Option<std::collections::BTreeMap<String, u64>>,
    }
    let mut items = HashSet::new();
    let files = std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))?;
    for file in files {
        let path = file?.path();
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let table: Table =
            serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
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
    // Facets whose meaning a recording settled on at least one row.
    let recorded: BTreeSet<&str> = rows
        .rows
        .iter()
        .filter(|row| {
            entries
                .get(&row.id)
                .is_some_and(|entry| entry.status == Status::Verified)
        })
        .filter_map(Row::facet)
        .collect();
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
                NoRecording::PackData => proves_pack_data(root, row, entry, files, &recorded),
                NoRecording::JavaEdition => proves_java(root, domain, row, entry, files),
                NoRecording::OurLimit if entry.limits.is_empty() => {
                    Err("needs `limits` naming the limit".to_owned())
                }
                NoRecording::OurLimit => Ok(()),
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
        "is not proven: `{item}` must be in `not_given` of item_blocks.json, and neither the creative \
         inventory, a recipe, a measured block drop, a pick nor signing a book may give it"
    ))
}

fn proves_pack_data(
    root: &Path,
    row: &Row,
    entry: &Entry,
    files: &mut TestFiles,
    recorded: &BTreeSet<&str>,
) -> Result<(), String> {
    let Some(facet) = row.facet() else {
        return Err("is for sub-rows, each of which is one value of the pack".to_owned());
    };
    if facet.starts_with("behavior.") {
        return Err("is for plain values: what a goal does is not in the pack".to_owned());
    }
    if !recorded.contains(facet) {
        return Err(format!(
            "needs one `verified` `{facet}` row: a recording has to show once what the value means"
        ));
    }
    if entry
        .tests
        .iter()
        .any(|test| files.compares_with_pack(root, test, facet))
    {
        return Ok(());
    }
    Err(format!(
        "needs a test whose doc comment says `{PACK_MARK} {facet}`"
    ))
}

/// Starts the doc comment line in which a test names the facets it compares
/// with the pack for every row, separated by commas.
pub const PACK_MARK: &str = "Compares with the pack:";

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
    if !entry.evidence.contains("1_21_11") {
        return Err("needs `evidence` naming committed frames of Java Edition 1.21.11".to_owned());
    }
    match files.is_tracked(root, &entry.evidence) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("names `{}`, not tracked by git", entry.evidence)),
        Err(problem) => Err(problem.unwrap_or_else(|| "cannot be checked without git".to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TESTS: &str = "\
        #[test]\n\
        fn unmarked() {}\n\
        \n\
        /// Every compiled value is the pack's.\n\
        /// Compares with the pack: type_family, collision_box.\n\
        #[test]\n\
        fn compiled_values_are_the_packs() {}\n";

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
            &mut Ungiven::of(&["minecraft:oak_double_slab"]),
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
        for item in ["minecraft:oak_double_slab", "minecraft:water"] {
            assert!(items.contains(item), "{item}");
        }
        for (item, way) in [
            ("minecraft:stone", "/give knows it"),
            ("minecraft:element_0", "its block drops it"),
            ("minecraft:npc_spawn_egg", "picking an NPC gives it"),
            ("minecraft:written_book", "signing makes it"),
        ] {
            assert!(!items.contains(item), "{item}: {way}");
        }
    }

    #[test]
    fn ungiven_covers_the_item_and_its_sub_rows_and_no_other_domain() {
        let slab = Row::new("minecraft:oak_double_slab", "blocks");
        let entry = || done(NoRecording::Ungiven);
        let placer = Row::child(&slab, "block_placer");
        assert_eq!(one(Domain::Items, placer, entry()), "");
        assert_eq!(one(Domain::Items, slab.clone(), entry()), "");
        assert!(one(Domain::Blocks, slab, entry()).contains("is for items"));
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
            let problem = one(
                Domain::Items,
                Row::new("minecraft:oak_double_slab", "b"),
                entry,
            );
            assert!(problem.contains("belongs on a `done` row"), "{problem}");
        }
    }

    #[test]
    fn java_rows_need_committed_frames_of_java_edition() {
        let java = || Row::new("java/overworld/carver/cave", "java");
        let with = |evidence: &str| Entry {
            evidence: evidence.to_owned(),
            ..done(NoRecording::JavaEdition)
        };
        let frames = "crates/unastar/tests/fixtures/java_1_21_11_seed_12345.json";
        assert_eq!(one(Domain::Worldgen, java(), with(frames)), "");
        for evidence in [
            "",
            "none",
            "crates/unastar-data/data/measured/fuel_burn_ticks.json",
        ] {
            let problem = one(Domain::Worldgen, java(), with(evidence));
            assert!(problem.contains("frames of Java Edition"), "{problem}");
        }
        let problem = one(Domain::Worldgen, java(), with("absent_1_21_11.json"));
        assert!(problem.contains("not tracked"), "{problem}");
        let bedrock = Row::new("bedrock/overworld/carver/cave", "bedrock");
        assert!(one(Domain::Worldgen, bedrock, with(frames)).contains("`java/` rows"));
    }

    #[test]
    fn pack_data_needs_the_marked_test_and_one_recorded_row() {
        let root = std::env::temp_dir().join(format!("parity-pack-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.rs"), TESTS).unwrap();
        let cow = Row::new("minecraft:cow", "passive");
        let pig = Row::new("minecraft:pig", "passive");
        let problems = |facet: &str, test: &str, pig_is: Status| {
            let entry = Entry {
                tests: vec![format!("a.rs::{test}")],
                ..done(NoRecording::PackData)
            };
            let other = Entry {
                status: pig_is,
                ..Entry::missing()
            };
            let rows = vec![
                (Row::child(&cow, facet), entry),
                (Row::child(&pig, facet), other),
            ];
            check(Domain::Entities, rows, &root).join("\n")
        };
        let marked = "compiled_values_are_the_packs";
        assert_eq!(problems("type_family", marked, Status::Verified), "");
        assert_eq!(problems("collision_box", marked, Status::Verified), "");
        for (facet, test, pig_is, expected) in [
            ("type_family", "unmarked", Status::Verified, "needs a test"),
            ("type", marked, Status::Verified, "needs a test"),
            ("type_family", marked, Status::Done, "needs one `verified`"),
            ("behavior.panic", marked, Status::Verified, "plain values"),
        ] {
            let found = problems(facet, test, pig_is);
            assert!(found.contains(expected), "{facet} {test}: {found}");
        }
        let _ = std::fs::remove_dir_all(root);
        assert!(one(Domain::Entities, cow, done(NoRecording::PackData)).contains("sub-rows"));
    }

    #[test]
    fn a_limit_as_reason_needs_the_limit() {
        let row = || Row::new("LoginPacket", "inbound");
        let entry = done(NoRecording::OurLimit);
        assert!(one(Domain::Protocol, row(), entry.clone()).contains("needs `limits`"));
        let named = Entry {
            limits: vec!["a batch over 3 MiB is refused".to_owned()],
            ..entry
        };
        assert_eq!(one(Domain::Protocol, row(), named), "");
    }
}
