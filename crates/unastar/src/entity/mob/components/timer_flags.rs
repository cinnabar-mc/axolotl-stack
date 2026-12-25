//! `minecraft:behavior.timer_flag_1`, `_2` and `_3`: goals that only wait,
//! show their actor flag while they run and fire an event at each end (the
//! armadillo peeking out of its shell). Run by `mob::ai::timer_flags`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{
    self, ActorDefinitionTrigger, EventTrigger, FloatRange, GoalsControlFlags,
};

use super::common::{SelfEvent, SelfEventError, insert, self_event};
use super::hostile::controls;
use super::ram::TickRange;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// Why a timer flag body cannot be compiled.
#[derive(Debug, Error)]
pub enum TimerFlagError {
    #[error(transparent)]
    Event(#[from] SelfEventError),
}

impl ComponentError for TimerFlagError {}

/// What the three timer flag goals share.
#[derive(Debug, Clone, PartialEq)]
pub struct TimerFlagConfig {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Ticks before the goal may run, the first time too.
    pub cooldown: TickRange,
    pub duration: TickRange,
    pub on_start: Option<SelfEvent>,
    pub on_end: Option<SelfEvent>,
}

/// `minecraft:behavior.timer_flag_<SLOT + 1>`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct TimerFlagGoal<const SLOT: usize>(pub Arc<TimerFlagConfig>);

/// Register the three timer flag goal kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, |b: body::BehaviorTimerFlag1| {
        compile::<0>(
            b.priority,
            &b.control_flags,
            [b.cooldown_range, b.duration_range],
            [b.on_start, b.on_end],
        )
    })?;
    insert(builder, |b: body::BehaviorTimerFlag2| {
        compile::<1>(
            b.priority,
            &b.control_flags,
            [b.cooldown_range, b.duration_range],
            [b.on_start, b.on_end],
        )
    })?;
    insert(builder, |b: body::BehaviorTimerFlag3| {
        compile::<2>(
            b.priority,
            &b.control_flags,
            [b.cooldown_range, b.duration_range],
            [b.on_start, b.on_end],
        )
    })
}

fn compile<const SLOT: usize>(
    priority: i32,
    flags: &[GoalsControlFlags],
    [cooldown, duration]: [FloatRange; 2],
    [on_start, on_end]: [ActorDefinitionTrigger; 2],
) -> Result<TimerFlagGoal<SLOT>, TimerFlagError> {
    let event = |trigger: ActorDefinitionTrigger| {
        (!trigger.event.is_empty())
            .then(|| self_event(&EventTrigger::Trigger(trigger)))
            .transpose()
    };
    Ok(TimerFlagGoal(Arc::new(TimerFlagConfig {
        priority,
        controls: controls(flags, GoalControls::NONE),
        cooldown: TickRange::seconds(cooldown),
        duration: TickRange::seconds(duration),
        on_start: event(on_start)?,
        on_end: event(on_end)?,
    })))
}
