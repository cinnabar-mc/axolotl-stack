//! `minecraft:behavior.drink_potion` (run by `mob::ai::potion`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body;
use unastar_rules::filter::Filter;

use super::common::{FilterError, filter, insert};
use super::hostile::controls;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// Why a drink goal cannot be compiled.
#[derive(Debug, Error)]
pub enum DrinkPotionError {
    #[error("behavior.drink_potion potion id {0} is not a potion")]
    PotionId(i32),
    #[error(transparent)]
    Filter(#[from] FilterError),
}

impl ComponentError for DrinkPotionError {}

/// One potion the mob may drink.
#[derive(Debug, Clone, PartialEq)]
pub struct DrinkChoice {
    /// The potion's data value.
    pub potion: i16,
    /// When the mob wants it.
    pub filter: Filter,
    /// The chance it is taken each time the mob looks for a potion.
    pub chance: f32,
}

/// `minecraft:behavior.drink_potion`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct DrinkPotionGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Added to the mob's movement speed while it drinks.
    pub speed_modifier: f32,
    pub potions: Arc<[DrinkChoice]>,
}

/// Register the drink goal kind. It holds no control: the witch's ranged
/// goal goes on after a drink where it stopped (`mob::ai::potion`).
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, |b: body::BehaviorDrinkPotion| {
        let potions = b
            .potions
            .iter()
            .map(|potion| {
                Ok(DrinkChoice {
                    potion: i16::try_from(potion.id)
                        .ok()
                        .filter(|id| *id >= 0)
                        .ok_or(DrinkPotionError::PotionId(potion.id))?,
                    filter: match &potion.filters {
                        Some(json) => filter(json)?,
                        None => Filter::always(),
                    },
                    chance: potion.chance,
                })
            })
            .collect::<Result<Vec<_>, DrinkPotionError>>()?;
        Ok::<_, DrinkPotionError>(DrinkPotionGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::NONE),
            speed_modifier: b.speed_modifier,
            potions: potions.into(),
        })
    })
}
