//! `minecraft:behavior.jump_to_block`: long jumps to blocks nearby that
//! are far to walk to (the goat), run by `mob::ai::jump_to_block`.

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body;

use super::common::insert;
use super::hostile::controls;
use super::ram::TickRange;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// Why a `behavior.jump_to_block` body cannot be compiled.
#[derive(Debug, Error)]
pub enum JumpToBlockError {
    /// Only the frog authors block lists.
    #[error("jump_to_block {0} is not implemented")]
    BlockList(&'static str),
}

impl ComponentError for JumpToBlockError {}

/// The fastest launch looked for, whatever a definition asks for.
const MAX_LAUNCH: f64 = 4.0;
/// The published bounds of the search box.
const SEARCH_BOUNDS: (i32, i32) = (1, 15);

/// `minecraft:behavior.jump_to_block`. `scale_factor` (a smaller box while
/// the mob jumps) is not kept: the mob keeps its own box in flight.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct JumpToBlockGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Half extents of the search box around the mob, in blocks.
    pub reach_xz: i32,
    pub reach_y: i32,
    pub minimum_distance: f64,
    /// A block the mob can walk to in fewer steps is not jumped to.
    pub minimum_path_length: usize,
    pub max_velocity: f64,
    pub cooldown: TickRange,
}

/// Register the jump-to-block goal kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile)
}

fn compile(b: body::BehaviorJumpToBlock) -> Result<JumpToBlockGoal, JumpToBlockError> {
    if !b.preferred_blocks.is_empty() {
        return Err(JumpToBlockError::BlockList("preferred_blocks"));
    }
    if !b.forbidden_blocks.is_empty() {
        return Err(JumpToBlockError::BlockList("forbidden_blocks"));
    }
    let half = |size: i32| (size.clamp(SEARCH_BOUNDS.0, SEARCH_BOUNDS.1) + 1) / 2;
    Ok(JumpToBlockGoal {
        priority: b.priority,
        controls: controls(
            &b.control_flags,
            GoalControls::MOVE | GoalControls::LOOK | GoalControls::JUMP,
        ),
        reach_xz: half(b.search_width),
        reach_y: half(b.search_height),
        minimum_distance: f64::from(b.minimum_distance),
        minimum_path_length: usize::try_from(b.minimum_path_length).unwrap_or(0),
        max_velocity: f64::from(b.max_velocity).clamp(0.0, MAX_LAUNCH),
        cooldown: TickRange::seconds(b.cooldown_range),
    })
}
