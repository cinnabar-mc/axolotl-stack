//! `minecraft:movement.skip` and `minecraft:jump.dynamic`: a mob that walks
//! its paths in hops (the rabbit), run by `mob::ai::skip`.

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body::{self, JumpDataDefinition};

use super::common::insert_infallible;
use super::movement::BasicMovementConfig;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};

/// `minecraft:movement.skip`: the mob moves only while it hops.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkipMovement;

/// One kind of hop of `minecraft:jump.dynamic`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkipHop {
    /// Scales the hop's horizontal speed.
    pub distance_scale: f32,
    /// The hop's upward velocity.
    pub height: f32,
    /// Ticks the mob rests on the ground between two hops.
    pub jump_delay: u32,
}

/// `minecraft:jump.dynamic`: the slow and the fast hop. The authored
/// `animation_duration` is not kept: the client animates the rabbit from
/// its speed.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct DynamicJump {
    pub regular: SkipHop,
    pub fast: SkipHop,
}

fn hop(data: &JumpDataDefinition) -> SkipHop {
    SkipHop {
        distance_scale: data.distance_scale,
        height: data.height,
        jump_delay: u32::try_from(data.jump_delay).unwrap_or(0),
    }
}

/// Register the skip movement and dynamic jump kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::MovementSkip| {
            Ok(BasicMovementConfig {
                max_turn: b.max_turn,
            })
        },
        |turn: &BasicMovementConfig, entity| {
            entity.insert((*turn, SkipMovement));
        },
        |entity| {
            entity.remove::<(BasicMovementConfig, SkipMovement)>();
        },
    )?;
    insert_infallible(builder, |b: body::JumpDynamic| DynamicJump {
        regular: hop(&b.regular_skip_data),
        fast: hop(&b.fast_skip_data),
    })
}
