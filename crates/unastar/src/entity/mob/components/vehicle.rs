//! Components of boats and minecarts, run by `entity::vehicle`:
//! `minecraft:inside_block_notifier`,
//! `minecraft:rail_movement`, `minecraft:rail_sensor`,
//! `minecraft:out_of_control`, `minecraft:is_stackable`,
//! `minecraft:is_collidable`, `minecraft:is_ignited` and the legacy presets
//! of `minecraft:pushable_by_entity` (whose component kind is in
//! [`super::body`]).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;
use serde_json::Value;
use thiserror::Error;
use unastar_data::actor_components::body::{self, ActorDefinitionTrigger, FilterSubject, PushMode};
use unastar_rules::filter::Filter;

use super::common::{FilterError, SelfEvent, UnknownBlock, block_entry, filter, insert};
use crate::entity::definition::flags::register_flag;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::registry::block::StateValue;

/// Why a vehicle component cannot be compiled.
#[derive(Debug, Error)]
pub enum VehicleError {
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    UnknownBlock(#[from] UnknownBlock),
    #[error("event {event} targets {target:?}; only self is supported")]
    OtherTarget {
        event: String,
        target: FilterSubject,
    },
    #[error("no state of {block} has the values {states}")]
    BlockStates { block: String, states: String },
    /// A cart looks one rail ahead, so it may not pass one in a tick.
    #[error("rail_movement max_speed {0} is not in 0..=1")]
    RailSpeed(f32),
}

impl ComponentError for VehicleError {}

/// An event the vehicle fires on itself while `filter` passes.
#[derive(Debug, Clone, PartialEq)]
pub struct FilteredEvent {
    pub event: SelfEvent,
    pub filter: Option<Filter>,
}

/// One block of `minecraft:inside_block_notifier`.
#[derive(Debug, Clone, PartialEq)]
pub struct WatchedBlock {
    pub states: Arc<[u32]>,
    pub entered: Option<FilteredEvent>,
    pub exited: Option<FilteredEvent>,
}

/// `minecraft:inside_block_notifier`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct WatchedBlocks(pub Arc<[WatchedBlock]>);

/// `minecraft:rail_movement`: the fastest it runs, in blocks a tick.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct RailMovement {
    pub max_speed: f64,
}

/// `minecraft:rail_sensor`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct RailSensor {
    /// `on_deactivate` also fires off activator rails.
    pub check_block_types: bool,
    pub eject_on_activate: bool,
    pub eject_on_deactivate: bool,
    /// Whether a rail that is on, or off, ticks the command block it carries.
    pub ticks_command_on_activate: bool,
    pub ticks_command_on_deactivate: bool,
    pub on_activate: Option<FilteredEvent>,
    pub on_deactivate: Option<FilteredEvent>,
}

/// `minecraft:out_of_control`: nobody steers it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutOfControl;

/// `minecraft:is_stackable`: it rests on and stops at others of its kind.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stackable;

/// `minecraft:is_collidable`: others stand on it and run into it
/// (`crate::entity::solid`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Collidable;

/// One `legacy_boat`, `legacy_minecart` or `none` preset of
/// `minecraft:pushable_by_entity`.
#[derive(Debug, Clone, PartialEq)]
pub struct PushPreset {
    pub filter: Option<Filter>,
    pub mode: PushMode,
    /// Centres nearer than this do not push.
    pub min_distance: f64,
    pub strength: f64,
    /// Shares of the push the vehicle and the other actor take.
    pub own_share: f64,
    pub other_share: f64,
}

/// The presets a vehicle pushes and is pushed by, the first that passes.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct PushPresets(pub Arc<[PushPreset]>);

/// The presets of a vehicle; empty for an actor without a legacy preset,
/// which is pushed as every mob is (`mob::ai::push_mobs`).
pub(super) fn push_presets(b: body::PushableByEntity) -> Result<PushPresets, VehicleError> {
    let legacy = |mode| matches!(mode, PushMode::LegacyBoat | PushMode::LegacyMinecart);
    if !b.presets.iter().any(|preset| legacy(preset.push_mode)) {
        return Ok(PushPresets(Arc::from([])));
    }
    b.presets
        .into_iter()
        .map(|preset| {
            Ok(PushPreset {
                filter: preset.filters.as_ref().map(filter).transpose()?,
                mode: preset.push_mode,
                min_distance: f64::from(preset.min_distance),
                strength: f64::from(preset.strength_multiplier),
                own_share: f64::from(preset.push_scale_self),
                other_share: f64::from(preset.push_scale_other),
            })
        })
        .collect::<Result<Vec<_>, VehicleError>>()
        .map(|presets| PushPresets(presets.into()))
}

