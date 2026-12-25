//! The wither's goals: `minecraft:behavior.wither_target_highest_damage`,
//! `minecraft:behavior.wither_random_attack_pos_goal` and
//! `minecraft:behavior.look_at_target` (run by `mob::ai::wither`).

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body;

use super::common::{insert, insert_infallible};
use super::goals::LookAtPlayerGoal;
use super::hostile::{HostileError, TargetGoalBase, controls, retaliation_entries};
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// `minecraft:behavior.wither_target_highest_damage`: attack whoever hurt the
/// mob most. As for `behavior.hurt_by_target`, no `entity_types` means anyone.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct HighestDamageGoal {
    pub base: TargetGoalBase,
}

/// `minecraft:behavior.wither_random_attack_pos_goal`: shoot skulls, also at
/// random points.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct WitherSkullsGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
}

/// `minecraft:behavior.look_at_target`: the [`LookAtPlayerGoal`] rules over
/// the mob's target.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct LookAtTargetGoal(pub LookAtPlayerGoal);

/// Register the wither's goal kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, |b: body::BehaviorWitherTargetHighestDamage| {
        Ok::<_, HostileError>(HighestDamageGoal {
            base: TargetGoalBase {
                priority: b.priority,
                entries: retaliation_entries(&b.entity_types)?,
                attack_owner: false,
                must_reach: false,
                must_see: false,
                must_see_forget_ticks: 0,
                persist_ticks: 0,
            },
        })
    })?;
    insert_infallible(builder, |b: body::BehaviorWitherRandomAttackPosGoal| {
        WitherSkullsGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::NONE),
        }
    })?;
    insert_infallible(builder, |b: body::BehaviorLookAtTarget| {
        LookAtTargetGoal(LookAtPlayerGoal {
            priority: b.priority,
            look_distance: b.look_distance,
            probability: b.probability,
            half_angle_horizontal: b.angle_of_view_horizontal as f32 / 2.0,
            half_angle_vertical: b.angle_of_view_vertical as f32 / 2.0,
            look_ticks: (
                (b.look_time.min * 20.0) as i32,
                (b.look_time.max * 20.0) as i32,
            ),
        })
    })
}
