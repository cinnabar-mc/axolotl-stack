//! What a cat does for its owner's night: `minecraft:behavior.pet_sleep_with_owner`,
//! `minecraft:on_wake_with_owner` and the morning gift,
//! `minecraft:behavior.drop_item_for` (run by `mob::ai::pet_night`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body::{self, ActorDefinitionTrigger, EventTrigger};

use super::common::{
    SelfEvent, SelfEventError, UnknownLootTable, insert, insert_infallible, loot_table, self_event,
};
use super::goals::GoalBase;
use super::hostile::{HostileError, TargetEntry, controls, entries};
use super::village_walks::vector;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Why one of these bodies cannot be compiled.
#[derive(Debug, Error)]
pub enum PetNightError {
    #[error(transparent)]
    Loot(#[from] UnknownLootTable),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error(transparent)]
    Targets(#[from] HostileError),
}

impl ComponentError for PetNightError {}

/// `minecraft:behavior.pet_sleep_with_owner`: the pet lies down by its sleeping
/// owner.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SleepWithOwnerGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    /// How far above or below it the bed may be.
    pub height: f64,
    /// It lies down this near the bed.
    pub radius: f64,
}

/// `minecraft:on_wake_with_owner`: fired on a pet that lay by its owner when the
/// owner wakes.
#[derive(Component, Debug, Clone)]
pub struct WakesWithOwner(pub SelfEvent);

/// `minecraft:behavior.drop_item_for`: the mob brings somebody a present.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct DropItemForGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    /// Who gets it.
    pub entries: Arc<[TargetEntry]>,
    /// How far from the mob they are.
    pub area: DVec3,
    /// It drops the item this near them.
    pub offers_at: f64,
    /// Ticks it stands there first.
    pub wait_ticks: u64,
    pub cooldown_ticks: u64,
    pub loot: Arc<str>,
    pub chance: f32,
    /// The part of the day it does so, `0.0..1.0` from noon on.
    pub hours: (f32, f32),
    /// Fired on the mob whether anything dropped or not.
    pub on_drop: Option<SelfEvent>,
}

fn ticks(seconds: f32) -> u64 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as u64
}

fn compile_gift(b: body::BehaviorDropItemFor) -> Result<DropItemForGoal, PetNightError> {
    let event = &b.on_drop_attempt;
    Ok(DropItemForGoal {
        base: GoalBase {
            priority: b.priority,
            speed_multiplier: b.speed_multiplier,
        },
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        entries: entries(&b.entity_types)?,
        area: vector(&b.target_range),
        offers_at: f64::from(b.offering_distance.max(b.goal_radius)),
        wait_ticks: ticks(b.seconds_before_pickup),
        cooldown_ticks: ticks(b.cooldown).max(1),
        loot: loot_table(&b.loot_table)?,
        chance: b.drop_item_chance.clamp(0.0, 1.0),
        hours: (b.time_of_day_range.min, b.time_of_day_range.max),
        on_drop: (!event.event.is_empty())
            .then(|| self_event(&EventTrigger::Trigger(event.clone())))
            .transpose()?,
    })
}

/// Register the component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |b: body::BehaviorPetSleepWithOwner| {
        SleepWithOwnerGoal {
            base: GoalBase {
                priority: b.priority,
                speed_multiplier: b.speed_multiplier,
            },
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            height: f64::from(b.search_height.max(0)),
            radius: f64::from(b.goal_radius),
        }
    })?;
    insert(builder, |b: body::OnWakeWithOwner| {
        let trigger = ActorDefinitionTrigger {
            event: b.event,
            filters: b.filters,
            target: b.target,
        };
        self_event(&EventTrigger::Trigger(trigger)).map(WakesWithOwner)
    })?;
    insert(builder, compile_gift)
}
