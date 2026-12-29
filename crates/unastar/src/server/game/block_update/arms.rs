//! What redstone dust, fire, chorus plants and scaffolding show of their neighbours, which
//! their states tell since 1.26.60 (before, every client worked it out).
//!
//! As BDS 1.26.71 saves them (`connections-setblock.json` and `connections-clicked.json`
//! of `crates/bds-extractor/captures/1.26.71/blocks/`, replayed below). Dust connects where
//! its power goes ([`arms`]) and follows the six blocks around it and dust set or taken a
//! step up or down beside it; a chorus plant joins chorus on every side and the end stone
//! under it.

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

/// The dust a step up or down beside `pos`: it connects to dust at `pos`, and is none of
/// the six neighbours a change there reaches.
///
/// BDS 1.26.71 turns its arms when dust at `pos` is set or goes. We do so after any other
/// change there as well, as what stood there before is not told; that is not measured, and
/// shows only on dust a command left without arms.
pub(super) fn dust_across(blocks: &impl BlockSource, pos: IVec3) -> impl Iterator<Item = IVec3> {
    let sides = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
    let across = sides
        .into_iter()
        .flat_map(move |side| [pos + side + IVec3::Y, pos + side - IVec3::Y]);
    let is_dust = |at: &IVec3| {
        let state = blocks.block_at(*at);
        state.is_some_and(|state| blocks.registry().is(state, BlockId::REDSTONE_WIRE))
    };
    let found: Vec<IVec3> = across.filter(is_dust).collect();
    found.into_iter()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Cell, state};
    use super::super::{UpdateTarget, set_by_command};
    use super::*;
    use serde_json::{Value, json};

    /// The states this module works out: scaffolding's come with its check a tick later, a
    /// repeater's with its circuit.
    const SHOWN: [&str; 3] = [
        "minecraft:redstone_wire",
        "minecraft:fire",
        "minecraft:chorus_plant",
    ];

    /// `name ["state"="value",...]` as a command has it.
    fn named(block: &str) -> u32 {
        let (name, states) = block.split_once(' ').unwrap_or((block, "[]"));
        let states = states.replace('=', ":").replace('[', "{").replace(']', "}");
        let states: Value = serde_json::from_str(&states).unwrap();
        state(&format!("minecraft:{name}"), &states)
    }

    /// Whether `cell` has at `pos` the arms of the saved `block`.
    fn has(cell: &Cell, pos: IVec3, block: &Value) -> Result<(), String> {
        let state = cell.get(pos);
        let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        for (name, value) in block["states"].as_object().unwrap() {
            if !(name.starts_with("redstone_") || name.starts_with("minecraft:connection_"))
                || name == "redstone_signal"
            {
                continue;
            }
            let same = match entry.state_value(state, name) {
                Some(StateValue::Str(arm)) => *value == arm,
                Some(StateValue::Byte(bit)) => *value == json!(bit) || *value == json!(bit == 1),
                _ => false,
            };
            if !same {
                let ours = entry.state_value(state, name);
                return Err(format!("{pos}: {name} is {value} on BDS, {ours:?} here"));
            }
        }
        Ok(())
    }

    /// Every scene BDS was given with `/setblock`, step by step.
    #[test]
    fn scenes_set_by_command_show_their_neighbours_like_bds() {
        let recorded: Value = serde_json::from_str(include_str!(
            "../../../../../bds-extractor/captures/1.26.71/blocks/connections-setblock.json"
        ))
        .unwrap();
        let (mut compared, mut wrong) = (0, Vec::new());
        for (name, scene) in recorded["cases"].as_object().unwrap() {
            let saved = scene["saved"].as_object().unwrap();
            if !saved
                .values()
                .any(|block| SHOWN.contains(&block["block"].as_str().unwrap()))
            {
                continue;
            }
            let mut cell = Cell::new();
            // The ground of BDS's flat world: a torch without it falls off.
            for (x, z) in (-2..=8).flat_map(|x| (-8..=8).map(move |z| (x, z))) {
                cell.write(IVec3::new(x, -1, z), named("grass_block"));
            }
            for step in scene["steps"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|s| s.as_array().unwrap())
            {
                let at = |i: usize| step[i].as_i64().unwrap() as i32;
                let pos = IVec3::new(at(0), at(1), at(2));
                cell.write(pos, named(step[3].as_str().unwrap()));
                set_by_command(&mut cell, pos);
            }
            for (pos, block) in saved {
                if !SHOWN.contains(&block["block"].as_str().unwrap()) {
                    continue;
                }
                let at: Vec<i32> = pos.split(' ').map(|n| n.parse().unwrap()).collect();
                if let Err(error) = has(&cell, IVec3::new(at[0], at[1], at[2]), block) {
                    wrong.push(format!("{name}: {error}"));
                }
                compared += 1;
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        assert!(compared > 50, "{compared}");
    }

    /// What a player places works itself out too.
    #[test]
    fn dust_a_player_places_like_bds() {
        let recorded: Value = serde_json::from_str(include_str!(
            "../../../../../bds-extractor/captures/1.26.71/blocks/connections-clicked.json"
        ))
        .unwrap();
        let (dust, stone) = (named("redstone_wire"), named("stone"));
        let (here, east, up) = (IVec3::ZERO, IVec3::X, IVec3::new(1, 1, 0));
        for (name, blocks) in [
            ("dust alone", &[(here, dust)][..]),
            ("dust, dust east", &[(here, dust), (east, dust)]),
            ("dust, dust north", &[(here, dust), (IVec3::NEG_Z, dust)]),
            (
                "dust, dust up on stone east",
                &[(east, stone), (here, dust), (up, dust)],
            ),
        ] {
            let mut cell = Cell::new();
            for (pos, block) in blocks {
                cell.set(*pos, *block, true);
            }
            for (pos, block) in recorded["cases"][name]["saved"].as_object().unwrap() {
                let at: Vec<i32> = pos.split(' ').map(|n| n.parse().unwrap()).collect();
                has(&cell, IVec3::new(at[0], at[1], at[2]), block).expect(name);
            }
        }
    }
}
