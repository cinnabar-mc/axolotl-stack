//! What fire and rain do to every canonical block state, from the native
//! measurements: three bytes per state (the odds of catching fire, the odds of
//! burning away, whether lava sets it alight), and the names of the blocks
//! that keep rain off what is below them.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

fn read(path: &Path) -> Vec<u8> {
    println!("cargo:rerun-if-changed={}", path.display());
    std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

pub fn write(native: &Path, out: &Path) {
    let states: BTreeMap<u32, Value> =
        serde_json::from_slice(&read(&native.join("block_state_data.json")))
            .expect("native block states");
    let mut table = Vec::with_capacity(states.len() * 3);
    for (index, (state, measured)) in states.iter().enumerate() {
        assert_eq!(
            *state as usize, index,
            "native block states are not contiguous"
        );
        let odds = |field: &str| {
            measured[field]
                .as_u64()
                .and_then(|odds| u8::try_from(odds).ok())
                .unwrap_or_else(|| panic!("block state {state}: {field} is not a byte"))
        };
        let lava = measured["lavaFlammable"]
            .as_bool()
            .unwrap_or_else(|| panic!("block state {state}: lavaFlammable is not a flag"));
        table.extend([odds("flameOdds"), odds("burnOdds"), u8::from(lava)]);
    }
    std::fs::write(out.join("block_fire.bin"), table).expect("block fire table");

    let blocks: BTreeMap<String, Value> =
        serde_json::from_slice(&read(&native.join("block_properties_table.json")))
            .expect("native block properties");
    let covers: Vec<&str> = blocks
        .iter()
        .filter(|(name, block)| {
            block["material"]["blocksPrecipitation"]
                .as_bool()
                .unwrap_or_else(|| panic!("{name}: blocksPrecipitation is not a flag"))
        })
        .map(|(name, _)| name.as_str())
        .collect();
    std::fs::write(out.join("rain_covers.txt"), covers.join("\n")).expect("rain cover names");
}
