//! What a mob is heard doing (`server::game::vibration`):
//! `minecraft:game_event_movement_tracking` and `minecraft:vibration_damper`.
//! What it hears itself is `minecraft:vibration_listener` ([`super::deliver`]).

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body;

use super::common::insert_infallible;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};

/// `minecraft:vibration_damper`: nobody hears what the mob does.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct VibrationDamper;

/// `minecraft:game_event_movement_tracking`: which of its movements are heard.
/// A mob without the component has the default.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MovementSounds {
    /// Steps on the ground (`emit_move`).
    pub steps: bool,
    /// Strokes in water (`emit_swim`).
    pub swims: bool,
    /// Wing beats in the air (`emit_flap`).
    pub flaps: bool,
}

impl Default for MovementSounds {
    fn default() -> Self {
        Self {
            steps: true,
            swims: true,
            flaps: false,
        }
    }
}

/// Register the kinds of this file.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |_: body::VibrationDamper| VibrationDamper)?;
    insert_infallible(builder, |b: body::GameEventMovementTracking| {
        MovementSounds {
            steps: b.emit_move,
            swims: b.emit_swim,
            flaps: b.emit_flap,
        }
    })
}
