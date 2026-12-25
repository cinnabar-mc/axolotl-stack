//! `minecraft:leashable` and `minecraft:leashable_to`: how a lead holds the
//! mob and whether other mobs can be tied to it (run by `mob::leash` and
//! `mob::interaction::leash`).
//!
//! A preset gives the three distances of a lead and its spring. The first
//! preset whose filter passes with the holder as `other` counts; when none
//! does "a default configuration is used instead"
//! (`minecraft_leashable.form.json`), which is a preset with nothing authored:
//! 4, 7 and 12 blocks and the dampened spring. The distances outside the
//! presets are an older form of the same thing that no vanilla actor uses; a
//! definition that authors them gets them instead of that default.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::{
    body::{self, LeashSpringType},
    provisional,
};

use super::common::{FilterError, SelfEvent, SelfEventError, filter, insert, self_event};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::events::MobFacts;
use unastar_rules::filter::Filter;

/// Why a `minecraft:leashable` body cannot be compiled.
#[derive(Debug, Error)]
pub enum LeashError {
    #[error("leash distance {0} is not a finite, non-negative number of blocks")]
    Distance(f32),
    #[error("leash rotation {0} is not a finite angle")]
    Angle(f32),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error(transparent)]
    Filter(#[from] FilterError),
}

impl ComponentError for LeashError {}

/// The distances (blocks) and the spring of one lead.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeashRules {
    /// Beyond this distance the mob walks towards its holder.
    pub soft_distance: f64,
    /// Beyond this distance the lead pulls the mob.
    pub hard_distance: f64,
    /// Beyond this distance the lead breaks.
    pub max_distance: f64,
    pub spring: LeashSpringType,
    /// Degrees between the way the mob faces at rest on the lead and its
    /// holder's (`rotation_adjustment`).
    pub turned: f32,
}

impl LeashRules {
    /// A preset with nothing authored.
    pub const DEFAULT: Self = Self {
        soft_distance: provisional::LEASH_PRESET_SOFT_DISTANCE as f64,
        hard_distance: provisional::LEASH_PRESET_HARD_DISTANCE as f64,
        max_distance: provisional::LEASH_PRESET_MAX_DISTANCE as f64,
        spring: provisional::LEASH_PRESET_SPRING_TYPE,
        turned: 0.0,
    };
}

/// `minecraft:leashable`.
#[derive(Component, Debug, Clone)]
pub struct LeashableConfig {
    /// Shears cut the leads to and from the mob.
    pub can_be_cut: bool,
    /// A lead may take the mob over from another holder.
    pub can_be_stolen: bool,
    presets: Arc<[(Option<Filter>, LeashRules)]>,
    default: LeashRules,
    /// Fired on the mob when it is leashed.
    pub on_leash: Option<SelfEvent>,
    /// Fired on the mob when its lead comes off.
    pub on_unleash: Option<SelfEvent>,
    /// `on_unleash` fires only when a player takes the lead off.
    pub on_unleash_interact_only: bool,
    /// The lead comes off when the component is removed.
    pub unleash_on_removal: bool,
}

impl LeashableConfig {
    /// The rules of a lead to the `other` of `facts`.
    pub fn rules(&self, facts: &MobFacts<'_>) -> LeashRules {
        self.presets
            .iter()
            .find(|(filter, _)| filter.as_ref().is_none_or(|filter| filter.evaluate(facts)))
            .map_or(self.default, |(_, rules)| *rules)
    }
}

/// `minecraft:leashable_to`: mobs can be tied to this one.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeashableToConfig {
    /// Players may take over the mobs tied to this one.
    pub can_retrieve_from: bool,
    /// The leads it holds come off when the component is removed.
    pub unleash_on_removal: bool,
}

/// The mob lost its `minecraft:leashable_to`: the leads it holds come off
/// with the next leash tick.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[component(storage = "SparseSet")]
pub struct LostLeashableTo;

fn distance(blocks: f32) -> Result<f64, LeashError> {
    if blocks.is_finite() && blocks >= 0.0 {
        Ok(f64::from(blocks))
    } else {
        Err(LeashError::Distance(blocks))
    }
}

fn angle(degrees: f32) -> Result<f32, LeashError> {
    if degrees.is_finite() {
        Ok(degrees)
    } else {
        Err(LeashError::Angle(degrees))
    }
}

/// The configuration used when no preset passes (see the module docs).
fn default_rules(b: &body::Leashable) -> Result<LeashRules, LeashError> {
    let authored = (b.soft_distance, b.hard_distance, b.max_distance)
        != (
            provisional::LEASHABLE_SOFT_DISTANCE,
            provisional::LEASHABLE_HARD_DISTANCE,
            provisional::LEASHABLE_MAX_DISTANCE,
        );
    if !authored {
        return Ok(LeashRules::DEFAULT);
    }
    Ok(LeashRules {
        soft_distance: distance(b.soft_distance)?,
        hard_distance: distance(b.hard_distance)?,
        max_distance: match distance(b.max_distance)? {
            0.0 => LeashRules::DEFAULT.max_distance,
            blocks => blocks,
        },
        ..LeashRules::DEFAULT
    })
}

fn compile(b: body::Leashable) -> Result<LeashableConfig, LeashError> {
    let default = default_rules(&b)?;
    let presets = b
        .presets
        .iter()
        .flatten()
        .map(|preset| {
            Ok((
                preset.filter.as_ref().map(filter).transpose()?,
                LeashRules {
                    soft_distance: distance(preset.soft_distance)?,
                    hard_distance: distance(preset.hard_distance)?,
                    max_distance: distance(preset.max_distance)?,
                    spring: preset.spring_type,
                    turned: angle(preset.rotation_adjustment)?,
                },
            ))
        })
        .collect::<Result<Vec<_>, LeashError>>()?;
    Ok(LeashableConfig {
        can_be_cut: b.can_be_cut,
        can_be_stolen: b.can_be_stolen,
        presets: presets.into(),
        default,
        on_leash: b.on_leash.as_ref().map(self_event).transpose()?,
        on_unleash: b.on_unleash.as_ref().map(self_event).transpose()?,
        on_unleash_interact_only: b.on_unleash_interact_only,
        unleash_on_removal: b.unleash_on_removal,
    })
}

/// Register the leash component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile)?;
    builder.register(
        |b: body::LeashableTo| {
            Ok(LeashableToConfig {
                can_retrieve_from: b.can_retrieve_from,
                unleash_on_removal: b.unleash_on_removal,
            })
        },
        |value: &LeashableToConfig, entity| {
            entity.insert(*value);
            entity.remove::<LostLeashableTo>();
        },
        |entity| {
            if let Some(config) = entity.take::<LeashableToConfig>()
                && config.unleash_on_removal
            {
                entity.insert(LostLeashableTo);
            }
        },
    )
}
