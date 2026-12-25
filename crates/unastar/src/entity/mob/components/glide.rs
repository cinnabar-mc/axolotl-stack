//! The phantom's components: `minecraft:movement.glide` (its move control)
//! and the goals `minecraft:behavior.circle_around_anchor` and
//! `minecraft:behavior.swoop_attack`, all run by `mob::ai::glide`.

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body::{self, FloatRange};

use super::common::insert_infallible;
use super::hostile::controls;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// `minecraft:movement.glide`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct GlideMovement {
    pub max_turn: f32,
    pub start_speed: f64,
    /// The speed it slows down to in a sharp turn.
    pub speed_when_turning: f64,
}

/// `minecraft:behavior.circle_around_anchor`: fly in circles around a place,
/// high above the target when there is one.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct CircleAnchorGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f64,
    /// Degrees between two points of the circle.
    pub angle_change: f64,
    /// A point is reached this close to it.
    pub goal_radius: f64,
    pub radius_range: (f64, f64),
    pub radius_change: f64,
    pub radius_adjustment_chance: f64,
    /// The circle's height over the anchor.
    pub height_offset_range: (f64, f64),
    pub height_adjustment_chance: f64,
    /// The anchor's height over the target.
    pub height_above_target_range: (f64, f64),
}

/// `minecraft:behavior.swoop_attack`: dive at the target.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct SwoopGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f64,
    /// It hits from this far around its box.
    pub damage_reach: f64,
    /// Ticks between two dives.
    pub delay_ticks: (u32, u32),
}

/// A range with its ends in order.
fn range(range: FloatRange) -> (f64, f64) {
    let (min, max) = (f64::from(range.min), f64::from(range.max));
    (min, max.max(min))
}

/// Register the gliding component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |b: body::MovementGlide| GlideMovement {
        max_turn: b.max_turn,
        start_speed: f64::from(b.start_speed),
        speed_when_turning: f64::from(b.speed_when_turning),
    })?;
    insert_infallible(builder, |b: body::BehaviorCircleAroundAnchor| {
        CircleAnchorGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            speed_multiplier: f64::from(b.speed_multiplier),
            angle_change: f64::from(b.angle_change),
            goal_radius: f64::from(b.goal_radius.max(0.0)),
            radius_range: range(b.radius_range),
            radius_change: f64::from(b.radius_change),
            radius_adjustment_chance: f64::from(b.radius_adjustment_chance),
            height_offset_range: range(b.height_offset_range),
            height_adjustment_chance: f64::from(b.height_adjustment_chance),
            height_above_target_range: range(b.height_above_target_range),
        }
    })?;
    insert_infallible(builder, |b: body::BehaviorSwoopAttack| {
        let ticks = |seconds: f32| (seconds.max(0.0) * TICKS_PER_SECOND) as u32;
        let least = ticks(b.delay_range.min);
        SwoopGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            speed_multiplier: f64::from(b.speed_multiplier),
            damage_reach: f64::from(b.damage_reach.max(0.0)),
            delay_ticks: (least, ticks(b.delay_range.max).max(least)),
        }
    })
}
