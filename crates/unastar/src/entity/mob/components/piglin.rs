//! The piglin's components: `minecraft:admire_item` and `minecraft:barter`
//! with their goals (run by `mob::ai::{admire, barter}`),
//! `minecraft:behavior.charge_held_item` (`mob::ai::crossbow`),
//! `minecraft:block_sensor` (`mob::life::block_sensor`),
//! `minecraft:celebrate_hunt` (`mob::life::celebrate`),
//! `minecraft:inventory` (`mob::gear::inventory`) and
//! `minecraft:annotation.open_door`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use thiserror::Error;
use unastar_data::actor_components::body::{
    self, ActorDefinitionTrigger, EventTrigger, ItemDescriptor, ValueOrRange,
};
use unastar_rules::filter::Filter;

use super::common::{
    FilterError, ItemMatcher, ItemNameError, SelfEvent, SelfEventError, UnknownBlock,
    UnknownLootTable, block_entry, filter, insert, loot_table, self_event,
};
use super::hostile::controls;
use crate::entity::definition::flags::register_flag;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;
use crate::entity::mob::gear::inventory::MobInventory;

/// Why one of the piglin's bodies cannot be compiled.
#[derive(Debug, Error)]
pub enum PiglinError {
    #[error(transparent)]
    Table(#[from] UnknownLootTable),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Item(#[from] ItemNameError),
    #[error(transparent)]
    Block(#[from] UnknownBlock),
    #[error("charge item {0:?} is not an item name")]
    ChargeItem(ItemDescriptor),
    #[error("block_sensor sources are not implemented")]
    BlockSources,
    #[error("inventory {0} is not implemented")]
    Inventory(&'static str),
}

impl ComponentError for PiglinError {}

/// `minecraft:admire_item`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdmireItemConfig {
    /// How long the mob looks at an item.
    pub ticks: u64,
    /// The mob admires nothing this long after an actor hurt it.
    pub hurt_ticks: u64,
}

/// `minecraft:behavior.admire_item`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct AdmireItemGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub sound: Option<Arc<str>>,
    /// Seconds between two sounds.
    pub sound_interval: (f32, f32),
    pub on_start: Option<SelfEvent>,
    pub on_stop: Option<SelfEvent>,
}

/// `minecraft:barter`: the table (loot registry key) a trade rolls. Its
/// `cooldown_after_being_attacked` is not kept: a hurt mob admires no
/// currency for as long, so no trade can start.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct BarterConfig {
    pub table: Arc<str>,
}

/// `minecraft:behavior.barter`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct BarterGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
}

/// `minecraft:behavior.charge_held_item`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ChargeHeldItemGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// What the weapon is charged with. The mob needs none in its
    /// inventory: vanilla piglins and pillagers carry no arrows.
    pub items: Arc<[ItemMatcher]>,
}

/// `minecraft:block_sensor`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct BlockSensorConfig {
    pub radius: f64,
    pub on_break: Arc<[BrokenBlocks]>,
}

/// One `on_break` entry: the listed blocks' states, lowest and highest id,
/// and the event their break fires.
#[derive(Debug, Clone, PartialEq)]
pub struct BrokenBlocks {
    pub blocks: Vec<(u32, u32)>,
    pub event: SelfEvent,
}

/// `minecraft:celebrate_hunt`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct CelebrateHuntConfig {
    /// Evaluated with the killed actor as `self`.
    pub targets: Filter,
    pub broadcast: bool,
    pub radius: f64,
    pub ticks: u64,
    pub sound: Option<Arc<str>>,
    /// Seconds between two sounds.
    pub sound_interval: (f32, f32),
}

/// The most slots a mob's inventory may have; vanilla's largest has 27.
const MAX_INVENTORY_SLOTS: i32 = 64;

/// `CONTAINER_TYPE` actor data of an inventory without a screen (BDS 1.26.51
/// piglin summon).
const CONTAINER_TYPE_NONE: i8 = -9;

