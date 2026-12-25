//! `minecraft:home`, `minecraft:behavior.go_home` and
//! `minecraft:behavior.move_towards_home_restriction` (run by
//! `mob::ai::go_home`): the place a mob spawned at, how far it wanders from
//! it, and its walks back.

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
    #[error("home restriction {0:?} is not implemented")]
    Restriction(RestrictionType),
    #[error(transparent)]
    Block(#[from] UnknownBlock),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error(transparent)]
    Trigger(#[from] BlockTriggerError),
}

impl ComponentError for HomeError {}

/// Where the mob spawned: its feet when it gained `minecraft:home`, or the
/// hive a bee came out of. It is saved with the mob (`mob::persistence`).
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Home(pub DVec3);

/// `minecraft:home` with a `restriction_type` of `random_movement`: how far
/// from its home the mob picks places to go.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct HomeRestriction {
    pub radius: f64,
    /// `home_block_list`: first and last runtime id of each block that can
    /// be a home. The restriction holds only while one is there.
    pub blocks: Option<Arc<[(u32, u32)]>>,
}

/// `minecraft:behavior.move_towards_home_restriction`.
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

/// Register the home kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Home| Ok(compile_restriction(&b)?),
        |restriction: &Option<HomeRestriction>, entity| {
            if !entity.contains::<Home>()
                && let Some(feet) = entity.get::<Position>().map(|position| position.0)
            {
                entity.insert(Home(feet));
            }
            if let Some(restriction) = restriction {
                entity.insert(restriction.clone());
            }
        },
        |entity| {
            entity.remove::<(Home, HomeRestriction)>();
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

fn compile_restriction(b: &body::Home) -> Result<Option<HomeRestriction>, HomeError> {
    let blocks = b
        .home_block_list
        .iter()
        .map(|name| block_entry(name).map(|block| (block.min_state_id, block.max_state_id)))
        .collect::<Result<Vec<_>, _>>()?;
    match b.restriction_type {
        RestrictionType::RandomMovement if b.restriction_radius > 0 => Ok(Some(HomeRestriction {
            radius: f64::from(b.restriction_radius),
            blocks: (!blocks.is_empty()).then(|| blocks.into()),
        })),
        RestrictionType::None | RestrictionType::RandomMovement => Ok(None),
        RestrictionType::AllMovement => Err(HomeError::Restriction(b.restriction_type)),
    }
}
