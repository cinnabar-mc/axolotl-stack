//! `minecraft:behavior.use_kinetic_weapon` (`mob::ai::spear`): how a mob charges
//! with a spear in its hand.

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body;

use super::common::insert_infallible;
use super::hostile::controls;
use super::ram::TickRange;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// The farthest a mob goes back before it charges again, whatever a pack authors.
const MAX_RETREAT: f32 = 32.0;

/// `minecraft:behavior.use_kinetic_weapon`. How often it searches a path and its
/// field of view are not read: it looks at its target all the time.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct UseKineticWeaponGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// The spear is raised this near to the target.
    pub approach_distance: f64,
    pub speed: f32,
    /// How far it goes back, from and to, beyond the middle of the spear's reach:
    /// to run again with the spear still up, and to rest.
    pub reposition: (f64, f64),
    pub reposition_speed: f32,
    pub rest: (f64, f64),
    pub rest_speed: f32,
    /// Ticks of the rest.
    pub cooldown: u64,
    /// Times the item's reach and its least speeds.
    pub reach_multiplier: f64,
    pub min_speed_multiplier: f64,
    /// The mob needs not see its target.
    pub track_target: bool,
}

/// Register the goal's component kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |b: body::BehaviorUseKineticWeapon| {
        let range = |min: f32, max: f32| {
            let min = min.clamp(0.0, MAX_RETREAT);
            (f64::from(min), f64::from(max.clamp(min, MAX_RETREAT)))
        };
        let seconds = |seconds: f32| {
            let range = body::FloatRange {
                min: seconds,
                max: seconds,
            };
            u64::from(TickRange::seconds(range).min)
        };
        UseKineticWeaponGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            approach_distance: f64::from(b.approach_distance.max(0.0)),
            speed: b.speed_multiplier,
            reposition: range(b.reposition_distance.min, b.reposition_distance.max),
            reposition_speed: b.reposition_speed_multiplier,
            rest: range(b.cooldown_distance.min, b.cooldown_distance.max),
            rest_speed: b.cooldown_speed_multiplier,
            cooldown: seconds(b.cooldown_time),
            reach_multiplier: f64::from(b.weapon_reach_multiplier.max(0.0)),
            min_speed_multiplier: f64::from(b.weapon_min_speed_multiplier.max(0.0)),
            track_target: b.track_target,
        }
    })
}
