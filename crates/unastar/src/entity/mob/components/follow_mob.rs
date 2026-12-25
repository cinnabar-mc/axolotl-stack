//! `minecraft:behavior.follow_mob` (run by `mob::ai::follow_mob`): whom a mob
//! tags along with, and how close.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body;
use unastar_rules::filter::Filter;

use super::common::{FilterError, filter, insert};
use super::hostile::controls;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// The published `stop_distance`.
const DEFAULT_STOP_DISTANCE: f32 = 2.0;
/// The farthest search, whatever a pack authors: beyond any vanilla mob's.
const MAX_SEARCH: i32 = 64;

/// Why a `minecraft:behavior.follow_mob` body cannot be compiled.
#[derive(Debug, Error)]
pub enum FollowMobError {
    #[error(transparent)]
    Filter(#[from] FilterError),
}

impl ComponentError for FollowMobError {}

/// `minecraft:behavior.follow_mob`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct FollowMobGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    pub search_range: f64,
    pub stop_distance: f64,
    /// It takes one of these actors before any other.
    pub preferred: Option<Arc<str>>,
    /// Whom it follows, each as `other`; `None` for the published default, any
    /// mob of another kind that does not live in water, and no player.
    pub filter: Option<Filter>,
    /// It follows nobody out of its `minecraft:home`.
    pub keeps_home: bool,
}

/// Register the kind of this file.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(
        builder,
        |b: body::BehaviorFollowMob| -> Result<_, FollowMobError> {
            Ok(FollowMobGoal {
                priority: b.priority,
                controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
                speed_multiplier: b.speed_multiplier,
                search_range: f64::from(b.search_range.clamp(0, MAX_SEARCH)),
                stop_distance: f64::from(b.stop_distance.unwrap_or(DEFAULT_STOP_DISTANCE)),
                preferred: (!b.preferred_actor_type.is_empty()).then(|| {
                    Arc::from(&*unastar_data::item_identity::qualify(
                        &b.preferred_actor_type,
                    ))
                }),
                filter: b.filters.as_ref().map(filter).transpose()?,
                keeps_home: b.use_home_position_restriction,
            })
        },
    )
}
