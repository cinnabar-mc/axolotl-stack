//! `minecraft:behavior.ocelot_sit_on_block`: a tamed cat has it, and never sits
//! on a block for it (`mob::ai::block_seat`).

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body;

use super::common::insert_infallible;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};

/// `minecraft:behavior.ocelot_sit_on_block`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SitOnBlockGoal {
    pub priority: i32,
    pub speed_multiplier: f32,
}

fn compile(b: body::BehaviorOcelotSitOnBlock) -> SitOnBlockGoal {
    SitOnBlockGoal {
        priority: b.priority,
        speed_multiplier: b.speed_multiplier,
    }
}

/// Register the goal's kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, compile)
}
