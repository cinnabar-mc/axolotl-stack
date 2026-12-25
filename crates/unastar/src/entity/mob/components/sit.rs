//! `minecraft:behavior.random_look_around_and_sit`: the camels and
//! the fox sit down for a while and look about (run by `mob::ai::sit`).

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body;

use super::common::insert_infallible;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// `minecraft:behavior.random_look_around_and_sit`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct LookAroundAndSitGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// The chance a tick that the mob sits down.
    pub probability: f32,
    /// How often it looks somewhere before it stands up, and how many ticks
    /// each time; both ends included.
    pub looks: (i32, i32),
    pub look_ticks: (i32, i32),
    /// Degrees from the way it faces.
    pub angles: (f32, f32),
    /// Ticks before it sits down again.
    pub cooldown: u64,
    pub while_leashed: bool,
    /// A mob saved sitting goes on sitting.
    pub over_reload: bool,
}

/// Register the sitting goal's kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, compile)
}

fn compile(b: body::BehaviorRandomLookAroundAndSit) -> LookAroundAndSitGoal {
    let range = |min: i32, max: i32| (min.max(1), max.max(min).max(1));
    let (left, right) = (
        b.min_angle_of_view_horizontal,
        b.max_angle_of_view_horizontal,
    );
    LookAroundAndSitGoal {
        priority: b.priority,
        controls: super::hostile::controls(
            &b.control_flags,
            GoalControls::MOVE | GoalControls::LOOK,
        ),
        probability: b.probability,
        looks: range(b.min_look_count, b.max_look_count),
        look_ticks: range(b.min_look_time, b.max_look_time),
        angles: (left, right.max(left)),
        cooldown: u64::try_from(b.random_look_around_cooldown).unwrap_or(0)
            * TICKS_PER_SECOND as u64,
        while_leashed: b.continue_if_leashed,
        over_reload: b.continue_sitting_on_reload,
    }
}
