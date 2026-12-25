//! `minecraft:mob_effect`: the effect a mob gives the actors that come close
//! (the pufferfish's poison), run by `mob::ai::effect_aura`.

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, MobEffectTime};
use unastar_rules::filter::Filter;

use super::common::{FilterError, filter, insert};
use crate::entity::components::EffectType;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Why a `minecraft:mob_effect` body cannot be compiled.
#[derive(Debug, Error)]
pub enum EffectAuraError {
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error("mob_effect names no effect {0:?}")]
    UnknownEffect(String),
    #[error("mob_effect effect_time {0:?} is not implemented")]
    EffectTime(String),
}

impl ComponentError for EffectAuraError {}

/// `minecraft:mob_effect`: matching actors whose box comes within `range` of
/// the mob's box get `effect`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct EffectAuraConfig {
    pub effect: EffectType,
    pub range: f64,
    pub duration_ticks: u32,
    pub cooldown_ticks: u32,
    pub ambient: bool,
    pub filter: Filter,
}

/// The server tick before which an effect aura gives nothing.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct EffectAuraCooldown(pub u64);

/// Whole ticks in `seconds` (fractions dropped, negative is none).
fn ticks(seconds: f32) -> u32 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as u32
}

fn compile(b: body::MobEffect) -> Result<EffectAuraConfig, EffectAuraError> {
    let duration_ticks = match b.effect_time {
        MobEffectTime::Seconds(seconds) => ticks(seconds),
        MobEffectTime::Named(name) => return Err(EffectAuraError::EffectTime(name)),
    };
    Ok(EffectAuraConfig {
        effect: EffectType::from_name(&b.mob_effect)
            .ok_or(EffectAuraError::UnknownEffect(b.mob_effect))?,
        range: f64::from(b.effect_range.max(0.0)),
        duration_ticks,
        cooldown_ticks: ticks(b.cooldown_time),
        ambient: b.ambient,
        filter: match &b.entity_filter {
            Some(json) => filter(json)?,
            None => Filter::always(),
        },
    })
}

/// Register the effect aura kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile)
}
