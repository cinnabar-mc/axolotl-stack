//! What makes a floating mount (the happy ghast) more than a flyer:
//! `minecraft:free_camera_controlled` and `minecraft:vertical_movement_action`
//! (its driver's keys, run by `mob::ai::soar`), `minecraft:behavior.float_tempt`
//! and the two components that hold its yaw,
//! `minecraft:body_rotation_always_follows_head` and
//! `minecraft:rotation_axis_aligned`.

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;
use unastar_data::actor_components::body;

use super::common::{insert, insert_infallible};
use super::goals::{TemptGoal, compile_tempt};
use crate::entity::definition::flags::register_flag;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::ai::set_flag;

/// `minecraft:free_camera_controlled`: the driver's keys and view move the
/// mount in all three dimensions.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct FreeCameraControlled {
    /// What the backward key counts for.
    pub backwards: f32,
    /// What the sideways keys count for.
    pub strafe: f32,
}

/// `minecraft:vertical_movement_action`: how much the driver's jump key moves
/// the mount up, the forward key counting 1.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct VerticalMovement(pub f32);

/// `minecraft:behavior.float_tempt`: [`TemptGoal`] of a mob that floats straight
/// to the player.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct FloatTemptGoal(pub TemptGoal);

/// `minecraft:rotation_axis_aligned`: the mob faces the nearest of the four
/// directions.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxisAligned;

/// A published share of a key, 0 for what is no number.
fn share(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

/// Register the kinds of this file.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    // The WASD flag of it is up while somebody drives (`mob::mounts::steer`).
    insert_infallible(builder, |b: body::FreeCameraControlled| {
        FreeCameraControlled {
            backwards: share(b.backwards_movement_modifier),
            strafe: share(b.strafe_speed_modifier),
        }
    })?;
    builder.register(
        |b: body::VerticalMovementAction| Ok(VerticalMovement(share(b.vertical_velocity))),
        |value: &VerticalMovement, entity| {
            entity.insert(*value);
            set_flag(entity, actor_flags::CAN_USE_VERTICAL_MOVEMENT_ACTION, true);
        },
        |entity| {
            entity.remove::<VerticalMovement>();
            set_flag(entity, actor_flags::CAN_USE_VERTICAL_MOVEMENT_ACTION, false);
        },
    )?;
    insert(builder, |b: body::BehaviorFloatTempt| {
        compile_tempt(b.0).map(FloatTemptGoal)
    })?;
    insert_infallible(builder, |_: body::RotationAxisAligned| AxisAligned)?;
    register_flag::<
        body::BodyRotationAlwaysFollowsHead,
        { actor_flags::BODY_ROTATION_ALWAYS_FOLLOWS_HEAD },
    >(builder)
}
