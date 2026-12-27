//! The golems' components: `minecraft:trail` (the snow golem's snow, run by
//! `mob::life::trail`), `minecraft:behavior.move_towards_target` and
//! `minecraft:behavior.target_when_pushed` (the iron golem's, run by
//! `mob::ai::golem`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body::{self, BlockDescriptor};
use unastar_rules::filter::Filter;

use super::common::{FilterError, UnknownBlock, block_entry, filter, insert, insert_infallible};
use super::hostile::{
    HostileError, MUST_SEE_FORGET_SECONDS, TargetGoalBase, controls, entries, seconds_to_ticks,
};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// The farthest a trail block may appear from its actor on each axis (the
/// published cap of `spawn_offset`).
const TRAIL_MAX_OFFSET: f64 = 16.0;

/// Why a golem component cannot be compiled.
#[derive(Debug, Error)]
pub enum GolemError {
    #[error("trail block_type {0:?} with states or tags is not implemented")]
    BlockStates(String),
    #[error(transparent)]
    Block(#[from] UnknownBlock),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Target(#[from] HostileError),
}

impl ComponentError for GolemError {}

/// `minecraft:trail`: the block the mob leaves where it stands.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct TrailConfig {
    /// The block's default state.
    pub state: u32,
    /// The measured class of the blocks a block of this kind lies on
    /// (`block_update::support::holds`).
    pub holder: Arc<str>,
    /// Checked on the mob before a block appears.
    pub filter: Option<Filter>,
    /// From the feet: x to the mob's right, y up, z ahead.
    pub offset: DVec3,
}

/// `minecraft:behavior.move_towards_target`: walk toward a target within
/// `within_radius`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MoveTowardsTargetGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    pub within_radius: f64,
}

/// `minecraft:behavior.target_when_pushed`: a mob that touches the owner may
/// become its target.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct TargetWhenPushedGoal {
    pub base: TargetGoalBase,
    /// The chance per tick and touching mob, `0..=1`.
    pub chance: f32,
}

/// Register the golem component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile_trail)?;
    insert_infallible(builder, |b: body::BehaviorMoveTowardsTarget| {
        MoveTowardsTargetGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            speed_multiplier: b.speed_multiplier,
            within_radius: f64::from(b.within_radius.max(0.0)),
        }
    })?;
    insert(builder, |b: body::BehaviorTargetWhenPushed| {
        Ok::<_, GolemError>(TargetWhenPushedGoal {
            base: TargetGoalBase {
                priority: b.priority,
                entries: entries(&b.entity_types)?,
                attack_owner: false,
                // Nine golems of BDS 1.26.71 a pigman pushed for 600 ticks
                // from a ledge they could not get to never took it, nor nine it
                // stood half inside of (`testdata/bds-1.26.71-golems.json`).
                must_reach: true,
                must_see: false,
                must_see_forget_ticks: seconds_to_ticks(MUST_SEE_FORGET_SECONDS),
                persist_ticks: 0,
            },
            chance: (b.percent_chance / 100.0).clamp(0.0, 1.0),
        })
    })
}

fn compile_trail(b: body::Trail) -> Result<TrailConfig, GolemError> {
    let name = match b.block_type {
        BlockDescriptor::String(name) => name,
        BlockDescriptor::BlockDescriptorProxy(block)
            if block.states.is_empty() && block.tags.is_empty() =>
        {
            block.name
        }
        BlockDescriptor::BlockDescriptorProxy(block) => {
            return Err(GolemError::BlockStates(block.name));
        }
    };
    let offset = match b.spawn_offset {
        body::Vec3::Array([x, y, z]) => DVec3::new(f64::from(x), f64::from(y), f64::from(z)),
        body::Vec3::Vec3Object(v) => DVec3::new(f64::from(v.x), f64::from(v.y), f64::from(v.z)),
    };
    let block = block_entry(&name)?;
    Ok(TrailConfig {
        state: block.default_state_id,
        holder: format!("{}/down", block.string_id).into(),
        filter: b.spawn_filter.as_ref().map(filter).transpose()?,
        offset: offset.clamp(
            DVec3::splat(-TRAIL_MAX_OFFSET),
            DVec3::splat(TRAIL_MAX_OFFSET),
        ),
    })
}
