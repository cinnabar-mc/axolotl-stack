//! What a block looks like on a map, and the colours biomes give to grass,
//! leaves and water there.
//!
//! Built by `build/map_colors.rs` from the native block and biome tables and
//! the vanilla packs; `data/overrides/map_tints.json` says which blocks take a
//! biome's colour.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::blocks::{ALL_BLOCKS, BlockData, StateValue};

/// A colour, `0xRRGGBB`.
pub type Rgb = u32;

/// A colour that depends on the biome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tint {
    Grass,
    Foliage,
    Birch,
    Evergreen,
    Water,
}

/// What a block state shows on a map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Paint {
    /// Nothing: the map shows what is below.
    #[default]
    Clear,
    Color(Rgb),
    Tint(Tint),
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Row {
    Color(Rgb),
    Tint(Tint),
    /// The colours of a log's ends and of its bark.
    Pillar([Rgb; 2]),
}

/// The colours of one biome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BiomeTints {
    grass: Rgb,
    foliage: Rgb,
    birch: Rgb,
    evergreen: Rgb,
    water: Rgb,
}

impl BiomeTints {
    pub fn of(&self, tint: Tint) -> Rgb {
        match tint {
            Tint::Grass => self.grass,
            Tint::Foliage => self.foliage,
            Tint::Birch => self.birch,
            Tint::Evergreen => self.evergreen,
            Tint::Water => self.water,
        }
    }
}

#[derive(Deserialize)]
struct Table {
    blocks: HashMap<String, Row>,
    biomes: HashMap<u32, BiomeTints>,
}

struct Compiled {
    /// By canonical block state.
    states: Vec<Paint>,
    biomes: HashMap<u32, BiomeTints>,
}

fn paint(block: &BlockData, row: Row, state: u32) -> Paint {
    match row {
        Row::Color(color) => Paint::Color(color),
        Row::Tint(tint) => Paint::Tint(tint),
        Row::Pillar([end, bark]) => {
            let upright = block.state_value(state, "pillar_axis") == Some(StateValue::Str("y"));
            Paint::Color(if upright { end } else { bark })
        }
    }
}

static COMPILED: LazyLock<Compiled> = LazyLock::new(|| {
    let table: Table =
        serde_json::from_slice(include_bytes!(concat!(env!("OUT_DIR"), "/map_colors.json")))
            .expect("embedded map colours decode");
    let last = ALL_BLOCKS.iter().map(|block| block.max_state_id).max();
    let mut states = vec![Paint::Clear; last.map_or(0, |last| last as usize + 1)];
    for block in &ALL_BLOCKS {
        if let Some(row) = table.blocks.get(block.identifier) {
            for state in block.min_state_id..=block.max_state_id {
                states[state as usize] = paint(block, *row, state);
            }
        }
    }
    Compiled {
        states,
        biomes: table.biomes,
    }
});

/// What canonical block state `state` shows.
#[inline]
pub fn of(state: u32) -> Paint {
    COMPILED
        .states
        .get(state as usize)
        .copied()
        .or_else(|| Some(crate::added::of(state)?.facts(state).paint))
        .unwrap_or_default()
}

/// The colours of the biome with the native `id`; `None` for a custom one.
pub fn biome(id: u32) -> Option<&'static BiomeTints> {
    COMPILED.biomes.get(&id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::get;

    fn shown(name: &str) -> Paint {
        of(get(name).expect(name).default_state_id)
    }

    /// The colours of `name` in the biome `biome`, by its pack identifier.
    fn tint(biome: &str, tint: Tint) -> Rgb {
        let id = crate::biomes::get(biome).expect(biome).id;
        super::biome(id)
            .expect("every native biome has tints")
            .of(tint)
    }

    #[test]
    fn every_block_a_map_should_show_has_a_colour() {
        assert_eq!(shown("minecraft:stone"), Paint::Color(0x707070));
        // Data-driven: the native table leaves it out, the pack has it.
        assert_eq!(shown("minecraft:black_wool_slab"), Paint::Color(0x1d1d21));
        assert_eq!(shown("minecraft:grass_block"), Paint::Tint(Tint::Grass));
        assert_eq!(shown("minecraft:water"), Paint::Tint(Tint::Water));
        for clear in ["minecraft:air", "minecraft:glass", "minecraft:torch"] {
            assert_eq!(shown(clear), Paint::Clear, "{clear}");
        }
        let full_but_clear: Vec<_> = ALL_BLOCKS
            .iter()
            .filter(|block| !block.is_transparent && of(block.default_state_id) == Paint::Clear)
            .map(|block| block.identifier)
            .filter(|name| !name.starts_with("minecraft:element_"))
            .collect();
        // What the native table itself has no colour for.
        assert!(
            full_but_clear.iter().all(|name| [
                "minecraft:client_request_placeholder_block",
                "minecraft:lit_redstone_lamp",
                "minecraft:redstone_lamp",
                "minecraft:unknown",
            ]
            .contains(name)),
            "{full_but_clear:?}"
        );
    }

    #[test]
    fn a_log_shows_its_wood_from_above_and_its_bark_lying_down() {
        let log = get("minecraft:acacia_log").unwrap();
        let axis = |axis| {
            log.with_state_value(log.default_state_id, "pillar_axis", StateValue::Str(axis))
                .unwrap()
        };
        assert_eq!(of(axis("y")), shown("minecraft:acacia_planks"));
        assert_eq!(of(axis("x")), shown("minecraft:acacia_wood"));
        assert_ne!(of(axis("x")), of(axis("y")));
    }

    #[test]
    fn biomes_colour_their_grass_leaves_and_water() {
        // The vanilla colour map at the climate of the plains.
        assert_eq!(tint("minecraft:plains", Tint::Foliage), 0x77ab2f);
        // The pack's own tints.
        assert_eq!(tint("minecraft:cherry_grove", Tint::Grass), 0xb6db61);
        assert_eq!(tint("minecraft:mesa", Tint::Foliage), 0x90814d);
        assert_ne!(
            tint("minecraft:desert", Tint::Grass),
            tint("minecraft:jungle", Tint::Grass)
        );
        // Native `mapWaterColor` #a5617b64, without its alpha.
        assert_eq!(tint("minecraft:swampland", Tint::Water), 0x617b64);
        for biome in crate::biomes::iter() {
            assert!(super::biome(biome.id).is_some(), "{}", biome.identifier);
        }
    }
}
