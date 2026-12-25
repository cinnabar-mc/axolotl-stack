//! `minecraft:home`, `minecraft:behavior.go_home` and
//! `minecraft:behavior.move_towards_home_restriction` (run by
//! `mob::ai::go_home`): the place a mob belongs to, how far from it the mob
//! may go (`GoalContext::within_home`) and its ways back.
//!
//! A mob's home is where it stands when it gains the component; the creaking's
//! is its heart (`server::game::creaking_heart`), a bee's the hive it last came
//! out of (`server::game::utility::beehive`). It is saved (`mob::life::home`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body::{self, RestrictionType};

use super::avoid_block::self_events;
use super::block_trigger::{BlockTrigger, BlockTriggerError, block_triggers};
use super::common::{
    SelfEvent, SelfEventError, UnknownBlock, block_entry, insert, insert_infallible,
};
use super::hostile::controls;
use crate::entity::components::Position;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// Why one of these bodies cannot be compiled.
#[derive(Debug, Error)]
pub enum HomeError {
    #[error(transparent)]
    Block(#[from] UnknownBlock),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error(transparent)]
    Trigger(#[from] BlockTriggerError),
}

impl ComponentError for HomeError {}

/// Where the mob belongs.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Home(pub DVec3);

/// How far from its [`Home`] the mob goes: a point farther off is refused
/// unless it is nearer home than the mob is.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct HomeRange {
    pub radius: f64,
    /// `home_block_list`: the first and last state of each block that can be a
    /// home. The mob is held only while one is at its home.
    pub blocks: Option<Arc<[(u32, u32)]>>,
    /// Every walk is held (`all_movement`), not only strolls
    /// (`random_movement`).
    pub every_walk: bool,
}

/// `minecraft:behavior.move_towards_home_restriction`: back within the
/// [`HomeRange`].
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct HomeRestrictionGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
}

/// `minecraft:behavior.go_home`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct GoHomeGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// 1-in-N chance per tick to start.
    pub interval: i32,
    /// The mob is home this close to it.
    pub goal_radius: f64,
    /// This close to the end of its path the mob makes the next one.
    pub new_path_radius: f64,
    pub on_failed: Arc<[SelfEvent]>,
    pub on_home: Arc<[BlockTrigger]>,
}

fn compile(b: &body::Home) -> Result<Option<HomeRange>, HomeError> {
    let blocks = b
        .home_block_list
        .iter()
        .map(|name| block_entry(name).map(|block| (block.min_state_id, block.max_state_id)))
        .collect::<Result<Vec<_>, _>>()?;
    let every_walk = match b.restriction_type {
        RestrictionType::None => return Ok(None),
        RestrictionType::RandomMovement => false,
        RestrictionType::AllMovement => true,
    };
    Ok(Some(HomeRange {
        radius: f64::from(b.restriction_radius.max(0)),
        blocks: (!blocks.is_empty()).then(|| blocks.into()),
        every_walk,
    }))
}

/// Register the home kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Home| Ok(compile(&b)?),
        |range: &Option<HomeRange>, entity| {
            if !entity.contains::<Home>()
                && let Some(feet) = entity.get::<Position>().map(|position| position.0)
            {
                entity.insert(Home(feet));
            }
            if let Some(range) = range {
                entity.insert(range.clone());
            }
        },
        |entity| {
            entity.remove::<(Home, HomeRange)>();
        },
    )?;
    insert_infallible(builder, |b: body::BehaviorMoveTowardsHomeRestriction| {
        HomeRestrictionGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            speed_multiplier: b.speed_multiplier,
        }
    })?;
    insert(builder, |b: body::BehaviorGoHome| {
        Ok::<_, HomeError>(GoHomeGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            speed_multiplier: b.speed_multiplier,
            interval: b.interval.max(1),
            goal_radius: f64::from(b.goal_radius),
            new_path_radius: f64::from(b.calculate_new_path_radius),
            on_failed: self_events(&b.on_failed)?,
            on_home: block_triggers(&b.on_home)?,
        })
    })
}
