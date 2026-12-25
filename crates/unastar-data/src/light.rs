//! What each canonical block state does to light: the light it gives off and
//! the light it takes from light entering it.
//!
//! Both are native BDS 1.26.51 measurements of every state (protocolgen's
//! `block_state_data.json`, embedded by `build/block_light.rs`), so states of
//! one block differ: a candle by its count and whether it is lit, a copper
//! bulb and a campfire by `lit`, a cauldron by what it holds.
//! [`crate::blocks::BlockData`] only has each block's first state.

/// One byte per canonical state: emission << 4 | dampening.
static TABLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/block_light.bin"));

/// A block state's light, both 0..=15.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlockLight {
    /// Light the block gives off.
    pub emission: u8,
    /// Light lost by light entering the block; 15 lets none in.
    pub dampening: u8,
}

impl BlockLight {
    /// The light of a cell holding this block and `other` (a block and the
    /// liquid it is logged with): the larger of each value.
    pub fn with(self, other: Self) -> Self {
        Self {
            emission: self.emission.max(other.emission),
            dampening: self.dampening.max(other.dampening),
        }
    }
}

/// The light of canonical state `state` (that of air for an unknown id).
#[inline]
pub fn of(state: u32) -> BlockLight {
    TABLE
        .get(state as usize)
        .map(|packed| BlockLight {
            emission: packed >> 4,
            dampening: packed & 15,
        })
        .or_else(|| Some(crate::added::of(state)?.facts(state).light))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::{ALL_BLOCKS, StateValue, get};

    #[test]
    fn every_state_is_measured_and_first_states_match_the_block_rows() {
        let states: u32 = ALL_BLOCKS.iter().map(|block| block.state_id_count).sum();
        assert_eq!(TABLE.len(), states as usize);
        for block in &ALL_BLOCKS {
            let light = of(block.min_state_id);
            assert_eq!(
                (light.emission, light.dampening),
                (block.emit_light, block.filter_light),
                "{}",
                block.identifier
            );
        }
        assert_eq!(of(u32::MAX), BlockLight::default());
    }

    #[test]
    fn states_of_one_block_give_off_different_light() {
        let emission = |name: &str, states: &[(&str, StateValue)]| {
            let block = get(name).expect(name);
            let state = states
                .iter()
                .fold(block.default_state_id, |state, &(property, value)| {
                    block
                        .with_state_value(state, property, value)
                        .unwrap_or_else(|| panic!("{name} has no {property} {value:?}"))
                });
            of(state).emission
        };
        let lit = |on: u8| ("lit", StateValue::Byte(on));
        let candles = |more: i32| ("candles", StateValue::Int(more));
        assert_eq!(emission("minecraft:candle", &[candles(3), lit(0)]), 0);
        assert_eq!(emission("minecraft:candle", &[candles(0), lit(1)]), 3);
        assert_eq!(emission("minecraft:candle", &[candles(3), lit(1)]), 12);
        assert_eq!(emission("minecraft:copper_bulb", &[lit(0)]), 0);
        assert_eq!(emission("minecraft:copper_bulb", &[lit(1)]), 15);
        assert_eq!(emission("minecraft:furnace", &[]), 0);
        assert_eq!(emission("minecraft:lit_furnace", &[]), 13);
        assert_eq!(emission("minecraft:redstone_lamp", &[]), 0);
        assert_eq!(emission("minecraft:lit_redstone_lamp", &[]), 15);
    }
}
