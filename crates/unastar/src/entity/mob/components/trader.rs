//! The goals of a trader: `minecraft:behavior.trade_interest`, which villagers
//! have too (run by `mob::ai::interest`), and the wandering trader's
//! `minecraft:behavior.drink_milk` (`mob::ai::potion`) and
//! `minecraft:managed_wandering_trader`, the mark of one the world sent.

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body;
use unastar_rules::filter::Filter;

use super::common::{FilterError, filter, insert, insert_infallible};
use super::hostile::controls;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// `minecraft:behavior.trade_interest`: the mob looks at a player who holds
/// something it buys and shows what it gives for it.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct TradeInterestGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Blocks within which it notices the player.
    pub radius: f64,
    /// Ticks it shows one item before the next that costs the same.
    pub switch_ticks: u32,
    /// The longest it goes on.
    pub interest_ticks: u32,
    /// Ticks it waits when the player holds nothing it wants any more.
    pub remove_ticks: u32,
    pub cooldown_ticks: u64,
}

/// `minecraft:behavior.drink_milk`: the mob drinks milk, which ends its
/// effects.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct DrinkMilkGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub filter: Filter,
    pub cooldown_ticks: u64,
}

/// `minecraft:managed_wandering_trader`: the world sent it, and sends no other
/// meanwhile (`spawning::wanderer`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SentByTheWorld;

fn ticks(seconds: f32) -> u32 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as u32
}

pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |_: body::ManagedWanderingTrader| SentByTheWorld)?;
    insert_infallible(builder, |b: body::BehaviorTradeInterest| {
        TradeInterestGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::LOOK),
            radius: f64::from(b.within_radius.max(0.0)),
            switch_ticks: ticks(b.carried_item_switch_time).max(1),
            interest_ticks: ticks(b.interest_time),
            remove_ticks: ticks(b.remove_item_time).max(1),
            cooldown_ticks: ticks(b.cooldown).into(),
        }
    })?;
    insert(builder, |b: body::BehaviorDrinkMilk| {
        Ok::<_, FilterError>(DrinkMilkGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::NONE),
            filter: match &b.filters {
                Some(json) => filter(json)?,
                None => Filter::always(),
            },
            cooldown_ticks: ticks(b.cooldown_seconds).into(),
        })
    })
}