/// Register the piglin's kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    // BDS 1.26.51's piglin and piglin brute summons carry DOOR_OPENER.
    register_flag::<body::AnnotationOpenDoor, { actor_flags::DOOR_OPENER }>(builder)?;
    insert(builder, |b: body::AdmireItem| {
        Ok::<_, PiglinError>(AdmireItemConfig {
            ticks: seconds(b.duration),
            hurt_ticks: seconds(b.cooldown_after_being_attacked),
        })
    })?;
    insert(builder, |b: body::BehaviorAdmireItem| {
        Ok::<_, PiglinError>(AdmireItemGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            sound: (!b.admire_item_sound.is_empty()).then(|| Arc::from(b.admire_item_sound)),
            sound_interval: (b.sound_interval.min, b.sound_interval.max),
            on_start: optional(b.on_admire_item_start)?,
            on_stop: optional(b.on_admire_item_stop)?,
        })
    })?;
    insert(builder, |b: body::Barter| {
        Ok::<_, PiglinError>(BarterConfig {
            table: loot_table(&b.barter_table)?,
        })
    })?;
    insert(builder, |b: body::BehaviorBarter| {
        Ok::<_, PiglinError>(BarterGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::NONE),
        })
    })?;
    insert(builder, |b: body::BehaviorChargeHeldItem| {
        let items = b
            .items
            .iter()
            .map(|item| match item {
                ItemDescriptor::String(name) => Ok(ItemMatcher::parse(name)?),
                other => Err(PiglinError::ChargeItem(other.clone())),
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, PiglinError>(ChargeHeldItemGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::NONE),
            items: items.into(),
        })
    })?;
    insert(builder, compile_block_sensor)?;
    insert(builder, compile_celebrate_hunt)?;
    builder.register(
        |b: body::Inventory| Ok(compile_inventory(&b)?),
        |empty: &MobInventory, entity| {
            if !entity.contains::<MobInventory>() {
                entity.insert(empty.clone());
            }
            if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
                metadata.set_byte(ids::CONTAINER_TYPE, CONTAINER_TYPE_NONE);
                metadata.set_int(ids::CONTAINER_SIZE, empty.size() as i32);
            }
        },
        |entity| {
            entity.remove::<MobInventory>();
        },
    )
}

fn seconds(seconds: i32) -> u64 {
    seconds.max(0) as u64 * TICKS_PER_SECOND as u64
}

fn optional(trigger: ActorDefinitionTrigger) -> Result<Option<SelfEvent>, SelfEventError> {
    (!trigger.event.is_empty())
        .then(|| self_event(&EventTrigger::Trigger(trigger)))
        .transpose()
}

fn compile_block_sensor(b: body::BlockSensor) -> Result<BlockSensorConfig, PiglinError> {
    if b.sources.is_some() {
        return Err(PiglinError::BlockSources);
    }
    let on_break = b
        .on_break
        .iter()
        .map(|entry| {
            let blocks = entry
                .block_list
                .iter()
                .map(|name| block_entry(name).map(|e| (e.min_state_id, e.max_state_id)))
                .collect::<Result<_, _>>()?;
            Ok(BrokenBlocks {
                blocks,
                event: SelfEvent(Arc::from(entry.on_block_broken.as_str())),
            })
        })
        .collect::<Result<Vec<_>, UnknownBlock>>()?;
    Ok(BlockSensorConfig {
        radius: f64::from(b.sensor_radius.max(0.0)),
        on_break: on_break.into(),
    })
}

fn compile_celebrate_hunt(b: body::CelebrateHunt) -> Result<CelebrateHuntConfig, PiglinError> {
    let sound_interval = match b.sound_interval {
        None => (0.0, 0.0),
        Some(ValueOrRange::Value(value)) => (value, value),
        Some(ValueOrRange::Range(range)) => (range.range_min, range.range_max),
    };
    Ok(CelebrateHuntConfig {
        targets: match &b.celebration_targets {
            Some(json) => filter(json)?,
            None => Filter::always(),
        },
        broadcast: b.broadcast,
        radius: f64::from(b.radius.max(0.0)),
        ticks: seconds(b.duration),
        sound: b.celebrate_sound.map(Arc::from),
        sound_interval,
    })
}

fn compile_inventory(b: &body::Inventory) -> Result<MobInventory, PiglinError> {
    if b.container_type != "none" {
        return Err(PiglinError::Inventory("container_type"));
    }
    if b.can_be_siphoned_from {
        return Err(PiglinError::Inventory("can_be_siphoned_from"));
    }
    if b.additional_slots_per_strength != 0 {
        return Err(PiglinError::Inventory("additional_slots_per_strength"));
    }
    if !(0..=MAX_INVENTORY_SLOTS).contains(&b.inventory_size) {
        return Err(PiglinError::Inventory("inventory_size"));
    }
    Ok(MobInventory::new(b.inventory_size as usize, b.private))
}
