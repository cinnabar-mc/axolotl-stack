//! What a raid asks of mobs. The goals of a raider (run by `mob::ai::raider`):
//! `minecraft:behavior.move_to_village` and `minecraft:behavior.celebrate`, and
//! `minecraft:can_join_raid`. Those of the villagers:
//! `minecraft:behavior.hide` (`mob::ai::villager`) and
//! `minecraft:behavior.celebrate_survive`. The raid itself is `mob::raid`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, EventTrigger};

use super::common::{SelfEvent, SelfEventError, insert, insert_infallible, self_event};
use super::hostile::controls;
use super::ram::TickRange;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// `minecraft:behavior.move_to_village`: the mob goes to random places of the
/// nearest village.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MoveToVillageGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// It is there this near.
    pub goal_radius: f64,
    /// Blocks within which it looks for a village; any distance without one.
    pub search_range: Option<f64>,
    /// Ticks from one place to the next.
    pub cooldown_ticks: u64,
}

/// `minecraft:behavior.celebrate`: the mob jumps and cheers for a while.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct CelebrateGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub sound: Option<Arc<str>>,
    pub duration_ticks: u64,
    pub sound_interval: TickRange,
    pub jump_interval: TickRange,
    /// Fired on the mob at the end.
    pub on_end: Option<SelfEvent>,
}

/// `minecraft:can_join_raid`: the mob joins a raid it comes near.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanJoinRaid;

/// `minecraft:behavior.hide`: an alarmed mob goes to its bed and stays there.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct HideGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// Ticks an alarm lasts.
    pub duration_ticks: u64,
    /// Ticks before it tries again when it finds no way.
    pub timeout_ticks: u64,
}

/// `minecraft:behavior.celebrate_survive`: a villager lets fireworks off after
/// a raid.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct CheerSurvivalGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub duration_ticks: u64,
    pub firework_interval: TickRange,
    pub on_end: Option<SelfEvent>,
}

/// Why a goal of a raid cannot be compiled.
#[derive(Debug, Error)]
pub enum RaidGoalError {
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error("behavior.hide poi_type {0:?} is not implemented: only bed")]
    Place(Option<body::POIType>),
}

impl ComponentError for RaidGoalError {}

pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |_: body::CanJoinRaid| CanJoinRaid)?;
    insert(builder, |b: body::BehaviorHide| {
        if b.poi_type != Some(body::POIType::Bed) {
            return Err(RaidGoalError::Place(b.poi_type));
        }
        Ok(HideGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            speed_multiplier: b.speed_multiplier,
            duration_ticks: (b.duration.max(0.0) * TICKS_PER_SECOND) as u64,
            timeout_ticks: (b.timeout_cooldown.max(0.0) * TICKS_PER_SECOND) as u64,
        })
    })?;
    insert(builder, |b: body::BehaviorCelebrateSurvive| {
        let end = b.on_celebration_end_event;
        let on_end = (!end.event.is_empty())
            .then(|| self_event(&EventTrigger::Trigger(end)))
            .transpose()?;
        Ok::<_, RaidGoalError>(CheerSurvivalGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::NONE),
            duration_ticks: (b.duration.max(0.0) * TICKS_PER_SECOND) as u64,
            firework_interval: TickRange::seconds(b.fireworks_interval),
            on_end,
        })
    })?;
    insert_infallible(builder, |b: body::BehaviorMoveToVillage| {
        MoveToVillageGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            speed_multiplier: b.speed_multiplier,
            goal_radius: f64::from(b.goal_radius.max(0.0)),
            search_range: (b.search_range > 0).then(|| f64::from(b.search_range)),
            cooldown_ticks: (b.cooldown_time.max(0.0) * TICKS_PER_SECOND) as u64,
        }
    })?;
    insert(builder, |b: body::BehaviorCelebrate| {
        let end = b.on_celebration_end_event;
        let on_end = (!end.event.is_empty())
            .then(|| self_event(&EventTrigger::Trigger(end)))
            .transpose()?;
        Ok::<_, SelfEventError>(CelebrateGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::JUMP),
            sound: b.celebration_sound.sound_name().map(Arc::from),
            duration_ticks: (b.duration.max(0.0) * TICKS_PER_SECOND) as u64,
            sound_interval: TickRange::seconds(b.sound_interval),
            jump_interval: TickRange::seconds(b.jump_interval),
            on_end,
        })
    })
}
