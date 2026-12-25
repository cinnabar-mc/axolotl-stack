//! What a loom weaves: one more pattern, in a dye's colour, on a banner
//! (BDS 1.26.51, `testdata/bds-stations.jsonl`).

use zuri_nbt::{NBTTag, tag};

use crate::item::ItemStack;
use crate::item::enchant::{item_tag, try_with_item_tag};
use unastar_data::utility_blocks::{dye_colour, max_banner_patterns, pattern_item};

/// One of `banner` with `pattern` in the colour of `dye` on top; `None` when
/// the stacks are no banner and dye, the pattern is unknown or needs another
/// item than `material`, or the banner is full.
pub fn weave(
    banner: &ItemStack,
    dye: &ItemStack,
    material: &ItemStack,
    pattern: &str,
) -> Option<ItemStack> {
    if banner.item_id() != "minecraft:banner" {
        return None;
    }
    let colour = dye_colour(dye.item_id())?;
    if pattern_item(pattern)?.is_some_and(|item| item != material.item_id()) {
        return None;
    }
    let mut design = item_tag(banner).unwrap_or_default();
    let mut patterns = match design.0.remove("Patterns") {
        Some(NBTTag::List(patterns)) => patterns.0,
        _ => Vec::new(),
    };
    if patterns.len() >= max_banner_patterns() {
        return None;
    }
    let woven = [
        ("Color", NBTTag::Int(tag::Int(i32::from(colour)))),
        ("Pattern", NBTTag::String(tag::String(pattern.to_owned()))),
    ];
    patterns.push(NBTTag::Compound(tag::Compound(
        woven
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )));
    design
        .0
        .insert("Patterns".to_owned(), NBTTag::List(tag::List(patterns)));
    design
        .0
        .entry("Type".to_owned())
        .or_insert(NBTTag::Int(tag::Int(0)));
    try_with_item_tag(&banner.clone().with_count(1), &design).ok()
}
