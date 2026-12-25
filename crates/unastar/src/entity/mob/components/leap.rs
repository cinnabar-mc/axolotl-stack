//! `minecraft:behavior.leap_at_target` (run by `mob::ai::leap`).

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body;

use super::common::insert_infallible;
use super::hostile::controls;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// `minecraft:behavior.leap_at_target`: jump at the target.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct LeapAtTargetGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Only leap while standing on the ground.
    pub must_be_on_ground: bool,
    /// Leaping makes the mob persistent.
    pub set_persistent: bool,
    /// The leap's vertical velocity.
    pub yd: f32,
}

/// Register the leap goal kind. The legacy `target_dist`, which only the
/// ocelot authors, is accepted without behaviour: what it does to the leap
/// is not measured.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |b: body::BehaviorLeapAtTarget| LeapAtTargetGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::JUMP),
        must_be_on_ground: b.must_be_on_ground,
        set_persistent: b.set_persistent,
        yd: b.yd,
    })
}
