//! How each canonical block state burns, and which blocks keep rain off what
//! is below them.
//!
//! Both are native BDS 1.26.51 measurements (protocolgen's
//! `block_state_data.json` and `block_properties_table.json`, embedded by
//! `build/block_fire.rs`). The packs only say how the blocks they define
//! burn (`minecraft:flammable`); the test compares those with the table.

use crate::added::Rain;
use std::sync::LazyLock;

use crate::blocks::{ALL_BLOCKS, get};

/// Three bytes per canonical state: catch odds, burn odds, lava flag.
static TABLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/block_fire.bin"));

/// The blocks rain does not pass, one name per line.
const COVERS: &str = include_str!(concat!(env!("OUT_DIR"), "/rain_covers.txt"));

/// How a block state burns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Flammability {
    /// How readily fire spreads into the air beside it; 0 for a block that
    /// does not catch fire.
    pub catch: u8,
    /// How readily fire beside it burns it away; 0 for a block fire leaves.
    pub burn: u8,
    /// Whether lava sets fire to it.
    pub lava: bool,
}

/// How canonical state `state` burns (not at all for an unknown id).
#[inline]
pub fn of(state: u32) -> Flammability {
    let start = state as usize * 3;
    TABLE
        .get(start..start + 3)
        .map(|row| Flammability {
            catch: row[0],
            burn: row[1],
            lava: row[2] != 0,
        })
        .or_else(|| Some(crate::added::of(state)?.facts(state).flammability))
        .unwrap_or_default()
}

static COVERED: LazyLock<Vec<bool>> = LazyLock::new(|| {
    let states: u32 = ALL_BLOCKS.iter().map(|block| block.state_id_count).sum();
    let mut covers = vec![false; states as usize];
    for name in COVERS.lines() {
        let block = get(name).expect("a native block is in the native palette");
        covers[block.min_state_id as usize..=block.max_state_id as usize].fill(true);
    }
    covers
});

/// Whether rain and snow stop at a block of canonical state `state`.
#[inline]
pub fn stops_rain(state: u32) -> bool {
    COVERED.get(state as usize).copied().unwrap_or_else(|| {
        crate::added::of(state).is_some_and(|added| {
            let facts = added.facts(state);
            match facts.rain {
                Rain::ByShape => !facts.collision.is_empty(),
                Rain::Stops { .. } => true,
                Rain::Passes => false,
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every block the behaviour pack gives a `minecraft:flammable` burns in
    /// the measured table as the pack says.
    #[test]
    fn the_measured_odds_are_the_packs_where_the_packs_have_any() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/data/vanilla_bp/behavior_pack/blocks"
        );
        let mut compared = 0;
        for file in std::fs::read_dir(dir).expect("vanilla block definitions") {
            let text = std::fs::read_to_string(file.expect("directory entry").path()).unwrap();
            let json: serde_json::Value =
                serde_json::from_str(text.trim_start_matches('\u{feff}')).expect("block JSON");
            let block = &json["minecraft:block"];
            let flammable = &block["components"]["minecraft:flammable"];
            if flammable.is_null() {
                continue;
            }
            let name = block["description"]["identifier"].as_str().unwrap();
            let odds = of(get(name).expect(name).default_state_id);
            assert_eq!(
                u64::from(odds.catch),
                flammable["catch_chance_modifier"].as_u64().unwrap(),
                "{name}"
            );
            assert_eq!(
                u64::from(odds.burn),
                flammable["destroy_chance_modifier"].as_u64().unwrap(),
                "{name}"
            );
            assert_eq!(odds.lava, flammable["lava_flammable"] == "always", "{name}");
            compared += 1;
        }
        assert!(compared > 40, "only {compared} flammable pack blocks");
    }

    #[test]
    fn rain_falls_through_plants_and_carpets_but_not_through_glass() {
        let stops = |name: &str| stops_rain(get(name).expect(name).default_state_id);
        for cover in ["glass", "oak_leaves", "stone", "water", "oak_slab"] {
            assert!(stops(&format!("minecraft:{cover}")), "{cover}");
        }
        for open in ["air", "short_grass", "snow_layer", "white_carpet", "fire"] {
            assert!(!stops(&format!("minecraft:{open}")), "{open}");
        }
        assert!(!stops_rain(u32::MAX));
    }
}
