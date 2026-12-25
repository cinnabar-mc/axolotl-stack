//! The loot and trade tables of this server: the vanilla ones, or those with
//! its world's behaviour packs laid over them (`super::addons`).

use std::cell::Cell;
use std::collections::BTreeMap;

use bevy_ecs::prelude::{Resource, World};
use unastar_rules::loot::{LootTable, LootTables};
use unastar_rules::trade::TradeTable;

/// A handle on the tables, chosen when the server starts.
#[derive(Resource, Debug, Clone, Copy)]
pub struct Tables {
    pub loot: &'static LootTables,
    /// By the path a definition names them by.
    pub trades: &'static BTreeMap<String, TradeTable>,
}

thread_local! {
    /// The tables of the mobs this thread compiles.
    static COMPILING: Cell<Option<Tables>> = const { Cell::new(None) };
}

impl Tables {
    pub fn vanilla() -> Self {
        Self {
            loot: unastar_data::loot::vanilla(),
            trades: unastar_data::trades::vanilla(),
        }
    }

    /// Tables that are kept for the rest of the process: a server makes them
    /// once, when it starts with packs.
    pub(super) fn merged(loot: LootTables, trades: BTreeMap<String, TradeTable>) -> Self {
        Self {
            loot: Box::leak(Box::new(loot)),
            trades: Box::leak(Box::new(trades)),
        }
    }

    /// Those of the server `world` belongs to. A world without a server has
    /// the vanilla ones.
    pub fn of(world: &World) -> Self {
        world
            .get_resource::<Self>()
            .copied()
            .unwrap_or_else(Self::vanilla)
    }

    pub fn loot_table(self, name: &str) -> Option<&'static LootTable> {
        self.loot.get(name)
    }

    /// Runs `compile`, in which [`Self::compiling`] is `self`. Components
    /// check the tables they name when they are compiled, without a world.
    pub(crate) fn while_compiling<R>(self, compile: impl FnOnce() -> R) -> R {
        /// Puts back what was there, also when `compile` panics.
        struct Back(Option<Tables>);
        impl Drop for Back {
            fn drop(&mut self) {
                COMPILING.set(self.0);
            }
        }
        let _back = Back(COMPILING.replace(Some(self)));
        compile()
    }

    /// The tables a component that is being compiled may name.
    pub(crate) fn compiling() -> Self {
        COMPILING.get().unwrap_or_else(Self::vanilla)
    }
}
