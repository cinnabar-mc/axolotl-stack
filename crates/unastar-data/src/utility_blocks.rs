//! Rules of composters, note blocks and banners that no pack file ships
//! (`data/measured/utility_blocks.json`; its `source` says which values are
//! captured and which are public reference).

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
    note_block: Vec<Instrument>,
    banner: Banner,
}

/// The blocks a note block plays `instrument` on: any condition is enough.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Instrument {
    instrument: u8,
    #[serde(default)]
    blocks: Vec<String>,
    #[serde(default)]
    suffixes: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    material: Option<u8>,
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

/// The instrument a note block plays on the block `identifier` with native
/// `material` and the tags `has_tag` accepts; 0 (the harp) without a rule.
pub fn instrument(identifier: &str, material: u8, has_tag: impl Fn(&str) -> bool) -> u8 {
    TABLE
        .note_block
        .iter()
        .find(|rule| {
            rule.blocks.iter().any(|block| block == identifier)
                || rule.suffixes.iter().any(|end| identifier.ends_with(end))
                || rule.material == Some(material)
                || rule.tags.iter().any(|tag| has_tag(tag))
        })
        .map_or(0, |rule| rule.instrument)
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
        for block in TABLE.note_block.iter().flat_map(|rule| &rule.blocks) {
            assert!(crate::blocks::get(block).is_some(), "{block}");
        }
        assert!(TABLE.composter.keys().all(|c| (1..=100).contains(c)));
        let colours: std::collections::HashSet<_> = TABLE.banner.dyes.values().collect();
        assert_eq!(colours.len(), 16);
    }
}
