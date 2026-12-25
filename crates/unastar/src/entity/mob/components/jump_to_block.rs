//! `minecraft:behavior.jump_to_block`: long jumps to blocks nearby that
//! are far to walk to (the goat, the frog), run by `mob::ai::jump_to_block`.

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, ItemDescriptor};

use super::blocks::NamedBlocks;
use super::common::{UnknownBlock, insert};
use super::hostile::controls;
use super::ram::TickRange;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// Why a `behavior.jump_to_block` body cannot be compiled.
#[derive(Debug, Error)]
pub enum JumpToBlockError {
    #[error("jump_to_block {0} lists a block by something else than its name")]
    Unnamed(&'static str),
    #[error(transparent)]
    Block(#[from] UnknownBlock),
}

impl ComponentError for JumpToBlockError {}

/// The fastest launch looked for, whatever a definition asks for.
const MAX_LAUNCH: f64 = 4.0;
/// The smallest share of its box a mob flies with, whatever a pack asks for.
const SMALLEST: f64 = 0.1;
/// The published bounds of the search box.
const SEARCH_BOUNDS: (i32, i32) = (1, 15);

/// `minecraft:behavior.jump_to_block`.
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
    /// `scale_factor`: how large the mob's box is while it jumps, in its own.
    pub flying_size: f64,
    pub cooldown: TickRange,
    /// Blocks it looks for first, with `preferred_chance` a try, and blocks
    /// it never jumps onto.
    pub preferred: NamedBlocks,
    pub preferred_chance: f32,
    pub forbidden: NamedBlocks,
}

/// Register the jump-to-block goal kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile)
}

fn compile(b: body::BehaviorJumpToBlock) -> Result<JumpToBlockGoal, JumpToBlockError> {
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
        flying_size: f64::from(b.scale_factor).clamp(SMALLEST, 1.0),
        cooldown: TickRange::seconds(b.cooldown_range),
        preferred: blocks("preferred_blocks", &b.preferred_blocks)?,
        preferred_chance: b.preferred_blocks_chance,
        forbidden: blocks("forbidden_blocks", &b.forbidden_blocks)?,
    })
}

/// The blocks of the list `field`, each a name or `{"name": …}`.
fn blocks(field: &'static str, list: &[ItemDescriptor]) -> Result<NamedBlocks, JumpToBlockError> {
    let names = list
        .iter()
        .map(|block| match block {
            ItemDescriptor::String(name) => Ok(name.clone()),
            ItemDescriptor::Map(map) if map.len() == 1 => map
                .get("name")
                .cloned()
                .ok_or(JumpToBlockError::Unnamed(field)),
            ItemDescriptor::Map(_) => Err(JumpToBlockError::Unnamed(field)),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(NamedBlocks::resolve(&names)?)
}
