//! Components of the animals a player tames by riding and then steers:
//! `minecraft:tamemount` with `minecraft:behavior.run_around_like_crazy`,
//! `minecraft:behavior.player_ride_tamed`,
//! `minecraft:input_ground_controlled`, `minecraft:can_power_jump` and
//! `minecraft:horse.jump_strength`; and the horse that is a trap
//! (`minecraft:behavior.skeleton_horse_trap`). The engine is `mob::mounts`, the goals
//! `mob::ai::ride_tamed`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use bevy_ecs::world::EntityWorldMut;
use jolyne::valentine::actor_flags;
use rand::Rng;
use thiserror::Error;
use unastar_data::actor_components::ActorComponent;
use unastar_data::actor_components::body::{self, EventTrigger, ItemDescriptor};

use super::common::{
    ItemMatcher, ItemNameError, SelfEvent, SelfEventError, insert_infallible, self_event,
};
use super::hostile::controls;
use crate::ecs::resources::TickCounter;
use crate::entity::definition::components::{Drawn, draw, note_range};
use crate::entity::definition::flags::register_flag;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::constants::TICKS_PER_SECOND;
use crate::entity::mob::mounts::stats::set_jump_strength;
use crate::entity::mob::mounts::temper::Temper;

/// Why a mount component cannot be compiled.
#[derive(Debug, Error)]
pub enum MountError {
    #[error("tamemount item {0} is not a name")]
    TameItem(String),
    #[error("tamemount tempers {min} to {max} are no range")]
    Tempers { min: i32, max: i32 },
    #[error(transparent)]
    Item(#[from] ItemNameError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
}

impl ComponentError for MountError {}

/// `minecraft:tamemount`. A mob has it only while it is wild.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct TamemountConfig {
    pub min_temper: i32,
    pub max_temper: i32,
    /// Added to the temper by every ride that does not tame.
    pub attempt_temper_mod: i32,
    /// The items it eats and what each adds to its temper.
    pub feed_items: Arc<[(ItemMatcher, i32)]>,
    /// The items that anger it.
    pub reject_items: Arc<[ItemMatcher]>,
    pub tame_event: Option<SelfEvent>,
}

/// `minecraft:behavior.run_around_like_crazy`: a wild mount runs about with
/// its rider until it is tamed or throws the rider off.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct RunAroundGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
}

/// `minecraft:behavior.player_ride_tamed`: the player in the first seat
/// drives the mount, when it is [`WasdControlled`].
#[derive(Component, Debug, Clone, PartialEq)]
pub struct RideTamedGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
}

/// `minecraft:input_ground_controlled`: the mount goes where the keys of its
/// driver say. Its `WASD_CONTROLLED` flag is up only while somebody drives
/// (a saddled horse nobody sits on has it clear on BDS 1.26.51).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct WasdControlled;

/// `minecraft:behavior.skeleton_horse_trap` (run by `mob::mounts::trap`).
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[component(storage = "SparseSet")]
pub struct SkeletonTrap {
    /// A player this near springs it.
    pub radius: f64,
    /// It is gone at this tick. A restored trap waits anew.
    pub until_tick: u64,
}

/// What a [`SkeletonTrap`] is made of when the component is applied.
struct TrapSpec {
    radius: f64,
    ticks: u64,
}

/// Register the mount component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Tamemount| Ok(compile_tamemount(b)?),
        |config: &TamemountConfig, entity| {
            if !entity.contains::<Temper>() {
                let (min, max) = (config.min_temper, config.max_temper);
                let temper = draw(entity, |rng| rng.gen_range(min..=max));
                entity.insert(Temper(temper));
            }
            entity.insert(config.clone());
        },
        |entity| {
            entity.remove::<(TamemountConfig, Temper)>();
        },
    )?;
    insert_infallible(builder, |b: body::BehaviorRunAroundLikeCrazy| {
        RunAroundGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            speed_multiplier: b.speed_multiplier,
        }
    })?;
    insert_infallible(builder, |b: body::BehaviorPlayerRideTamed| RideTamedGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
    })?;
    builder.register(
        |_: body::InputGroundControlled| Ok(WasdControlled),
        |value, entity| {
            entity.insert(*value);
            // A mob that always heeds the keys shows it from the start (the
            // skeleton horse's BDS 1.26.51 summon).
            if entity.get::<MobKind>().is_some_and(|kind| {
                let name = ActorComponent::InputGroundControlled.name();
                kind.0.source.components.contains_key(name)
            }) {
                set_flag(entity, actor_flags::WASD_CONTROLLED, true);
            }
        },
        |entity| {
            entity.remove::<WasdControlled>();
            set_flag(entity, actor_flags::WASD_CONTROLLED, false);
        },
    )?;
    builder.register(
        |b: body::BehaviorSkeletonHorseTrap| {
            Ok(TrapSpec {
                radius: f64::from(b.within_radius),
                ticks: (b.duration.max(0.0) * TICKS_PER_SECOND) as u64,
            })
        },
        |spec, entity| {
            let now = entity
                .world()
                .get_resource::<TickCounter>()
                .map_or(0, |tick| tick.current);
            entity.insert(SkeletonTrap {
                radius: spec.radius,
                until_tick: now + spec.ticks,
            });
        },
        |entity| {
            entity.remove::<SkeletonTrap>();
        },
    )?;
    register_flag::<body::CanPowerJump, { actor_flags::CAN_POWER_JUMP }>(builder)?;
    builder.register(
        |b: body::HorseJumpStrength| Ok(Drawn::compile(&b.value, "value")?),
        apply_jump_strength,
        |entity| {
            entity.remove::<crate::entity::mob::mounts::stats::JumpStrength>();
        },
    )
}

fn apply_jump_strength(strength: &Drawn<f32>, entity: &mut EntityWorldMut<'_>) {
    let value = match *strength {
        Drawn::Fixed(value) => value,
        Drawn::Range(min, max) => {
            note_range(entity, |ranges| ranges.jump = Some((min, max)));
            draw(entity, |rng| rng.gen_range(min..=max))
        }
    };
    set_jump_strength(entity, value);
}

fn item(descriptor: &ItemDescriptor) -> Result<ItemMatcher, MountError> {
    match descriptor {
        ItemDescriptor::String(name) => Ok(ItemMatcher::parse(name)?),
        ItemDescriptor::Map(fields) => Err(MountError::TameItem(format!("{fields:?}"))),
    }
}

fn compile_tamemount(b: body::Tamemount) -> Result<TamemountConfig, MountError> {
    if b.min_temper > b.max_temper {
        return Err(MountError::Tempers {
            min: b.min_temper,
            max: b.max_temper,
        });
    }
    let feed_items = b
        .feed_items
        .iter()
        .map(|food| Ok((item(&food.item)?, food.temper_mod)))
        .collect::<Result<Vec<_>, MountError>>()?;
    let reject_items = b
        .auto_reject_items
        .iter()
        .map(|rejected| item(&rejected.item))
        .collect::<Result<Vec<_>, MountError>>()?;
    let tame_event = (!b.tame_event.event.is_empty())
        .then(|| self_event(&EventTrigger::Trigger(b.tame_event)))
        .transpose()?;
    Ok(TamemountConfig {
        min_temper: b.min_temper,
        max_temper: b.max_temper,
        attempt_temper_mod: b.attempt_temper_mod,
        feed_items: feed_items.into(),
        reject_items: reject_items.into(),
        tame_event,
    })
}
