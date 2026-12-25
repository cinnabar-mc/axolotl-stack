//! What a dimension's world is like.

use std::ops::Range;
use std::sync::LazyLock;

use bevy_ecs::prelude::{Resource, World};
use unastar_data::dimensions::{self, DimensionFacts};
pub use unastar_data::dimensions::{AnchorRule, BedRule, FireRule, LavaRule, WaterRule};

use super::Dimension;
use crate::entity::mob::constants::OVERWORLD_BRIGHTNESS_RAMP;
use crate::world::Chunk;

/// Blocks of the Overworld to a block of the Nether, on x and z (BDS 1.26.51:
/// portals and `/execute in`, `docs/research/dimensions-bds-1.26.51.md`, Q5 and
/// Q16).
pub const NETHER_SCALE: i32 = 8;

/// The rules of a world's dimension.
///
/// They are BDS 1.26.51's (`crates/unastar-data/data/measured/dimensions.json`,
/// which also says which of them nobody has measured).
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct DimensionRules {
    /// The heights blocks can be at.
    pub build: Range<i32>,
    /// Whether there is a sky: its light, day and night, rain and lightning.
    pub sky: bool,
    /// The brightness each light level 0 to 15 stands for.
    pub brightness: [f32; 16],
    /// The most block light a monster that needs the dark spawns in.
    pub monster_block_light: u8,
    pub water: WaterRule,
    pub lava: LavaRule,
    pub fire: FireRule,
    pub beds: BedRule,
    pub anchors: AnchorRule,
}

impl DimensionRules {
    /// The rules of `dimension`.
    pub fn vanilla(dimension: Dimension) -> Self {
        let facts = dimensions::vanilla();
        Self::of(match dimension {
            Dimension::Overworld => &facts.overworld,
            Dimension::Nether => &facts.nether,
            Dimension::TheEnd => &facts.the_end,
        })
    }

    /// The rules of `dimension` where it is the only one of a server. Such
    /// servers had the Overworld's height in every dimension, and their worlds
    /// have blocks there.
    pub fn alone(dimension: Dimension) -> Self {
        Self {
            build: Chunk::STORAGE,
            ..Self::vanilla(dimension)
        }
    }

    fn of(facts: &DimensionFacts) -> Self {
        let [bottom, top] = facts.build;
        let ambient = facts.ambient_light;
        Self {
            build: bottom..top,
            sky: facts.sky,
            brightness: OVERWORLD_BRIGHTNESS_RAMP.map(|level| level * (1.0 - ambient) + ambient),
            monster_block_light: facts.monster_block_light,
            water: facts.water,
            lava: facts.lava,
            fire: facts.fire,
            beds: facts.beds,
            anchors: facts.anchors,
        }
    }

    /// How bright `light` (0 to 15) is here.
    pub fn brightness_of(&self, light: u8) -> f32 {
        self.brightness[usize::from(light.min(15))]
    }
}

/// The rules of `world`. One without any (a tool's or a unit test's) has the
/// Overworld's.
pub fn rules(world: &World) -> &DimensionRules {
    static OVERWORLD: LazyLock<DimensionRules> =
        LazyLock::new(|| DimensionRules::alone(Dimension::Overworld));
    world.get_resource::<DimensionRules>().unwrap_or(&OVERWORLD)
}

/// The heights blocks can be at in `world`.
pub fn build_range(world: &World) -> Range<i32> {
    rules(world).build.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Overworld's brightness is the ramp itself, bit for bit, and no
    /// dimension's gets darker with more light.
    #[test]
    fn ambient_light_lifts_the_ramp() {
        let of = |dimension| DimensionRules::vanilla(dimension).brightness;
        assert_eq!(of(Dimension::Overworld), OVERWORLD_BRIGHTNESS_RAMP);
        let nether = of(Dimension::Nether);
        assert_eq!((nether[0], nether[15]), (0.1, 1.0));
        assert!(nether.windows(2).all(|pair| pair[0] < pair[1]));
    }
}
