//! `minecraft:scheduler`: events that follow each other as their filters
//! begin to pass (run by `mob::life::scheduler`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, FloatRange};
use unastar_rules::filter::Filter;

use super::common::{FilterError, SelfEvent, filter};
use super::ram::TickRange;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};

/// Why a `minecraft:scheduler` body cannot be compiled.
#[derive(Debug, Error)]
pub enum SchedulerError {
    #[error("scheduled event {0} targets another actor; only self is supported")]
    OtherTarget(String),
    #[error(transparent)]
    Filter(#[from] FilterError),
}

impl ComponentError for SchedulerError {}

/// `minecraft:scheduler`: the first event whose filter passes is on.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SchedulerConfig {
    pub events: Arc<[(Filter, SelfEvent)]>,
    /// Ticks between an event's turn and its firing.
    pub delay: TickRange,
}

/// Where a mob is in its schedule.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Schedule {
    /// The event that is on.
    pub current: Option<usize>,
    /// The tick it fires; `None` once it did.
    pub fires_at: Option<u64>,
}

/// Register the scheduler kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Scheduler| Ok(compile(b)?),
        |config: &SchedulerConfig, entity| {
            entity.insert((config.clone(), Schedule::default()));
        },
        |entity| {
            entity.remove::<(SchedulerConfig, Schedule)>();
        },
    )
}

fn compile(b: body::Scheduler) -> Result<SchedulerConfig, SchedulerError> {
    let events = b
        .scheduled_events
        .iter()
        .map(|trigger| {
            if trigger.target != body::FilterSubject::SelfValue {
                return Err(SchedulerError::OtherTarget(trigger.event.clone()));
            }
            let passes = match &trigger.filters {
                Some(json) => filter(json)?,
                None => Filter::always(),
            };
            Ok((passes, SelfEvent(Arc::from(trigger.event.as_str()))))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(SchedulerConfig {
        events: events.into(),
        delay: TickRange::seconds(FloatRange {
            min: b.min_delay_secs,
            max: b.max_delay_secs,
        }),
    })
}
