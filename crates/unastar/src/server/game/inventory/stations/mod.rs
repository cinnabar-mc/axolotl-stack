//! The blocks whose window works on the player's own items: anvil, grindstone,
//! smithing table, enchanting table, stonecutter, cartography table, loom and
//! beacon (whose powers are [`crate::server::game::power::beacon`]'s).
//!
//! A station has no storage: its input slots are slots of the player's UI
//! container ([`super::containers`]), as the BDS 1.26.51 client addresses them,
//! and what lies there when the window closes stays for the next one. The server works
//! every result out itself from those slots ([`super::engine`]); a request only says that the
//! client wants it and which inputs it takes.
//!
//! - [`anvil`], [`grindstone`], [`smithing`], [`loom`], [`crate::item::enchanting`]
//!   and [`crate::server::game::maps::items`] say what the inputs make: functions
//!   of stacks, without the world.
//! - [`repair`] holds what repairs what, [`smithing::Trims`] the armour trims;
//!   both are compiled once into [`StationRules`].
//! - [`enchanting`] keeps a player's seed and the offers it was shown.
//! - [`window`] opens and closes windows and does what a use does to the
//!   world: levels, experience orbs, anvil wear and events.
//!
//! Costs, windows and block names come from `unastar_data::stations`, whose
//! file names the values no capture settles (decision 0074). The replays in
//! `tests/replay.rs` run the captures in `testdata/` through the engine.

use std::sync::Arc;

use bevy_ecs::prelude::Resource;

use crate::registry::ItemRegistry;
use crate::server::game::maps::items::{MapItems, NewMap};
use crate::server::game::power::beacon::Choice;

pub mod anvil;
pub mod enchanting;
pub mod grindstone;
pub mod loom;
pub mod repair;
pub mod smithing;
pub(super) mod window;

#[cfg(test)]
mod tests;

pub(in crate::server::game) use window::{close_lost_stations, open};

/// Station data compiled against the frozen item registry.
#[derive(Resource, Debug, Clone)]
pub struct StationRules {
    pub repairs: Arc<repair::Repairs>,
    pub trims: Arc<smithing::Trims>,
    pub maps: MapItems,
}

/// Station data that does not fit the item registry.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RuleError {
    #[error("minecraft:repairable of {item}: {reason}")]
    Repair { item: String, reason: String },
    #[error("armour trim data names the unknown item {0}")]
    TrimItem(String),
    #[error("there is no item {0} for the cartography table")]
    MapItem(&'static str),
}

impl StationRules {
    pub fn compile(items: &ItemRegistry) -> Result<Self, RuleError> {
        Self::with_trims(items, &super::super::join_data::trim_data())
    }

    pub(crate) fn with_trims(
        items: &ItemRegistry,
        trims: &jolyne::valentine::TrimDataPacket,
    ) -> Result<Self, RuleError> {
        Ok(Self {
            repairs: Arc::new(repair::Repairs::compile(items)?),
            trims: Arc::new(smithing::Trims::compile(trims, items)?),
            maps: MapItems::resolve(items).map_err(RuleError::MapItem)?,
        })
    }
}

/// Station work a committed request did; the world side charges for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StationUse {
    /// Anvil work costing `levels`.
    Anvil { levels: i32 },
    /// Grindstone work that removed enchantments worth `value`.
    Grindstone { value: i32 },
    /// A smithing-table transform or trim.
    Smithing,
    /// An enchant costing `levels`, after which the offers change.
    Enchant { levels: i32 },
    /// A stonecutter, cartography-table or loom craft.
    Crafted,
    /// A filled map worked at the cartography table, and the map it started.
    Map(Option<NewMap>),
    /// Powers chosen and paid for at a beacon.
    Beacon(Choice),
    /// The offer at `index` of the open trade screen, used `times` times.
    Trade { index: usize, times: u32 },
}

impl StationUse {
    /// Levels it costs outside creative.
    pub fn levels(self) -> i32 {
        match self {
            Self::Anvil { levels } | Self::Enchant { levels } => levels,
            Self::Grindstone { .. }
            | Self::Smithing
            | Self::Crafted
            | Self::Map(_)
            | Self::Beacon(_)
            | Self::Trade { .. } => 0,
        }
    }
}
