//! `minecraft:behavior.move_to_block` (run by `mob::ai::move_to_block`): the
//! blocks a mob seeks, and what happens there; `minecraft:grows_crop`, which
//! `mob::life::grows_crop` runs.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use thiserror::Error;
use unastar_data::actor_components::body::{self, ItemDescriptor, TargetSelectionMethod, Vec3};
use unastar_rules::filter::Filter;

use super::block_trigger::{BlockTrigger, BlockTriggerError, block_triggers, reached_block_filter};
use super::common::{UnknownBlock, block_entry, insert, insert_infallible};
use super::hostile::controls;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// The largest search the goal makes, whatever a definition asks for: as far
/// as a path reaches.
const MAX_SEARCH: i32 = 16;

/// Why a `minecraft:behavior.move_to_block` body cannot be compiled.
#[derive(Debug, Error)]
pub enum MoveToBlockError {
    #[error("target block {0:?} is not a block name")]
    Descriptor(ItemDescriptor),
    #[error(transparent)]
    Block(#[from] UnknownBlock),
    #[error(transparent)]
    Trigger(#[from] BlockTriggerError),
}

impl ComponentError for MoveToBlockError {}

/// `minecraft:behavior.move_to_block`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MoveToBlockGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// Ticks between two searches.
    pub tick_interval: u64,
    /// Chance that a search is made when its tick comes.
    pub start_chance: f32,
    pub search_range: i32,
    pub search_height: i32,
    /// The mob is there this close to the block.
    pub goal_radius: f64,
    /// Ticks it stays there.
    pub stay_ticks: u32,
    /// Where it goes, from the middle of the block's bottom.
    pub offset: DVec3,
    /// Any of the blocks in reach, not the nearest.
    pub random: bool,
    /// First and last runtime id of each block it seeks.
    pub blocks: Arc<[(u32, u32)]>,
    pub filter: Option<Filter>,
    pub on_reach: Arc<[BlockTrigger]>,
    pub on_stay_completed: Arc<[BlockTrigger]>,
}

impl MoveToBlockGoal {
    /// Whether the mob seeks the block state `state`.
    pub fn seeks(&self, state: u32) -> bool {
        self.blocks
            .iter()
            .any(|&(first, last)| (first..=last).contains(&state))
    }
}

fn compile(b: body::BehaviorMoveToBlock) -> Result<MoveToBlockGoal, MoveToBlockError> {
    let blocks = b
        .target_blocks
        .iter()
        .map(|block| match block {
            ItemDescriptor::String(name) => {
                let entry = block_entry(name)?;
                Ok((entry.min_state_id, entry.max_state_id))
            }
            other => Err(MoveToBlockError::Descriptor(other.clone())),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let offset = match b.target_offset {
        Vec3::Array(offset) => DVec3::from_array(offset.map(f64::from)),
        Vec3::Vec3Object(v) => DVec3::new(f64::from(v.x), f64::from(v.y), f64::from(v.z)),
    };
    Ok(MoveToBlockGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE),
        speed_multiplier: b.speed_multiplier,
        tick_interval: u64::try_from(b.tick_interval).unwrap_or(0),
        start_chance: b.start_chance,
        search_range: b.search_range.clamp(0, MAX_SEARCH),
        search_height: b.search_height.clamp(0, MAX_SEARCH),
        goal_radius: f64::from(b.goal_radius.max(0.0)),
        stay_ticks: (b.stay_duration.max(0.0) * 20.0) as u32,
        offset,
        random: b.target_selection_method == TargetSelectionMethod::Random,
        blocks: blocks.into(),
        filter: b
            .target_block_filters
            .as_ref()
            .map(reached_block_filter)
            .transpose()?,
        on_reach: block_triggers(&b.on_reach)?,
        on_stay_completed: block_triggers(&b.on_stay_completed)?,
    })
}

/// `minecraft:grows_crop`: the crops the mob still pollinates.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct GrowsCrop {
    /// Chance per tick.
    pub chance: f32,
    /// Growth stages left to give.
    pub charges: u32,
    /// The plant it grew last: it grows another before that one again.
    pub last: Option<IVec3>,
}

/// Register the kinds of this file.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile)?;
    insert_infallible(builder, |b: body::GrowsCrop| GrowsCrop {
        chance: b.chance,
        charges: u32::try_from(b.charges).unwrap_or(0),
        last: None,
    })
}
