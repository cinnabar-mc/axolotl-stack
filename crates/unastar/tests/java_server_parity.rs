//! The Java-style generator against chunks of the official Java Edition 1.21.11 server, block
//! by block and row by row of `docs/parity/worldgen.toml`.
//!
//! The tables `fixtures/java_1_21_11_server_*` come from `tools/java-worldgen` (see its README). Each
//! chunk names the rows it is evidence for: the biomes in it, and the surface rules, carvers,
//! features and structures that wrote blocks into it. Every row has its own limit, which is
//! zero unless [`DIFFERENT`] names the row, so a failure says which rule went wrong and where.
//!
//! Generating needs the structure templates of the server jar (`UNASTAR_JAVA_SERVER_JAR`), and
//! is slow without optimisation:
//! `cargo test --release -p unastar --features java-worldgen --test java_server_parity`.
//! With `worldgen-coverage` too, the test also checks that the named rows did write there.

#![cfg(feature = "java-worldgen")]

mod java_server;

use std::collections::BTreeMap;
use std::path::PathBuf;

use java_server::{Starts, Table, compare, compare_starts, load};

/// Rows whose chunks differ from Java's, with the most blocks that may.
const DIFFERENT: &[(&str, usize)] = &[];

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[derive(Default)]
struct Evidence {
    chunks: usize,
    differing: usize,
    examples: Vec<String>,
}

/// The coverage counters are the process's: one table at a time.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn check(name: &str) {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let table: Table = load(&fixture(name));
    let mut rows: BTreeMap<&str, Evidence> = BTreeMap::new();
    for world in &table.worlds {
        let columns: BTreeMap<[i32; 2], _> = world
            .sites
            .iter()
            .flat_map(|site| &site.chunks)
            .map(|column| (column.pos, column))
            .collect();
        for outcome in compare(&table, world) {
            for row in &columns[&outcome.pos].rows {
                let evidence = rows.entry(row).or_default();
                evidence.chunks += 1;
                evidence.differing += outcome.blocks + outcome.biomes;
                if outcome.blocks + outcome.biomes > 0 && evidence.examples.len() < 5 {
                    evidence.examples.push(format!(
                        "seed {} chunk {:?}: {} blocks and {} biome cells, {:?}",
                        world.seed,
                        outcome.pos,
                        outcome.blocks,
                        outcome.biomes,
                        outcome.examples.first()
                    ));
                }
                #[cfg(feature = "worldgen-coverage")]
                assert!(
                    wrote(row, &outcome.entries),
                    "{row} wrote nothing in {:?} of seed {}",
                    outcome.pos,
                    world.seed
                );
            }
        }
    }
    assert!(!rows.is_empty(), "{name} proves no row");
    let mut failures = Vec::new();
    for (row, evidence) in &rows {
        println!("{row}: {} chunks, {}", evidence.chunks, evidence.differing);
        let limit = DIFFERENT.iter().find(|(r, _)| r == row).map_or(0, |r| r.1);
        if evidence.differing > limit {
            let (differing, examples) = (evidence.differing, evidence.examples.join("\n    "));
            failures.push(format!(
                "{row}: {differing} differ, {limit} may:\n    {examples}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Whether the generator entry of the row wrote into the chunk. Biomes write nothing.
#[cfg(feature = "worldgen-coverage")]
fn wrote(row: &str, entries: &std::collections::BTreeSet<String>) -> bool {
    let mut parts = row.split('/').skip(1);
    let (kind, name) = (parts.next().unwrap(), parts.next().unwrap());
    let entry = match kind {
        "biome" => return true,
        "feature" => format!("placed_feature minecraft:{name}"),
        "surface_rule" => {
            let index = name.split('-').next().unwrap();
            let mark = format!("#{index} ");
            return entries
                .iter()
                .any(|e| e.starts_with("surface_rule") && e.contains(&mark));
        }
        kind => format!("{kind} minecraft:{name}"),
    };
    entries.contains(&entry)
}

#[test]
fn biomes_are_where_java_has_them() {
    check("java_1_21_11_server_biomes.json.gz");
}

/// Undecorated worlds: noise, water levels, ore veins, surface rules and carvers.
#[test]
fn surface_and_carvers_write_javas_blocks() {
    check("java_1_21_11_server_surface.json.gz");
}

#[test]
fn features_write_javas_blocks() {
    check("java_1_21_11_server_features.json.gz");
}

#[test]
fn structures_write_javas_blocks() {
    check("java_1_21_11_server_structures.json.gz");
}

/// Which chunks start a structure and which do not, and the box of every piece.
#[test]
fn structures_start_where_java_starts_them() {
    let table: Starts = load(&fixture("java_1_21_11_server_starts.json.gz"));
    assert_eq!(table.version, unastar_noise::java_blocks::JAVA_VERSION);
    let mut failures = Vec::new();
    for world in &table.worlds {
        for (structure, lines) in compare_starts(world) {
            let row = format!("{}/structure/{structure}", world.dimension);
            if DIFFERENT.iter().all(|(r, _)| *r != row) {
                let lines = &lines[..lines.len().min(5)];
                failures.push(format!("{row}, seed {}: {lines:#?}", world.seed));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
