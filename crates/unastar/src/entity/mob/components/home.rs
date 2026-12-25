//! `minecraft:home`: the place a mob belongs to, and how far from it the mob
//! may walk (`GoalContext::within_home`).
//!
//! A mob's home is where it stands when it gains the component; the creaking's
//! is its heart (`server::game::creaking_heart`). It is saved
//! (`mob::life::home`).

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body::{self, RestrictionType};

use crate::entity::components::Position;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};

/// Why a `minecraft:home` body cannot be compiled.
#[derive(Debug, Error)]
pub enum HomeError {
    #[error("home_block_list is not implemented")]
    Blocks,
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

/// Register the home kind.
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
    )
}
