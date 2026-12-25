//! `minecraft:behavior.ocelotattack` (run by `mob::ai::ocelot_attack`).

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body;

use super::common::insert_infallible;
use super::hostile::controls;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// `minecraft:behavior.ocelotattack`, its seconds converted to ticks.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct OcelotAttackGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub cooldown_ticks: u32,
    pub max_distance: f64,
    pub max_sneak_range: f64,
    pub max_sprint_range: f64,
    pub reach_multiplier: f64,
    pub sneak_speed: f32,
    pub sprint_speed: f32,
    pub walk_speed: f32,
    pub head_turn: f32,
}

/// How the hunting mob moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Gait {
    #[default]
    Walk,
    Sneak,
    Sprint,
}

impl OcelotAttackGoal {
    /// The gait at `distance` from the target of a mob that hits within
    /// `reach`.
    pub fn gait(&self, distance: f64, reach: f64) -> Gait {
        if distance > reach && distance < self.max_sprint_range {
            Gait::Sprint
        } else if distance < self.max_sneak_range {
            Gait::Sneak
        } else {
            Gait::Walk
        }
    }

    pub(crate) fn speed(&self, gait: Gait) -> f32 {
        match gait {
            Gait::Walk => self.walk_speed,
            Gait::Sneak => self.sneak_speed,
            Gait::Sprint => self.sprint_speed,
        }
    }
}

/// Register the hunting goal kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |b: body::BehaviorOcelotattack| OcelotAttackGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        cooldown_ticks: (b.cooldown_time.max(0.0) * TICKS_PER_SECOND) as u32,
        max_distance: f64::from(b.max_distance),
        max_sneak_range: f64::from(b.max_sneak_range),
        max_sprint_range: f64::from(b.max_sprint_range),
        reach_multiplier: f64::from(b.reach_multiplier),
        sneak_speed: b.sneak_speed_multiplier,
        sprint_speed: b.sprint_speed_multiplier,
        walk_speed: b.walk_speed_multiplier,
        head_turn: b.y_max_head_rotation,
    })
}
