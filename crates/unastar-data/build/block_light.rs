//! What every canonical block state does to light, from the native per-state
//! measurements: one byte per state, emission in the high four bits and
//! dampening in the low four.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

pub fn write(native: &Path, out: &Path) {
    let path = native.join("block_state_data.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let states: BTreeMap<u32, Value> =
        serde_json::from_slice(&data).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut table = Vec::with_capacity(states.len());
    for (index, (state, measured)) in states.iter().enumerate() {
        assert_eq!(
            *state as usize, index,
            "native block states are not contiguous"
        );
        let level = |field: &str| {
            measured[field]
                .as_u64()
                .and_then(|level| u8::try_from(level).ok())
                .filter(|level| *level <= 15)
                .unwrap_or_else(|| panic!("block state {state}: {field} is not a light level"))
        };
        table.push(level("lightEmission") << 4 | level("lightDamping"));
    }
    std::fs::write(out.join("block_light.bin"), table).expect("block light table");
}
