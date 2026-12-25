//! What the nautiluses are made of beside the shared mount components:
//! `minecraft:free_camera_controlled` (steered by `mob::ai::ride_tamed`),
//! `minecraft:underwater_mount_breathing` (`entity::player_life::breath`) and
//! `minecraft:behavior.aquatic_charge_attack` (`mob::ai::aquatic_charge`).

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body;

use super::common::{insert, insert_infallible};
use super::hostile::controls;
use super::ram::TickRange;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// Why the charge cannot be compiled.
#[derive(Debug, Error)]
pub enum NautilusError {
    #[error("aquatic_charge_attack charge_speed_multiplier is not implemented")]
    SpeedMultiplier,
}

impl ComponentError for NautilusError {}

/// The farthest and fastest charge, whatever a pack authors.
const MAX_CHARGE_DISTANCE: f32 = 64.0;
const MAX_CHARGE_SPEED: f32 = 4.0;

/// `minecraft:free_camera_controlled`: the keys of the driver move the mount
/// along its view, up and down too.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct FreeCameraControlled {
    /// What the sideways and the backward key count for.
    pub strafe: f64,
    pub backwards: f64,
}

/// `minecraft:underwater_mount_breathing`: the breath of its riders pauses
/// under water.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnderwaterMountBreathing;

/// `minecraft:behavior.aquatic_charge_attack`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct AquaticChargeGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// The target must be this near for a charge.
    pub max_distance: f64,
    /// Blocks a tick.
    pub speed: f64,
    /// How far beside its box the mob hits.
    pub reach: f64,
    /// Times the knockback of a common hit.
    pub knockback: f64,
    /// How far beyond the target it aims.
    pub overshoot: f64,
    pub cooldown: TickRange,
}

/// Register the nautilus component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |b: body::FreeCameraControlled| {
        FreeCameraControlled {
            strafe: f64::from(b.strafe_speed_modifier),
            backwards: f64::from(b.backwards_movement_modifier),
        }
    })?;
    insert_infallible(builder, |_: body::UnderwaterMountBreathing| {
        UnderwaterMountBreathing
    })?;
    insert(builder, |b: body::BehaviorAquaticChargeAttack| {
        if b.charge_speed_multiplier.is_some() {
            return Err(NautilusError::SpeedMultiplier);
        }
        Ok(AquaticChargeGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            max_distance: f64::from(b.max_charge_distance.clamp(0.0, MAX_CHARGE_DISTANCE)),
            speed: f64::from(b.charge_speed.clamp(0.0, MAX_CHARGE_SPEED)),
            reach: f64::from(b.attack_reach.clamp(0.0, MAX_CHARGE_SPEED)),
            knockback: f64::from(b.knockback_force),
            overshoot: f64::from(b.charge_overshoot_distance.clamp(0.0, MAX_CHARGE_DISTANCE)),
            cooldown: TickRange::seconds(b.charge_cooldown_time),
        })
    })
}
