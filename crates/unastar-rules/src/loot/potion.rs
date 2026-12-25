//! Potion type names in loot tables.

include!(concat!(env!("OUT_DIR"), "/potion_types.rs"));

/// The data value of a potion type (`strong_healing`, with or without
/// `minecraft:`), as potion items carry it.
pub(super) fn id(name: &str) -> Option<i16> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    POTION_TYPES
        .binary_search_by(|(known, _)| (*known).cmp(name))
        .ok()
        .map(|index| POTION_TYPES[index].1)
}
