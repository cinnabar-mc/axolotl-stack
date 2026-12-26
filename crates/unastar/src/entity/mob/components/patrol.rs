//! The goals of a pillager patrol (run by `mob::ai::patrol`):
//! `minecraft:behavior.follow_target_captain`, `minecraft:behavior.hold_ground`
//! and `minecraft:behavior.move_to_random_block`.

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body::{self, EventTrigger};

use super::common::{SelfEvent, SelfEventError, insert, insert_infallible, self_event};
use super::hostile::controls;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// `minecraft:behavior.follow_target_captain` and, in the packs of 1.26.70,
/// `minecraft:behavior.follow_target_leader` with captains for leaders: the mob stays
/// with a captain (`minecraft:is_illager_captain`).
#[derive(Component, Debug, Clone, PartialEq)]
pub struct FollowCaptainGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// It walks until it is this near.
    pub follow_distance: f64,
    /// It gives a captain up that is farther away.
    pub within_radius: f64,
}

/// `minecraft:behavior.hold_ground`: the mob stands and faces its target until
/// that comes near.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct HoldGroundGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// The target is near within this many blocks.
    pub min_radius: f64,
    /// Fired on the mob then.
    pub event: Option<SelfEvent>,
    /// Mobs of its kind within this many blocks get the target and the event
    /// too.
    pub broadcast: Option<f64>,
}

/// `minecraft:behavior.move_to_random_block`: the mob walks to a far random
/// place, and then to another.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct RandomBlockGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// How far away the place is at most, on each axis.
    pub block_distance: f64,
    /// It is there this near.
    pub within_radius: f64,
}

pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |b: body::BehaviorFollowTargetCaptain| {
        FollowCaptainGoal {
            priority: b.priority,
            controls: GoalControls::MOVE,
            speed_multiplier: b.speed_multiplier,
            follow_distance: f64::from(b.follow_distance.max(0.0)),
            within_radius: f64::from(b.within_radius.max(0.0)),
        }
    })?;
    insert_infallible(builder, |b: body::BehaviorFollowTargetLeader| {
        // Another leader is not looked for yet: such a mob finds none.
        let captains = b
            .leader_filters
            .is_some_and(|filter| filter.to_string().contains("minecraft:is_illager_captain"));
        FollowCaptainGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            speed_multiplier: b.speed_multiplier,
            follow_distance: f64::from(b.follow_distance.max(0.0)),
            within_radius: if captains {
                f64::from(b.within_radius.max(0.0))
            } else {
                0.0
            },
        }
    })?;
    insert(builder, |b: body::BehaviorHoldGround| {
        let event = b.within_radius_event;
        let event = (!event.event.is_empty())
            .then(|| self_event(&EventTrigger::Trigger(event)))
            .transpose()?;
        Ok::<_, SelfEventError>(HoldGroundGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            min_radius: f64::from(b.min_radius.max(0.0)),
            event,
            broadcast: b.broadcast.then(|| f64::from(b.broadcast_range.max(0.0))),
        })
    })?;
    insert_infallible(builder, |b: body::BehaviorMoveToRandomBlock| {
        RandomBlockGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            speed_multiplier: b.speed_multiplier,
            block_distance: f64::from(b.block_distance.max(0.0)),
            within_radius: f64::from(b.within_radius.max(1.0)),
        }
    })
}
