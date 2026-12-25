//! Components of boats and minecarts, run by `entity::vehicle`:
//! `minecraft:buoyant`, `minecraft:inside_block_notifier`,
//! `minecraft:rail_movement`, `minecraft:rail_sensor`,
//! `minecraft:out_of_control`, `minecraft:is_stackable`,
//! `minecraft:is_collidable`, `minecraft:is_ignited` and the legacy presets
//! of `minecraft:pushable_by_entity` (whose component kind is in
//! [`super::body`]).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use bevy_ecs::world::EntityWorldMut;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use serde_json::Value;
use thiserror::Error;
use unastar_data::actor_components::body::{
    self, ActorDefinitionTrigger, BuoyantMovement, FilterSubject, PushMode,
};
use unastar_rules::filter::Filter;

use super::common::{FilterError, SelfEvent, UnknownBlock, block_entry, filter, insert};
use crate::entity::definition::flags::register_flag;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::{
    ComponentCompileError, ComponentError, ComponentKindsBuilder, DefinitionError,
};
use crate::registry::BlockRegistry;
use crate::registry::block::{LiquidKind, StateValue};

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
    #[error("buoyant movement_type {0:?} is not implemented")]
    Movement(BuoyantMovement),
    #[error("buoyant names {0}, which is no liquid")]
    NotALiquid(String),
    /// A cart looks one rail ahead, so it may not pass one in a tick.
    #[error("rail_movement max_speed {0} is not in 0..=1")]
    RailSpeed(f32),
}

impl ComponentError for VehicleError {}

/// `minecraft:buoyant`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct Buoyant {
    pub gravity: bool,
    pub buoyancy: f64,
    pub floats_on_water: bool,
    pub floats_on_lava: bool,
    drag_down: f64,
    /// The `BUOYANCY_DATA` clients are sent.
    wire: Arc<str>,
}

impl Buoyant {
    pub fn floats_on(&self, liquid: LiquidKind) -> bool {
        match liquid {
            LiquidKind::Water => self.floats_on_water,
            LiquidKind::Lava => self.floats_on_lava,
        }
    }
}

/// The actor lost a [`Buoyant`] this tick; unless it has a new one, it is
/// pulled down by this many blocks a tick.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[component(storage = "SparseSet")]
pub struct BuoyancyLost(pub f64);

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

/// `minecraft:rail_sensor`. Command blocks are not implemented, so its
/// `tick_command_block_*` fields have nothing to switch.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct RailSensor {
    /// `on_deactivate` also fires off activator rails.
    pub check_block_types: bool,
    pub eject_on_activate: bool,
    pub eject_on_deactivate: bool,
    pub on_activate: Option<FilteredEvent>,
    pub on_deactivate: Option<FilteredEvent>,
}

/// `minecraft:out_of_control`: nobody steers it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutOfControl;

/// `minecraft:is_stackable`: it rests on and stops at others of its kind.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stackable;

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
    builder.register(
        |b: body::Buoyant| compile_buoyant(&b).map_err(ComponentCompileError::from),
        |buoyant: &Buoyant, entity| {
            show_buoyancy(entity, Some(&buoyant.wire));
            entity.remove::<BuoyancyLost>();
            entity.insert(buoyant.clone());
        },
        |entity| {
            if let Some(lost) = entity.take::<Buoyant>() {
                entity.insert(BuoyancyLost(lost.drag_down));
            }
            show_buoyancy(entity, None);
        },
    )?;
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
    register_flag::<body::IsCollidable, { actor_flags::COLLIDABLE }>(builder)?;
    register_flag::<body::IsIgnited, { actor_flags::IGNITED }>(builder)
}

fn show_buoyancy(entity: &mut EntityWorldMut<'_>, data: Option<&str>) {
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_byte(ids::IS_BUOYANT, i8::from(data.is_some()));
        if let Some(data) = data {
            metadata.set_string(ids::BUOYANCY_DATA, data);
        }
    }
}

fn compile_buoyant(b: &body::Buoyant) -> Result<Buoyant, VehicleError> {
    if b.movement_type == BuoyantMovement::Bobbing {
        return Err(VehicleError::Movement(b.movement_type));
    }
    let registry = BlockRegistry::vanilla();
    let (mut water, mut lava) = (false, false);
    for name in &b.liquid_blocks {
        let state = block_entry(name)?.default_state_id;
        match registry.liquid_state(state).map(|liquid| liquid.kind) {
            Some(LiquidKind::Water) => water = true,
            Some(LiquidKind::Lava) => lava = true,
            None => return Err(VehicleError::NotALiquid(name.clone())),
        }
    }
    Ok(Buoyant {
        gravity: b.apply_gravity,
        buoyancy: f64::from(b.base_buoyancy),
        floats_on_water: water,
        floats_on_lava: lava,
        drag_down: f64::from(b.drag_down_on_buoyancy_removed),
        wire: Arc::from(buoyancy_data(b)),
    })
}

/// The JSON of `BUOYANCY_DATA`, byte for byte as BDS 1.26.51 sends the
/// boat's (`mob/tests/vehicles.rs::vehicles_spawn_as_bds_sends_them`).
fn buoyancy_data(b: &body::Buoyant) -> String {
    let liquids: Vec<String> = b
        .liquid_blocks
        .iter()
        .map(|name| Value::from(name.as_str()).to_string())
        .collect();
    let movement = match b.movement_type {
        BuoyantMovement::Waves => "waves",
        BuoyantMovement::Bobbing => "bobbing",
        BuoyantMovement::None => "none",
    };
    format!(
        "{{\"apply_gravity\":{},\"base_buoyancy\":{},\"big_wave_probability\":{},\
         \"big_wave_speed\":{},\"can_auto_step_from_liquid\":{},\
         \"drag_down_on_buoyancy_removed\":{},\"liquid_blocks\":[{}],\
         \"movement_type\":\"{movement}\"}}\n",
        b.apply_gravity,
        json_number(b.base_buoyancy),
        json_number(b.big_wave_probability),
        json_number(b.big_wave_speed),
        b.can_auto_step_from_liquid,
        json_number(b.drag_down_on_buoyancy_removed),
        liquids.join(","),
    )
}

/// `value` as BDS writes it: its `f64` in 16 significant digits, without the
/// zeros at the end but one after the point (0.03 is 0.02999999932944775).
fn json_number(value: f32) -> String {
    let value = f64::from(value);
    let magnitude = if value == 0.0 {
        0
    } else {
        value.abs().log10().floor() as i32
    };
    let decimals = usize::try_from(15 - magnitude).unwrap_or(1).max(1);
    let digits = format!("{value:.decimals$}");
    let digits = digits.trim_end_matches('0');
    if digits.ends_with('.') {
        format!("{digits}0")
    } else {
        digits.to_owned()
    }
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
