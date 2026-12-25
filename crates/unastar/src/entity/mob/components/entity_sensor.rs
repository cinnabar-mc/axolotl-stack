//! `minecraft:entity_sensor` and `minecraft:mob_effect`: what a mob does to,
//! or because of, the actors near it (run by `mob::ai::entity_sensor`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, MobEffectTime};
use unastar_rules::filter::Filter;

use super::common::{FilterError, SelfEvent, SelfEventError, filter, insert, self_event};
use crate::entity::components::EffectType;
use crate::entity::definition::{
    ComponentCompileError, ComponentError, ComponentKindsBuilder, DefinitionError,
};
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Why a nearby-actor component cannot be compiled.
#[derive(Debug, Error)]
pub enum EntitySensorError {
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error("mob_effect names no effect {0:?}")]
    UnknownEffect(String),
    #[error("mob_effect effect_time {0:?} is not implemented")]
    EffectTime(String),
}

impl ComponentError for EntitySensorError {}

/// Whole ticks in `seconds` (fractions dropped, negative is none).
fn ticks(seconds: f32) -> u32 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as u32
}

/// One sensor of `minecraft:entity_sensor`.
#[derive(Debug, Clone, PartialEq)]
pub struct Subsensor {
    pub event: SelfEvent,
    pub filter: Filter,
    pub minimum: usize,
    /// `None`: no upper bound.
    pub maximum: Option<usize>,
    /// Reach in blocks: horizontal, vertical.
    pub range: (f64, f64),
    pub require_all: bool,
    pub y_offset: f64,
    /// Ticks after a sense before the next one, on top of the sensor's own
    /// tick.
    pub cooldown_ticks: u32,
}

/// `minecraft:entity_sensor`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct EntitySensorConfig {
    pub players_only: bool,
    /// The reach is added to the actor's own half width and height.
    pub relative_range: bool,
    pub subsensors: Arc<[Subsensor]>,
}

/// The server tick each subsensor may sense again, for the sensors that
/// author a cooldown.
#[derive(Component, Debug, Clone, PartialEq, Eq, Default)]
#[component(storage = "SparseSet")]
pub struct EntitySensorClock(pub Vec<u64>);

/// `minecraft:mob_effect`: matching actors whose box comes within `range` of
/// the mob's box get `effect`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct EffectAuraConfig {
    pub effect: EffectType,
    pub range: f64,
    pub duration_ticks: u32,
    pub cooldown_ticks: u32,
    pub ambient: bool,
    pub filter: Filter,
}

/// The server tick before which an effect aura gives nothing.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct EffectAuraCooldown(pub u64);

fn authored_filter(json: &Option<serde_json::Value>) -> Result<Filter, FilterError> {
    json.as_ref().map_or_else(|| Ok(Filter::always()), filter)
}

fn compile_sensor(b: body::EntitySensor) -> Result<EntitySensorConfig, EntitySensorError> {
    let subsensors = b
        .subsensors
        .iter()
        .map(|sensor| {
            Ok(Subsensor {
                event: self_event(&sensor.event)?,
                filter: authored_filter(&sensor.event_filters)?,
                minimum: usize::try_from(sensor.minimum_count).unwrap_or(0),
                maximum: usize::try_from(sensor.maximum_count).ok(),
                range: (
                    f64::from(sensor.range[0].max(0.0)),
                    f64::from(sensor.range[1].max(0.0)),
                ),
                require_all: sensor.require_all,
                y_offset: f64::from(sensor.y_offset),
                cooldown_ticks: ticks(sensor.cooldown),
            })
        })
        .collect::<Result<Vec<_>, EntitySensorError>>()?;
    Ok(EntitySensorConfig {
        players_only: b.find_players_only,
        relative_range: b.relative_range,
        subsensors: subsensors.into(),
    })
}

fn compile_aura(b: body::MobEffect) -> Result<EffectAuraConfig, EntitySensorError> {
    let duration_ticks = match b.effect_time {
        MobEffectTime::Seconds(seconds) => ticks(seconds),
        MobEffectTime::Named(name) => return Err(EntitySensorError::EffectTime(name)),
    };
    Ok(EffectAuraConfig {
        effect: EffectType::from_name(&b.mob_effect)
            .ok_or(EntitySensorError::UnknownEffect(b.mob_effect))?,
        range: f64::from(b.effect_range.max(0.0)),
        duration_ticks,
        cooldown_ticks: ticks(b.cooldown_time),
        ambient: b.ambient,
        filter: authored_filter(&b.entity_filter)?,
    })
}

/// Register the nearby-actor component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::EntitySensor| compile_sensor(b).map_err(ComponentCompileError::from),
        |config: &EntitySensorConfig, entity| {
            entity.insert(config.clone());
        },
        |entity| {
            entity.remove::<(EntitySensorConfig, EntitySensorClock)>();
        },
    )?;
    insert(builder, compile_aura)
}
