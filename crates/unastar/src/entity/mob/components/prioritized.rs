//! `minecraft:behavior.nearest_prioritized_attackable_target` (run by
//! `mob::ai::prioritized`): the nearest target of the most important
//! `entity_types` priority.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body::{
    self, BehaviorNearestAttackableTarget, EntityTypes, FloatRange, MobDescriptor,
};

use super::common::insert;
use super::hostile::{
    HostileError, NearestAttackableTargetGoal, compile_nearest_attackable_target,
};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};

/// Why the body cannot be compiled.
#[derive(Debug, thiserror::Error)]
pub enum PrioritizedError {
    #[error("nearest_prioritized_attackable_target entry cooldown is not implemented")]
    Cooldown,
    #[error("nearest_prioritized_attackable_target has no entity_types")]
    NoEntries,
    #[error(transparent)]
    Target(#[from] HostileError),
}

impl ComponentError for PrioritizedError {}

/// `minecraft:behavior.nearest_prioritized_attackable_target`: one
/// nearest-target goal per authored priority, the lowest (most important)
/// first.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct PrioritizedTargetGoal {
    pub priority: i32,
    pub tiers: Arc<[NearestAttackableTargetGoal]>,
}

/// Register the kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile)
}

fn compile(
    b: body::BehaviorNearestPrioritizedAttackableTarget,
) -> Result<PrioritizedTargetGoal, PrioritizedError> {
    let entries: &[MobDescriptor] = match &b.entity_types {
        EntityTypes::List(list) => list,
        EntityTypes::MobDescriptor(one) => std::slice::from_ref(one),
    };
    if entries.iter().any(|entry| entry.cooldown > 0) {
        return Err(PrioritizedError::Cooldown);
    }
    let mut priorities: Vec<i32> = entries.iter().map(|entry| entry.priority).collect();
    priorities.sort_unstable();
    priorities.dedup();
    if priorities.is_empty() {
        return Err(PrioritizedError::NoEntries);
    }
    // What this goal does not author has the published defaults of
    // `behavior.nearest_attackable_target`.
    let defaults: BehaviorNearestAttackableTarget = serde_json::from_value(serde_json::json!({}))
        .expect("every field of the goal has a published default");
    let interval = b.attack_interval as f32;
    let tiers = priorities
        .into_iter()
        .map(|priority| {
            compile_nearest_attackable_target(BehaviorNearestAttackableTarget {
                priority: b.priority,
                attack_interval: FloatRange {
                    min: interval,
                    max: interval,
                },
                attack_owner: b.hurt_owner,
                entity_types: EntityTypes::List(
                    entries
                        .iter()
                        .filter(|entry| entry.priority == priority)
                        .cloned()
                        .collect(),
                ),
                must_reach: b.must_reach,
                must_see: b.must_see,
                must_see_forget_duration: b.must_see_forget_duration,
                persist_time: b.persist_time,
                reselect_targets: b.reselect_targets,
                scan_interval: b.scan_interval,
                set_persistent: b.set_persistent,
                target_search_height: b.target_search_height,
                within_radius: b.within_radius,
                ..defaults.clone()
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(PrioritizedTargetGoal {
        priority: b.priority,
        tiers: tiers.into(),
    })
}