/// Register the vehicle component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile_watched)?;
    insert(builder, |b: body::RailMovement| {
        if !(0.0..=1.0).contains(&b.max_speed) {
            return Err(VehicleError::RailSpeed(b.max_speed));
        }
        Ok(RailMovement {
            max_speed: f64::from(b.max_speed),
        })
    })?;
    insert(builder, |b: body::RailSensor| {
        Ok::<_, VehicleError>(RailSensor {
            check_block_types: b.check_block_types,
            eject_on_activate: b.eject_on_activate,
            eject_on_deactivate: b.eject_on_deactivate,
            ticks_command_on_activate: b.tick_command_block_on_activate,
            ticks_command_on_deactivate: b.tick_command_block_on_deactivate,
            on_activate: event(b.on_activate)?,
            on_deactivate: event(b.on_deactivate)?,
        })
    })?;
    builder.register(
        |_: body::OutOfControl| Ok(()),
        |_, entity| {
            entity.insert(OutOfControl);
            crate::entity::mob::ai::set_flag(entity, actor_flags::OUT_OF_CONTROL, true);
        },
        |entity| {
            entity.remove::<OutOfControl>();
            crate::entity::mob::ai::set_flag(entity, actor_flags::OUT_OF_CONTROL, false);
        },
    )?;
    builder.register(
        |_: body::IsStackable| Ok(()),
        |_, entity| {
            entity.insert(Stackable);
            crate::entity::mob::ai::set_flag(entity, actor_flags::STACKABLE, true);
        },
        |entity| {
            entity.remove::<Stackable>();
            crate::entity::mob::ai::set_flag(entity, actor_flags::STACKABLE, false);
        },
    )?;
    builder.register(
        |_: body::IsCollidable| Ok(()),
        |_, entity| {
            entity.insert(Collidable);
            crate::entity::mob::ai::set_flag(entity, actor_flags::COLLIDABLE, true);
        },
        |entity| {
            entity.remove::<Collidable>();
            crate::entity::mob::ai::set_flag(entity, actor_flags::COLLIDABLE, false);
        },
    )?;
    register_flag::<body::IsIgnited, { actor_flags::IGNITED }>(builder)
}

fn event(trigger: Option<ActorDefinitionTrigger>) -> Result<Option<FilteredEvent>, VehicleError> {
    let Some(trigger) = trigger.filter(|trigger| !trigger.event.is_empty()) else {
        return Ok(None);
    };
    if trigger.target != FilterSubject::SelfValue {
        return Err(VehicleError::OtherTarget {
            event: trigger.event,
            target: trigger.target,
        });
    }
    Ok(Some(FilteredEvent {
        event: SelfEvent(Arc::from(trigger.event.as_str())),
        filter: trigger.filters.as_ref().map(filter).transpose()?,
    }))
}

fn compile_watched(b: body::InsideBlockNotifier) -> Result<WatchedBlocks, VehicleError> {
    b.block_list
        .into_iter()
        .map(|watched| {
            let entry = block_entry(&watched.block.name)?;
            let states: Vec<u32> = (entry.min_state_id..=entry.max_state_id)
                .filter(|state| {
                    watched
                        .block
                        .states
                        .iter()
                        .all(|(name, want)| is_value(entry.state_value(*state, name), want))
                })
                .collect();
            if states.is_empty() {
                return Err(VehicleError::BlockStates {
                    states: format!("{:?}", watched.block.states),
                    block: watched.block.name,
                });
            }
            Ok(WatchedBlock {
                states: states.into(),
                entered: event(watched.entered_block_event)?,
                exited: event(watched.exited_block_event)?,
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|blocks| WatchedBlocks(blocks.into()))
}

/// Whether a block state's value is the one a definition wants.
fn is_value(found: Option<StateValue>, want: &Value) -> bool {
    match (found, want) {
        (Some(StateValue::Byte(byte)), Value::Bool(want)) => (byte != 0) == *want,
        (Some(StateValue::Int(int)), Value::Number(want)) => want.as_i64() == Some(i64::from(int)),
        (Some(StateValue::Str(text)), Value::String(want)) => text == want,
        _ => false,
    }
}
