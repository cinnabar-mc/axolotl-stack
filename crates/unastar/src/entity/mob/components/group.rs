//! Fight-or-flight state: `minecraft:group_size` (counted by
//! `mob::ai::group`) and `minecraft:attack_cooldown` (run by
//! `mob::life::attack_cooldown`).

use bevy_ecs::prelude::*;
use rand::Rng;
use thiserror::Error;
use unastar_data::actor_components::body::{self, TimerTime};
use unastar_rules::filter::Filter;

use super::common::{FilterError, SelfEvent, SelfEventError, filter, self_event};
use crate::ecs::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::definition::{
    ComponentCompileError, ComponentError, ComponentKindsBuilder, DefinitionError,
};
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Why one of these bodies cannot be compiled.
#[derive(Debug, Error)]
pub enum GroupError {
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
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

/// A running `minecraft:attack_cooldown`. The filters that keep the mob from
/// attacking test that it carries the component.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct AttackCooldown {
    pub until_tick: u64,
    pub on_complete: Option<SelfEvent>,
}

/// The authored cooldown, in ticks.
#[derive(Debug, Clone, PartialEq)]
struct CooldownConfig {
    min_ticks: u64,
    max_ticks: u64,
    on_complete: Option<SelfEvent>,
}

/// Register the group size and attack cooldown kinds.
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
    )?;
    builder.register(
        |b: body::AttackCooldown| compile_cooldown(b).map_err(ComponentCompileError::from),
        |config: &CooldownConfig, entity| {
            let config = config.clone();
            let until_tick = entity.world_scope(|world| {
                let now = world
                    .get_resource::<TickCounter>()
                    .map_or(0, |tick| tick.current);
                now + world
                    .get_resource_or_init::<EntityRandom>()
                    .0
                    .gen_range(config.min_ticks..=config.max_ticks)
            });
            entity.insert(AttackCooldown {
                until_tick,
                on_complete: config.on_complete,
            });
        },
        |entity| {
            entity.remove::<AttackCooldown>();
        },
    )
}

fn compile_cooldown(b: body::AttackCooldown) -> Result<CooldownConfig, GroupError> {
    let (min, max) = match b.attack_cooldown_time {
        TimerTime::Seconds(seconds) => (seconds, seconds),
        TimerTime::Range([min, max]) => (min, max),
    };
    let min_ticks = (min.max(0.0) * TICKS_PER_SECOND) as u64;
    Ok(CooldownConfig {
        min_ticks,
        max_ticks: ((max.max(0.0) * TICKS_PER_SECOND) as u64).max(min_ticks),
        on_complete: b
            .attack_cooldown_complete_event
            .as_ref()
            .map(self_event)
            .transpose()?,
    })
}
