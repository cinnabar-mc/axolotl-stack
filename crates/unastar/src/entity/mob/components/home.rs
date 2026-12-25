//! `minecraft:home` and `minecraft:behavior.go_home` (run by
//! `mob::ai::go_home`): the place a mob spawned at and its walks back.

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
    #[error("home restriction {0:?} is not implemented")]
    Restriction(RestrictionType),
    #[error("home_block_list is not implemented")]
    Blocks,
    #[error(transparent)]
    Event(#[from] SelfEventError),
}

impl ComponentError for HomeError {}

/// Where the mob spawned: its feet when it gained `minecraft:home`. It is
/// not saved, so a mob loaded from storage makes its home where it loads.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Home(pub DVec3);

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

/// Register the home kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Home| {
            if b.restriction_type != RestrictionType::None {
                return Err(HomeError::Restriction(b.restriction_type).into());
            }
            if !b.home_block_list.is_empty() {
                return Err(HomeError::Blocks.into());
            }
            Ok(())
        },
        |_: &(), entity| {
            if !entity.contains::<Home>()
                && let Some(feet) = entity.get::<Position>().map(|position| position.0)
            {
                entity.insert(Home(feet));
            }
        },
        |entity| {
            entity.remove::<Home>();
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
