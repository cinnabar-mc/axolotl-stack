//! `minecraft:dash_action`: how far and how often a mount dashes (run by
//! `entity::riding::dash`).

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body::{self, DashDirection};

use super::common::insert_infallible;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// `minecraft:dash_action`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct DashConfig {
    /// Ticks until the next dash.
    pub cooldown: u64,
    /// Times the mount's movement speed, in blocks a tick.
    pub horizontal: f64,
    /// Blocks a tick.
    pub vertical: f64,
    pub underwater: bool,
    /// Along the rider's view, up and down too, instead of the mount's yaw.
    pub along_view: bool,
}

/// Register the dash kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, compile)
}

pub(crate) fn compile(b: body::DashAction) -> DashConfig {
    DashConfig {
        cooldown: (b.cooldown_time.max(0.0) * TICKS_PER_SECOND).round() as u64,
        horizontal: f64::from(b.horizontal_momentum),
        vertical: f64::from(b.vertical_momentum),
        underwater: b.can_dash_underwater,
        along_view: b.direction == DashDirection::Passenger,
    }
}
