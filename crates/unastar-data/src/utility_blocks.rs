//! Rules of composters and banners that no pack file ships
//! (`data/measured/utility_blocks.json`; its `source` says which values are
//! captured and which are public reference), and what note blocks play
//! (`data/measured/note_blocks.json`, measured on every block).

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Table {
    #[serde(rename = "source")]
    _source: HashMap<String, String>,
    /// Chance in percent to items.
    composter: HashMap<u32, Vec<String>>,
    banner: Banner,
}

/// What a note block plays by the block under it and by the one on it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteBlocks {
    /// Instruments to blocks.
    under: HashMap<u8, Vec<String>>,
    /// Blocks on top; `None` keeps the note block silent.
    above: HashMap<String, Option<Head>>,
    /// Blocks no note block could be put on.
    #[serde(rename = "not_measured")]
    _not_measured: Vec<String>,
}

/// What a note block under a mob head plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Head {
    /// The type of the block event.
    pub instrument: u8,
    /// The low byte of the sound's data, whatever the note.
    pub sound: u8,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Banner {
    max_patterns: usize,
    patterns: HashMap<String, Option<String>>,
    dyes: HashMap<String, u8>,
}

static TABLE: LazyLock<Table> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../data/measured/utility_blocks.json"))
        .expect("embedded utility block rules decode")
});

static NOTE_BLOCKS: LazyLock<NoteBlocks> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../data/measured/note_blocks.json"))
        .expect("embedded note block instruments decode")
});

static INSTRUMENTS: LazyLock<HashMap<&'static str, u8>> = LazyLock::new(|| {
    NOTE_BLOCKS
        .under
        .iter()
        .flat_map(|(&instrument, blocks)| {
            blocks.iter().map(move |block| (block.as_str(), instrument))
        })
        .collect()
});

static CHANCES: LazyLock<HashMap<&'static str, u32>> = LazyLock::new(|| {
    TABLE
        .composter
        .iter()
        .flat_map(|(chance, items)| items.iter().map(|item| (item.as_str(), *chance)))
        .collect()
});

/// The percent chance that `item` raises a composter, for items whose
/// document has no `minecraft:compostable` component.
pub fn composting_chance(item: &str) -> Option<u32> {
    CHANCES.get(item).copied()
}

/// The instrument a note block plays on the block `identifier`; 0 (the harp) on
/// one that was not measured.
pub fn instrument(identifier: &str) -> u8 {
    INSTRUMENTS.get(identifier).copied().unwrap_or(0)
}

/// What a note block plays under the block `identifier` instead, if that is a
/// mob head with a sound of its own.
pub fn head(identifier: &str) -> Option<Head> {
    NOTE_BLOCKS.above.get(identifier).copied().flatten()
}

/// Most patterns a banner carries.
pub fn max_banner_patterns() -> usize {
    TABLE.banner.max_patterns
}

/// The banner pattern item the loom needs for `pattern` (`Some(None)`: none);
/// `None` for an unknown pattern.
pub fn pattern_item(pattern: &str) -> Option<Option<&'static str>> {
    TABLE.banner.patterns.get(pattern).map(Option::as_deref)
}

/// The banner colour number of a dye.
pub fn dye_colour(item: &str) -> Option<u8> {
    TABLE.banner.dyes.get(item).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_named_item_and_block_exists_once() {
        let listed: usize = TABLE.composter.values().map(Vec::len).sum();
        assert_eq!(listed, CHANCES.len(), "an item has one chance");
        let pattern_items = TABLE.banner.patterns.values().flatten();
        for item in TABLE
            .composter
            .values()
            .flatten()
            .chain(pattern_items)
            .chain(TABLE.banner.dyes.keys())
        {
            assert!(crate::items::get(item).is_some(), "{item}");
        }
        assert!(TABLE.composter.keys().all(|c| (1..=100).contains(c)));
        let colours: std::collections::HashSet<_> = TABLE.banner.dyes.values().collect();
        assert_eq!(colours.len(), 16);
    }

    /// Every block of the palette is measured once, or listed as not measured.
    #[test]
    fn note_blocks_know_every_block() {
        let table = &*NOTE_BLOCKS;
        let listed: usize = table.under.values().map(Vec::len).sum();
        assert_eq!(listed, INSTRUMENTS.len(), "a block has one instrument");
        for block in &crate::blocks::ALL_BLOCKS {
            let (name, open) = (block.identifier, &table._not_measured);
            let measured = INSTRUMENTS.contains_key(name);
            assert_ne!(measured, open.iter().any(|open| open == name), "{name}");
        }
        for block in INSTRUMENTS
            .keys()
            .copied()
            .chain(table.above.keys().map(String::as_str))
        {
            assert!(crate::blocks::get(block).is_some(), "{block}");
        }
    }

    /// The instruments by the numbers BDS gives them, one block of each.
    #[test]
    fn note_blocks_play_what_bds_plays() {
        for (block, instrument) in [
            ("dirt", 0),
            ("stone", 1),
            ("sand", 2),
            ("glass", 3),
            ("oak_planks", 4),
            ("clay", 5),
            ("gold_block", 6),
            ("white_wool", 7),
            ("packed_ice", 8),
            ("bone_block", 9),
            ("iron_block", 10),
            ("soul_sand", 11),
            ("pumpkin", 12),
            ("emerald_block", 13),
            ("hay_block", 14),
            ("glowstone", 15),
            ("copper_block", 16),
            ("exposed_copper", 17),
            ("weathered_copper", 18),
            ("oxidized_copper", 19),
        ] {
            assert_eq!(
                super::instrument(&format!("minecraft:{block}")),
                instrument,
                "{block}"
            );
        }
        let instrument = |block: &str| head(block).map(|head| head.instrument);
        assert_eq!(instrument("minecraft:zombie_head"), Some(20));
        assert_eq!(instrument("minecraft:piglin_head"), Some(25));
        assert_eq!(instrument("minecraft:player_head"), None);
        assert_eq!(instrument("minecraft:stone"), None);
    }
}
