//! The axolotl's components: `minecraft:behavior.play_dead` (run by
//! `mob::ai::play_dead`) and `minecraft:combat_regeneration`
//! (`mob::combat::regeneration`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, ActorDamageCause, MobEffectTime};
use unastar_rules::filter::Filter;

use super::common::{FilterError, filter, insert};
use super::hostile::controls;
use super::shore::ticks;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// Why an axolotl component cannot be compiled.
#[derive(Debug, Error)]
pub enum AxolotlError {
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error("combat_regeneration regeneration_duration {0:?} is not a number of seconds")]
    Duration(String),
}

impl ComponentError for AxolotlError {}

/// `minecraft:behavior.play_dead`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct PlayDeadGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub duration_ticks: u32,
    /// Damage that leaves the mob no more health than this always starts it.
    pub force_below_health: f32,
    /// Damage below the first number never starts it, above the second
    /// always, and between them with `random_start_chance`.
    pub damage_range: (f32, f32),
    pub random_start_chance: f32,
    pub causes: Arc<[ActorDamageCause]>,
    /// Must pass for the goal to start and to go on.
    pub filter: Option<Filter>,
    pub regenerates: bool,
}

/// `minecraft:combat_regeneration`: who kills the mob's target gets
/// Regeneration I and loses Mining Fatigue.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CombatRegenerationConfig {
    /// Also a mob of its own kind.
    pub family: bool,
    /// Also the mob itself.
    pub itself: bool,
    pub duration_ticks: u32,
}

/// Register the axolotl component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, |b: body::BehaviorPlayDead| {
        let range = b.random_damage_range;
        Ok::<_, AxolotlError>(PlayDeadGoal {
            priority: b.priority,
            controls: controls(
                &b.control_flags,
                GoalControls::MOVE | GoalControls::LOOK | GoalControls::JUMP,
            ),
            duration_ticks: ticks(b.duration),
            force_below_health: b.force_below_health as f32,
            damage_range: (range.min as f32, range.max as f32),
            random_start_chance: b.random_start_chance,
            causes: b.damage_sources.into(),
            filter: b.filters.as_ref().map(filter).transpose()?,
            regenerates: b.apply_regeneration,
        })
    })?;
    insert(builder, |b: body::CombatRegeneration| {
        Ok(CombatRegenerationConfig {
            family: b.apply_to_family,
            itself: b.apply_to_self,
            duration_ticks: match b.regeneration_duration {
                MobEffectTime::Seconds(seconds) => ticks(seconds),
                MobEffectTime::Named(name) => return Err(AxolotlError::Duration(name)),
            },
        })
    })
}
