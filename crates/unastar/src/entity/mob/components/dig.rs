//! `minecraft:behavior.random_search_and_dig`: the sniffer's search for
//! seeds (run by `mob::ai::dig`). `minecraft:is_pregnant` is here too: its
//! only bearer is the sniffer, whose `minecraft:spawn_entity` then lays the
//! egg.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;
use thiserror::Error;
use unastar_data::actor_components::body::{self, ActorDefinitionTrigger, EventTrigger};

use super::common::{
    SelfEvent, SelfEventError, UnknownBlock, UnknownLootTable, block_entry, insert, loot_table,
    self_event,
};
use super::hostile::controls;
use super::ram::TickRange;
use crate::entity::definition::flags::register_flag;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// The largest search the goal makes, whatever a definition asks for.
const MAX_RANGE_XZ: i32 = 64;
const MAX_RANGE_Y: i32 = 16;
const MAX_RETRIES: i32 = 32;

/// Why a `behavior.random_search_and_dig` body cannot be compiled.
#[derive(Debug, Error)]
pub enum DigError {
    #[error("random_search_and_dig target block {0} is not a block name")]
    Descriptor(String),
    #[error("random_search_and_dig names no target blocks")]
    NoBlocks,
    #[error(transparent)]
    Block(#[from] UnknownBlock),
    #[error(transparent)]
    Table(#[from] UnknownLootTable),
    #[error(transparent)]
    Event(#[from] SelfEventError),
}

impl ComponentError for DigError {}

/// The events of each step of a search.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DigEvents {
    pub searching_start: Option<SelfEvent>,
    pub fail_searching: Option<SelfEvent>,
    pub digging_start: Option<SelfEvent>,
    pub item_found: Option<SelfEvent>,
    pub fail_digging: Option<SelfEvent>,
    pub success: Option<SelfEvent>,
}

/// `minecraft:behavior.random_search_and_dig`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SearchAndDigGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// How many places it tries before it gives up.
    pub retries: i32,
    /// First and last state of each block it digs in.
    pub blocks: Arc<[(u32, u32)]>,
    pub goal_radius: f64,
    /// Width and length of the volume searched, and how far up and down.
    pub range_xz: i32,
    pub range_y: i32,
    pub cooldown: TickRange,
    pub digging: TickRange,
    pub table: Arc<str>,
    pub item_after_ticks: u64,
    /// How far in front of the feet the item appears, and the dug block is.
    pub item_offset: f64,
    pub dig_offset: f64,
    pub events: DigEvents,
}

impl SearchAndDigGoal {
    pub fn digs(&self, state: u32) -> bool {
        self.blocks
            .iter()
            .any(|&(first, last)| (first..=last).contains(&state))
    }
}

/// Register the search and dig goal kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    register_flag::<body::IsPregnant, { actor_flags::IS_PREGNANT }>(builder)?;
    insert(builder, compile)
}

fn event(trigger: ActorDefinitionTrigger) -> Result<Option<SelfEvent>, SelfEventError> {
    (!trigger.event.is_empty())
        .then(|| self_event(&EventTrigger::Trigger(trigger)))
        .transpose()
}

fn compile(b: body::BehaviorRandomSearchAndDig) -> Result<SearchAndDigGoal, DigError> {
    let blocks = b
        .target_blocks
        .iter()
        .map(|block| {
            let body::BlockDescriptor::String(name) = block else {
                return Err(DigError::Descriptor(format!("{block:?}")));
            };
            let entry = block_entry(name)?;
            Ok((entry.min_state_id, entry.max_state_id))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if blocks.is_empty() {
        return Err(DigError::NoBlocks);
    }
    Ok(SearchAndDigGoal {
        priority: b.priority,
        controls: controls(
            &b.control_flags,
            GoalControls::MOVE | GoalControls::LOOK | GoalControls::JUMP,
        ),
        speed_multiplier: b.speed_multiplier,
        retries: b.find_valid_position_retries.clamp(1, MAX_RETRIES),
        blocks: blocks.into(),
        goal_radius: f64::from(b.goal_radius),
        range_xz: b.search_range_xz.clamp(0, MAX_RANGE_XZ),
        range_y: b.search_range_y.clamp(0, MAX_RANGE_Y),
        cooldown: TickRange::seconds(b.cooldown_range),
        digging: TickRange::seconds(b.digging_duration_range),
        table: loot_table(&b.item_table)?,
        item_after_ticks: (b.spawn_item_after_seconds.max(0.0) * TICKS_PER_SECOND) as u64,
        item_offset: f64::from(b.spawn_item_pos_offset),
        dig_offset: f64::from(b.target_dig_position_offset),
        events: DigEvents {
            searching_start: event(b.on_searching_start)?,
            fail_searching: event(b.on_fail_during_searching)?,
            digging_start: event(b.on_digging_start)?,
            item_found: event(b.on_item_found)?,
            fail_digging: event(b.on_fail_during_digging)?,
            success: event(b.on_success)?,
        },
    })
}
