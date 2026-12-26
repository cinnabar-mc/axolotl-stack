//! What redstone dust, fire, chorus plants and scaffolding show of their neighbours, which
//! their states tell since 1.26.60 (before, every client worked it out).
//!
//! As BDS 1.26.71 saves them (`docs/research/changes-bds-1.26.71.md`). They follow the six
//! neighbours only: dust a step up or down that comes or goes changes nothing until
//! something beside this one does. Dust connects where its power goes ([`arms`]), a chorus
//! plant to chorus on every side and to the end stone under it.

use std::sync::LazyLock;

use glam::IVec3;

use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::redstone::kinds::Table;
use crate::server::game::redstone::power::{View, arms};

/// What the blocks of the game are to dust. A pack's are nothing to it here.
static TABLE: LazyLock<Table> =
    LazyLock::new(|| Table::build(BlockRegistry::vanilla()).expect("the vanilla circuit blocks"));

/// The blocks alone: dust connects to a component whether it gives power or not.
struct Still<'a, B>(&'a B);

impl<B: BlockSource> View for Still<'_, B> {
    fn state(&self, pos: IVec3) -> Option<u32> {
        self.0.block_at(pos)
    }

    fn registry(&self) -> &BlockRegistry {
        self.0.registry()
    }

    fn table(&self) -> &Table {
        &TABLE
    }

    fn comparator(&self, _pos: IVec3) -> u8 {
        0
    }

    fn observer(&self, _pos: IVec3) -> bool {
        false
    }

    fn sensor(&self, _pos: IVec3) -> u8 {
        0
    }

    fn told(&self, _pos: IVec3) -> u8 {
        0
    }
}

/// `state` of `entry` at `pos` with the arms its neighbours give it.
pub(super) fn shaped(blocks: &impl BlockSource, pos: IVec3, entry: &BlockEntry, state: u32) -> u32 {
    let set =
        |state, name: &str, value| entry.with_state_value(state, name, value).unwrap_or(state);
    match entry.block_id() {
        BlockId::REDSTONE_WIRE => {
            let names = [
                "redstone_north",
                "redstone_south",
                "redstone_west",
                "redstone_east",
            ];
            let arms = names.into_iter().zip(arms(&Still(blocks), pos));
            arms.fold(state, |state, (name, arm)| {
                set(state, name, StateValue::Str(arm))
            })
        }
        BlockId::CHORUS_PLANT => [
            ("minecraft:connection_north", IVec3::NEG_Z),
            ("minecraft:connection_south", IVec3::Z),
            ("minecraft:connection_west", IVec3::NEG_X),
            ("minecraft:connection_east", IVec3::X),
            ("minecraft:connection_up", IVec3::Y),
            ("minecraft:connection_down", IVec3::NEG_Y),
        ]
        .into_iter()
        .fold(state, |state, (name, side)| {
            let beside = blocks.block_at(pos + side);
            let beside = beside.and_then(|state| blocks.registry().block_id(state));
            let joined = match beside {
                Some(BlockId::CHORUS_PLANT | BlockId::CHORUS_FLOWER) => true,
                Some(BlockId::END_STONE) => side == IVec3::NEG_Y,
                _ => false,
            };
            set(state, name, StateValue::Byte(u8::from(joined)))
        }),
        BlockId::SCAFFOLDING => super::scaffold::with_bottom(blocks, pos, entry, state),
        BlockId::FIRE => crate::server::game::fire::clinging(blocks, pos, state),
        _ => state,
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Cell, state};
    use super::*;
    use serde_json::json;

    fn arms_at(cell: &Cell, pos: IVec3) -> [String; 4] {
        let state = cell.get(pos);
        let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        ["north", "south", "west", "east"].map(|side| {
            match entry.state_value(state, &format!("redstone_{side}")) {
                Some(StateValue::Str(arm)) => arm.to_owned(),
                other => panic!("{side}: {other:?}"),
            }
        })
    }

    #[test]
    fn dust_shows_where_it_leads() {
        let mut cell = Cell::new();
        let dust = state("minecraft:redstone_wire", &json!({}));
        let stone = state("minecraft:stone", &json!({}));
        let (a, b) = (IVec3::ZERO, IVec3::X);
        cell.set(a, dust, true);
        assert_eq!(arms_at(&cell, a), ["side"; 4], "alone");
        cell.set(b, dust, true);
        assert_eq!(arms_at(&cell, a), ["none", "none", "side", "side"]);
        cell.set(IVec3::Z, dust, true);
        assert_eq!(arms_at(&cell, a), ["none", "side", "none", "side"]);
        // Dust on the block beside it, a step up: it shows once something beside changes.
        cell.set(IVec3::Z, stone, true);
        let up = IVec3::new(0, 1, 1);
        cell.set(up, dust, true);
        assert_eq!(arms_at(&cell, up)[0], "side", "it comes down to it");
        assert_eq!(arms_at(&cell, a), ["none", "none", "side", "side"]);
        cell.set(IVec3::NEG_Z, stone, true);
        assert_eq!(arms_at(&cell, a), ["none", "up", "none", "side"]);
    }

    #[test]
    fn a_chorus_plant_joins_chorus_and_the_end_stone_under_it() {
        let mut cell = Cell::new();
        let plant = state("minecraft:chorus_plant", &json!({}));
        let end_stone = state("minecraft:end_stone", &json!({}));
        cell.set(IVec3::ZERO, end_stone, true);
        cell.set(IVec3::Y, plant, true);
        cell.set(IVec3::Y * 2, plant, true);
        cell.set(IVec3::new(1, 1, 0), end_stone, true);
        let state = cell.get(IVec3::Y);
        let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        let joined: Vec<&str> = ["north", "south", "west", "east", "up", "down"]
            .into_iter()
            .filter(|side| {
                entry.state_value(state, &format!("minecraft:connection_{side}"))
                    == Some(StateValue::Byte(1))
            })
            .collect();
        assert_eq!(joined, ["up", "down"]);
    }
}
