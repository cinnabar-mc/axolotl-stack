//! What blocks look like on a map: `map_colors.json` with a colour, a tint or
//! the two colours of a log per block, and the tints of every biome.
//!
//! - `mapColor` of the native block table. A native colour of a block in
//!   `map_tints.json` is what the biome's colour goes on, not what a map shows,
//!   so the tint replaces it.
//! - A log's two colours depend on its axis, so the native table has neither.
//!
//! The colours of data-driven blocks the native table calls transparent, and
//! those of biomes, are read from the packs at startup (`src/map_colors.rs`).

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

fn read(path: &Path) -> Vec<u8> {
    println!("cargo:rerun-if-changed={}", path.display());
    std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&read(path)).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The digits of `#RRGGBB`, `#RRGGBBAA` or `#AARRGGBB`.
fn digits<'a>(value: &'a Value, what: &str) -> &'a str {
    value
        .as_str()
        .and_then(|text| text.strip_prefix('#'))
        .filter(|digits| matches!(digits.len(), 6 | 8) && digits.is_ascii())
        .unwrap_or_else(|| panic!("{what}: {value} is not a colour"))
}

fn rgb(digits: &str, what: &str) -> u32 {
    u32::from_str_radix(digits, 16).unwrap_or_else(|_| panic!("{what}: #{digits} is not a colour"))
}

/// An opaque native `mapColor` (`#RRGGBBAA`); `None` for a transparent one.
fn native_color(name: &str, block: &Value) -> Option<u32> {
    let color = digits(&block["mapColor"], name);
    match &color[6..] {
        "ff" => Some(rgb(&color[..6], name)),
        "00" => None,
        alpha => panic!("{name}: a map colour with alpha {alpha}"),
    }
}

/// The end and bark colours of a log without a colour of its own.
fn log_colors(name: &str, colors: &BTreeMap<String, u32>) -> Option<[u32; 2]> {
    let stem = name.strip_suffix("_log")?;
    let of = |block: String| {
        *colors
            .get(&block)
            .unwrap_or_else(|| panic!("{name}: {block} has no map colour"))
    };
    let planks = format!("{}_planks", stem.replace("stripped_", ""));
    Some([of(planks), of(format!("{stem}_wood"))])
}

fn blocks(native: &Path, tints: &Path) -> Value {
    let table: BTreeMap<String, Value> =
        serde_json::from_value(read_json(&native.join("block_properties_table.json")))
            .expect("native block properties");
    let mut colors: BTreeMap<String, u32> = table
        .iter()
        .filter_map(|(name, block)| Some((name.clone(), native_color(name, block)?)))
        .collect();
    let tints: BTreeMap<String, Vec<String>> =
        serde_json::from_value(read_json(tints)["tints"].take()).expect("map tints");
    colors.retain(|name, _| !tints.values().flatten().any(|tinted| tinted == name));
    let mut rows: BTreeMap<String, Value> = colors
        .iter()
        .map(|(name, color)| (name.clone(), json!({ "color": color })))
        .collect();
    let mut add = |name: &str, row: Value| {
        assert!(table.contains_key(name), "{name} is not a native block");
        assert!(
            rows.insert(name.to_owned(), row).is_none(),
            "{name} has two map colours"
        );
    };
    for name in table.keys().filter(|name| !colors.contains_key(*name)) {
        if let Some(pillar) = log_colors(name, &colors) {
            add(name, json!({ "pillar": pillar }));
        }
    }
    for (tint, names) in &tints {
        for name in names {
            add(name, json!({ "tint": tint }));
        }
    }
    json!(rows)
}

pub fn write(native: &Path, tints: &Path, out: &Path) {
    let table = json!({
        "blocks": blocks(native, tints),
    });
    std::fs::write(
        out.join("map_colors.json"),
        serde_json::to_vec(&table).expect("map colours serialize"),
    )
    .expect("map colour table");
}
