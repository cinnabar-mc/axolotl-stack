//! `minecraft:behavior.charge_held_item` (run by `mob::ai::crossbow`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, ItemDescriptor};

use super::common::{ItemMatcher, ItemNameError, insert, items};
use super::hostile::controls;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// Why a charge goal cannot be compiled.
#[derive(Debug, Error)]
pub enum ChargeHeldItemError {
    #[error("behavior.charge_held_item ammunition by tag is not implemented")]
    Tag,
    #[error(transparent)]
    Item(#[from] ItemNameError),
}

impl ComponentError for ChargeHeldItemError {}

/// `minecraft:behavior.charge_held_item`: load the held crossbow.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ChargeHeldItemGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// What the crossbow is loaded with; the mob needs none of it.
    pub ammunition: Arc<[ItemMatcher]>,
}

/// Register the charge goal kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, |b: body::BehaviorChargeHeldItem| {
        let names = b
            .items
            .iter()
            .map(|item| match item {
                ItemDescriptor::String(name) => Ok(name.as_str()),
                ItemDescriptor::Map(_) => Err(ChargeHeldItemError::Tag),
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, ChargeHeldItemError>(ChargeHeldItemGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            ammunition: items(names)?,
        })
    })
}
