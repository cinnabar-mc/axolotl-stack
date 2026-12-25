//! What items besides dyes do to a firework star in the crafting grid
//! (`data/measured/fireworks.json`: public reference, not measured).

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StarItems {
    #[serde(rename = "source")]
    _source: HashMap<String, String>,
    /// Makes the star twinkle.
    pub flicker: String,
    /// Gives it a trail.
    pub trail: String,
    /// Shape number (`FireworkType`) to the items that give it.
    pub shapes: HashMap<u8, Vec<String>>,
}

static TABLE: LazyLock<StarItems> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../data/measured/fireworks.json"))
        .expect("embedded firework items decode")
});

pub fn star_items() -> &'static StarItems {
    &TABLE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_named_item_exists_and_does_one_thing() {
        let items = star_items();
        let named: Vec<&String> = [&items.flicker, &items.trail]
            .into_iter()
            .chain(items.shapes.values().flatten())
            .collect();
        for item in &named {
            assert!(crate::items::get(item).is_some(), "{item}");
        }
        let distinct: std::collections::HashSet<_> = named.iter().collect();
        assert_eq!(distinct.len(), named.len());
    }
}
