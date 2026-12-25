//! `minecraft:group_size` (counted by `mob::ai::group`).

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body;
use unastar_rules::filter::Filter;

use super::common::{FilterError, filter};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};

/// Why the body cannot be compiled.
#[derive(Debug, Error)]
pub enum GroupError {
    #[error(transparent)]
    Filter(#[from] FilterError),
}

impl ComponentError for GroupError {}

/// `minecraft:group_size`: which mobs around the mob count as its group.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct GroupSizeConfig {
    pub radius: f64,
    /// Evaluated with the counted mob as `self`.
    pub filter: Filter,
}

/// How many mobs the group had when it was last counted, the mob itself
/// included.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupSize(pub u32);

/// Register the group size kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::GroupSize| {
            let filter = match &b.filters {
                Some(json) => filter(json).map_err(GroupError::from)?,
                None => Filter::always(),
            };
            Ok(GroupSizeConfig {
                radius: f64::from(b.radius.max(0.0)),
                filter,
            })
        },
        |config: &GroupSizeConfig, entity| {
            entity.insert(config.clone());
        },
        |entity| {
            entity.remove::<(GroupSizeConfig, GroupSize)>();
        },
    )
}
