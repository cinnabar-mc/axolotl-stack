//! The vanilla economy trade tables, embedded as canonical JSON keyed by the
//! path `minecraft:economy_trade_table` names them by.

use std::collections::BTreeMap;
use std::path::Path;

use unastar_packs::packs::{Family, PackStack};

/// The tables of today's villagers. The older ones beside them, of
/// `minecraft:trade_table`, are not read.
const ECONOMY: &str = "economy_trades/";

pub fn write(pack: &Path, out: &Path) {
    let stack = PackStack::single_pack("bedrock-samples", pack);
    println!("cargo:rerun-if-changed={}", pack.join("trading").display());
    for input in stack.inputs(Family::Trading) {
        println!("cargo:rerun-if-changed={}", input.display());
    }
    let tables: BTreeMap<String, serde_json::Value> = stack
        .files(Family::Trading)
        .expect("reading vanilla trade tables")
        .into_iter()
        .filter(|file| file.entry.starts_with(ECONOMY))
        .map(|file| {
            let name = format!("{}/{}", Family::Trading.path(), file.entry);
            let table = unastar_packs::json::parse(&file.origin, &file.bytes)
                .unwrap_or_else(|e| panic!("{e}"));
            unastar_rules::trade::decode_table(&name, &table).unwrap_or_else(|e| panic!("{e}"));
            (name, table)
        })
        .collect();
    assert!(!tables.is_empty(), "vanilla trade tables are empty");
    std::fs::write(
        out.join("trades.json"),
        serde_json::to_vec(&tables).expect("trade tables serialize"),
    )
    .expect("writing canonical embedded trade tables");
}
