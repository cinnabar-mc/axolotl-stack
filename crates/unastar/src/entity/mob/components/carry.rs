//! `minecraft:behavior.take_block` and `minecraft:behavior.place_block`
//! (run by `mob::ai::carry`): the enderman picks blocks up and puts them
//! down again.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{
    self, BlockDescriptor, CompoundProxy, EventTrigger, IntRange,
};
use unastar_rules::filter::Filter;

use super::common::{
    FilterError, SelfEvent, SelfEventError, UnknownBlock, block_entry, filter, insert, self_event,
};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::registry::block::{BlockEntry, StateValue};

/// The blocks a carry goal accepts, as the state ranges of the blocks it
/// names; empty accepts every block.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CarryBlocks(Arc<[(u32, u32)]>);

impl CarryBlocks {
    /// Whether block state `state` is one of these blocks.
    pub fn contains(&self, state: u32) -> bool {
        self.0.is_empty()
            || self
                .0
                .iter()
                .any(|&(min, max)| (min..=max).contains(&state))
    }
}

fn states(entry: &BlockEntry) -> (u32, u32) {
    (entry.min_state_id, entry.max_state_id)
}

/// An offset range around the feet block, inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OffsetRange {
    pub min: i32,
    pub max: i32,
}

impl From<IntRange> for OffsetRange {
    fn from(range: IntRange) -> Self {
        Self {
            min: range.min.min(range.max),
            max: range.min.max(range.max),
        }
    }
}

/// `minecraft:behavior.take_block`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct TakeBlockGoal {
    pub priority: i32,
    /// The roll each tick.
    pub chance: f32,
    pub blocks: CarryBlocks,
    pub xz: OffsetRange,
    pub y: OffsetRange,
    pub griefing: bool,
    pub line_of_sight: bool,
}

/// `minecraft:behavior.place_block`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct PlaceBlockGoal {
    pub priority: i32,
    /// The roll each tick.
    pub chance: f32,
    /// The carried blocks it may put down.
    pub blocks: CarryBlocks,
    pub xz: OffsetRange,
    pub y: OffsetRange,
    pub griefing: bool,
    /// Asked before it places.
    pub can_place: Option<Filter>,
    /// The blocks it places out of nothing, one of those that fit by weight;
    /// without any it places what it carries.
    pub random: Arc<[RandomBlock]>,
    /// Fired once a block out of nothing stands.
    pub on_place: Option<SelfEvent>,
}

/// One of `randomly_placeable_blocks`.
#[derive(Debug, Clone, PartialEq)]
pub struct RandomBlock {
    pub state: u32,
    pub filter: Option<Filter>,
    pub weight: i32,
}

/// A carry goal authoring what the runtime does not implement.
#[derive(Debug, Error)]
pub enum CarryError {
    #[error(transparent)]
    Block(#[from] UnknownBlock),
    #[error("{0}: block descriptors with states or tags are not supported")]
    DescriptorStates(&'static str),
    #[error("no state of {0} fits its descriptor")]
    NoSuchState(String),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error("{0}: {1} is not supported")]
    Unsupported(&'static str, &'static str),
}

impl ComponentError for CarryError {}

pub(super) fn blocks(
    goal: &'static str,
    list: &[BlockDescriptor],
) -> Result<CarryBlocks, CarryError> {
    list.iter()
        .map(|descriptor| match descriptor {
            BlockDescriptor::String(name) => Ok(states(block_entry(name)?)),
            BlockDescriptor::BlockDescriptorProxy(proxy) => {
                if !proxy.states.is_empty() || !proxy.tags.is_empty() {
                    return Err(CarryError::DescriptorStates(goal));
                }
                Ok(states(block_entry(&proxy.name)?))
            }
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|ranges| CarryBlocks(ranges.into()))
}

/// Whether a block state's value is the one a descriptor names.
fn is_value(found: Option<StateValue>, want: &CompoundProxy) -> bool {
    match (found, want) {
        (Some(StateValue::Byte(byte)), CompoundProxy::Bool(want)) => (byte != 0) == *want,
        (Some(StateValue::Byte(byte)), CompoundProxy::Int(want)) => i32::from(byte) == *want,
        (Some(StateValue::Int(int)), CompoundProxy::Int(want)) => int == *want,
        (Some(StateValue::Str(text)), CompoundProxy::String(want)) => text == want.as_str(),
        _ => false,
    }
}

/// The state a descriptor names: the block's first with its values.
fn state_of(descriptor: &BlockDescriptor) -> Result<u32, CarryError> {
    let proxy = match descriptor {
        BlockDescriptor::String(name) => return Ok(block_entry(name)?.default_state_id),
        BlockDescriptor::BlockDescriptorProxy(proxy) if proxy.tags.is_empty() => proxy,
        BlockDescriptor::BlockDescriptorProxy(proxy) => {
            return Err(CarryError::NoSuchState(proxy.tags.clone()));
        }
    };
    let entry = block_entry(&proxy.name)?;
    (entry.min_state_id..=entry.max_state_id)
        .find(|state| {
            proxy
                .states
                .iter()
                .all(|(name, want)| is_value(entry.state_value(*state, name), want))
        })
        .ok_or_else(|| CarryError::NoSuchState(proxy.name.clone()))
}

/// Register the carry goal kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    const TAKE: &str = "behavior.take_block";
    const PLACE: &str = "behavior.place_block";
    insert(builder, |b: body::BehaviorTakeBlock| {
        if b.can_take.is_some() {
            return Err(CarryError::Unsupported(TAKE, "can_take"));
        }
        if !b.on_take.event.is_empty() {
            return Err(CarryError::Unsupported(TAKE, "on_take"));
        }
        if !b.control_flags.is_empty() {
            return Err(CarryError::Unsupported(TAKE, "control_flags"));
        }
        Ok(TakeBlockGoal {
            priority: b.priority,
            chance: b.chance,
            blocks: blocks(TAKE, &b.blocks)?,
            xz: b.xz_range.into(),
            y: b.y_range.into(),
            griefing: b.affected_by_griefing_rule,
            line_of_sight: b.requires_line_of_sight,
        })
    })?;
    insert(builder, |b: body::BehaviorPlaceBlock| {
        let random = b
            .randomly_placeable_blocks
            .iter()
            .map(|entry| {
                Ok(RandomBlock {
                    state: state_of(&entry.block)?,
                    filter: entry.filter.as_ref().map(filter).transpose()?,
                    weight: entry.weight.max(0),
                })
            })
            .collect::<Result<Vec<_>, CarryError>>()?;
        if random.is_empty() && (b.can_place.is_some() || !b.on_place.event.is_empty()) {
            return Err(CarryError::Unsupported(
                PLACE,
                "can_place or on_place of a carried block",
            ));
        }
        if !b.control_flags.is_empty() {
            return Err(CarryError::Unsupported(PLACE, "control_flags"));
        }
        Ok(PlaceBlockGoal {
            priority: b.priority,
            chance: b.chance,
            blocks: blocks(PLACE, &b.placeable_carried_blocks)?,
            xz: b.xz_range.into(),
            y: b.y_range.into(),
            griefing: b.affected_by_griefing_rule,
            can_place: b.can_place.as_ref().map(filter).transpose()?,
            random: random.into(),
            on_place: (!b.on_place.event.is_empty())
                .then(|| self_event(&EventTrigger::Trigger(b.on_place.clone())))
                .transpose()?,
        })
    })
}
