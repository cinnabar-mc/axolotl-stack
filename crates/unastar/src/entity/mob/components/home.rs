//! `minecraft:home` and `minecraft:behavior.go_home` (run by
//! `mob::ai::go_home`): the place a mob belongs to, how far from it the mob
//! may walk (`GoalContext::within_home`) and its walks back.
//!
//! A mob's home is where it stands when it gains the component; the creaking's
//! is its heart (`server::game::creaking_heart`). It is saved
//! (`mob::life::home`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body::{self, RestrictionType};

use super::avoid_block::self_events;
use super::common::{SelfEvent, SelfEventError, insert};
use super::hostile::controls;
use crate::entity::components::Position;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// Why one of these bodies cannot be compiled.
#[derive(Debug, Error)]
pub enum HomeError {
    #[error("home_block_list is not implemented")]
    Blocks,
    #[error(transparent)]
    Event(#[from] SelfEventError),
}

impl ComponentError for HomeError {}

/// Where the mob belongs.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Home(pub DVec3);

/// How far from its [`Home`] the mob walks: a point farther off is refused
/// unless it is nearer home than the mob is.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct HomeRange {
    pub radius: f64,
    /// Every walk is held (`all_movement`), not only strolls
    /// (`random_movement`).
    pub every_walk: bool,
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
    pub on_home: Arc<[SelfEvent]>,
}

fn compile(b: &body::Home) -> Result<Option<HomeRange>, HomeError> {
    if !b.home_block_list.is_empty() {
        return Err(HomeError::Blocks);
    }
    let every_walk = match b.restriction_type {
        RestrictionType::None => return Ok(None),
        RestrictionType::RandomMovement => false,
        RestrictionType::AllMovement => true,
    };
    Ok(Some(HomeRange {
        radius: f64::from(b.restriction_radius.max(0)),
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
                entity.insert(*range);
            }
        },
        |entity| {
            entity.remove::<(Home, HomeRange)>();
        },
    )?;
    insert(builder, |b: body::BehaviorGoHome| {
        Ok::<_, HomeError>(GoHomeGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            speed_multiplier: b.speed_multiplier,
            interval: b.interval.max(1),
            goal_radius: f64::from(b.goal_radius),
            new_path_radius: f64::from(b.calculate_new_path_radius),
            on_failed: self_events(&b.on_failed)?,
            on_home: self_events(&b.on_home)?,
        })
    })
}
