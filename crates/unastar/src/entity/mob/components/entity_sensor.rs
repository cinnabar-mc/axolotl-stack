//! `minecraft:entity_sensor`: events fired by how many nearby actors pass a
//! filter (the armadillo's threats), run by `mob::life::entity_sensor`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body;
use unastar_rules::filter::Filter;

use super::common::{FilterError, SelfEvent, SelfEventError, filter, self_event};
use crate::entity::definition::{
    ComponentCompileError, ComponentError, ComponentKindsBuilder, DefinitionError,
};
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Why a `minecraft:entity_sensor` body cannot be compiled.
#[derive(Debug, Error)]
pub enum EntitySensorError {
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
}

impl ComponentError for EntitySensorError {}

/// The farthest a subsensor looks, whatever a definition asks for.
const MAX_RANGE: f64 = 64.0;

/// One subsensor.
#[derive(Debug, Clone, PartialEq)]
pub struct Subsensor {
    pub event: SelfEvent,
    pub filter: Filter,
    /// Half extents of the area looked at, added to the mob's own box when
    /// the sensor's range is relative.
    pub range: DVec3,
    pub y_offset: f64,
    pub minimum: usize,
    /// `None`: no maximum.
    pub maximum: Option<usize>,
    pub require_all: bool,
    /// Ticks from one look to the next.
    pub interval: u64,
}

/// `minecraft:entity_sensor`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct EntitySensorConfig {
    pub players_only: bool,
    pub relative_range: bool,
    pub subsensors: Arc<[Subsensor]>,
}

/// The server tick each subsensor looks again at.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct EntitySensorClock(pub Box<[u64]>);

/// Register the entity sensor kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::EntitySensor| compile(b).map_err(ComponentCompileError::from),
        |config: &EntitySensorConfig, entity| {
            let clock = vec![0; config.subsensors.len()].into_boxed_slice();
            entity.insert((config.clone(), EntitySensorClock(clock)));
        },
        |entity| {
            entity.remove::<(EntitySensorConfig, EntitySensorClock)>();
        },
    )
}

fn compile(b: body::EntitySensor) -> Result<EntitySensorConfig, EntitySensorError> {
    let subsensors = b
        .subsensors
        .into_iter()
        .map(|sensor| {
            let [horizontal, vertical] = sensor
                .range
                .map(|range| f64::from(range).clamp(0.0, MAX_RANGE));
            Ok(Subsensor {
                event: self_event(&sensor.event)?,
                filter: match &sensor.event_filters {
                    Some(json) => filter(json)?,
                    None => Filter::always(),
                },
                range: DVec3::new(horizontal, vertical, horizontal),
                y_offset: f64::from(sensor.y_offset),
                minimum: usize::try_from(sensor.minimum_count).unwrap_or(0),
                maximum: usize::try_from(sensor.maximum_count).ok(),
                require_all: sensor.require_all,
                // On top of the one-tick delay every subsensor has.
                interval: 1 + (sensor.cooldown.max(0.0) * TICKS_PER_SECOND) as u64,
            })
        })
        .collect::<Result<Vec<_>, EntitySensorError>>()?;
    Ok(EntitySensorConfig {
        players_only: b.find_players_only,
        relative_range: b.relative_range,
        subsensors: subsensors.into(),
    })
}
