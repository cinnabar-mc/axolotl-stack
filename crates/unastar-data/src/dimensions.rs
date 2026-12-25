//! What the vanilla dimensions do differently.
//!
//! The packs ship no file for them. `data/measured/dimensions.json` holds what
//! BDS 1.26.51 was measured to do and, under `unmeasured`, which values stand
//! in for ones nobody has measured.

use std::sync::LazyLock;

use serde::Deserialize;

/// What becomes of water.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaterRule {
    /// It is placed and flows.
    Places,
    /// A bucket's water is gone at once, ice leaves none and wet sponges dry.
    /// Water a command sets stays all the same.
    Evaporates,
}

/// How lava flows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LavaRule {
    /// Game ticks from its wake to its tick.
    pub delay: u64,
    /// How much shallower it is a block further on.
    pub step: u8,
}

/// Whether fire goes out over blocks that do not feed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FireRule {
    BurnsOut,
    BurnsOn,
}

/// What a click on a bed does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BedRule {
    Sleep,
    Explode,
}

/// What a click on a charged respawn anchor does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorRule {
    SetSpawn,
    Explode,
}

/// The facts of one dimension.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DimensionFacts {
    /// The lowest height a block can be at, and the first above the highest.
    pub build: [i32; 2],
    /// Whether there is a sky: its light, day and night, rain and lightning.
    pub sky: bool,
    /// How bright it is without any light, 0 to 1.
    pub ambient_light: f32,
    /// The most block light a monster that needs the dark spawns in.
    pub monster_block_light: u8,
    pub water: WaterRule,
    pub lava: LavaRule,
    pub fire: FireRule,
    pub beds: BedRule,
    pub anchors: AnchorRule,
}

/// The facts of the vanilla dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dimensions {
    pub overworld: DimensionFacts,
    pub nether: DimensionFacts,
    pub the_end: DimensionFacts,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(rename = "source")]
    _source: serde::de::IgnoredAny,
    #[serde(rename = "unmeasured")]
    _unmeasured: Vec<String>,
    dimensions: Dimensions,
}

/// Reads a table of the form of `data/measured/dimensions.json`. A field
/// nobody knows, or one that is missing, is an error.
pub fn decode(json: &str) -> Result<Dimensions, serde_json::Error> {
    serde_json::from_str::<File>(json).map(|file| file.dimensions)
}

/// The measured facts.
pub fn vanilla() -> &'static Dimensions {
    static FACTS: LazyLock<Dimensions> =
        LazyLock::new(|| decode(TABLE).expect("the embedded dimension table decodes"));
    &FACTS
}

const TABLE: &str = include_str!("../data/measured/dimensions.json");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_nobody_knows_and_one_that_is_missing_are_errors() {
        assert!(decode(TABLE).is_ok());
        for (from, to) in [
            ("\"beds\": \"sleep\"", "\"beds\": \"nap\""),
            ("\"beds\": \"sleep\",", ""),
            ("\"beds\": \"sleep\"", "\"beds\": \"sleep\", \"bed\": 1"),
            ("\"the_end\"", "\"the_void\""),
        ] {
            let changed = TABLE.replacen(from, to, 1);
            assert_ne!(changed, TABLE, "{from}");
            assert!(decode(&changed).is_err(), "{from} -> {to}");
        }
    }
}
