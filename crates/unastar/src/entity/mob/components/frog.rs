//! The frog's components: `minecraft:behavior.croak` and
//! `minecraft:behavior.eat_mob` (run by `mob::ai::frog`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body;
use unastar_rules::filter::Filter;

use super::common::{FilterError, UnknownLootTable, filter, insert, loot_table};
use super::hostile::controls;
use super::ram::TickRange;
use super::shore::ticks;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// Why a frog component cannot be compiled.
#[derive(Debug, Error)]
pub enum FrogError {
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Loot(#[from] UnknownLootTable),
}

impl ComponentError for FrogError {}

/// `minecraft:behavior.croak`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct CroakGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub interval: TickRange,
    pub duration: TickRange,
    /// Must pass for the mob to croak and to go on.
    pub filter: Option<Filter>,
}

/// `minecraft:behavior.eat_mob`: run to the target, pull it in and eat it.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct EatMobGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub run_speed: f32,
    /// The target is eaten from this close.
    pub reach: f64,
    pub pull_in_force: f64,
    pub eat_ticks: u32,
    pub sound: Option<Arc<str>>,
    /// The loot of a meal; none without a table.
    pub loot: Option<Arc<str>>,
}

/// Register the frog component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, |b: body::BehaviorCroak| {
        Ok::<_, FrogError>(CroakGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            interval: TickRange::seconds(b.interval),
            duration: TickRange::seconds(b.duration),
            filter: b.filters.as_ref().map(filter).transpose()?,
        })
    })?;
    insert(builder, |b: body::BehaviorEatMob| {
        Ok::<_, FrogError>(EatMobGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            run_speed: b.run_speed,
            reach: f64::from(b.reach_mob_distance.max(0.0)),
            pull_in_force: f64::from(b.pull_in_force),
            eat_ticks: ticks(b.eat_animation_time),
            sound: (!b.eat_mob_sound.is_empty()).then(|| Arc::from(b.eat_mob_sound.as_str())),
            loot: if b.loot_table.is_empty() {
                None
            } else {
                Some(loot_table(&b.loot_table)?)
            },
        })
    })
}
