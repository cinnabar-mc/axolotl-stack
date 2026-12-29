//! The panda's components: `minecraft:giveable` (`mob::interaction::give`)
//! and the goals that make a panda sit, lie down, snack, hide from thunder,
//! sneeze and roll (run by `mob::ai::panda`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, FloatRange, ItemDescriptor};

use super::common::{
    ItemMatcher, ItemNameError, SelfEvent, SelfEventError, UnknownLootTable, insert,
    insert_infallible, items, loot_table, self_event,
};
use super::hostile::{HostileError, TargetEntry, controls, entries};
use super::ram::TickRange;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Why one of the panda's bodies cannot be compiled.
#[derive(Debug, Error)]
pub enum PandaError {
    #[error("snacking item {0:?} is not a name")]
    Snack(ItemDescriptor),
    #[error("behavior.scared sound_delay is not implemented")]
    ScaredSound,
    #[error(transparent)]
    Item(#[from] ItemNameError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error(transparent)]
    Table(#[from] UnknownLootTable),
    #[error(transparent)]
    Target(#[from] HostileError),
}

impl ComponentError for PandaError {}

/// `minecraft:giveable`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct GiveableConfig {
    pub triggers: Arc<[GiveTrigger]>,
}

/// One set of items the mob takes.
#[derive(Debug, Clone, PartialEq)]
pub struct GiveTrigger {
    pub items: Arc<[ItemMatcher]>,
    pub cooldown_ticks: u64,
    pub on_give: Option<SelfEvent>,
}

/// `minecraft:behavior.lay_down`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct LayDownGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// One in this many ticks it lies down, and gets up again.
    pub interval: i32,
    pub stop_interval: i32,
}

/// `minecraft:behavior.random_sitting`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct RandomSittingGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Chances per tick.
    pub start_chance: f32,
    pub stop_chance: f32,
    pub cooldown_ticks: u64,
    pub min_sit_ticks: u64,
}

/// `minecraft:behavior.snacking`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SnackingGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub items: Arc<[ItemMatcher]>,
    pub cooldown: TickRange,
    /// `snacking_stop_chance`. Not what ends a snack on BDS, and not used:
    /// see [`crate::entity::mob::constants::DONE_ONE_IN`].
    pub stop_chance: f32,
}

impl SnackingGoal {
    pub fn eats(&self, item_id: &str, aux: i16) -> bool {
        self.items.iter().any(|item| item.matches(item_id, aux))
    }
}

/// `minecraft:behavior.scared`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct ScaredGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
}

/// `minecraft:behavior.sneeze`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SneezeGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Chance per tick.
    pub probability: f32,
    pub cooldown_ticks: u64,
    pub prepare_ticks: u64,
    pub prepare_sound: Option<Arc<str>>,
    pub sound: Option<Arc<str>>,
    /// Mobs within this distance that match an entry jump.
    pub within_radius: f64,
    pub startles: Arc<[TargetEntry]>,
    pub drop_chance: f32,
    pub loot: Option<Arc<str>>,
}

/// `minecraft:behavior.roll`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct RollGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Chance per tick.
    pub probability: f32,
}

/// Register the panda's kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    let still = GoalControls::MOVE | GoalControls::LOOK | GoalControls::JUMP;
    insert(builder, compile_giveable)?;
    insert_infallible(builder, move |b: body::BehaviorLayDown| LayDownGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, still),
        interval: b.interval.max(1),
        stop_interval: b.random_stop_interval.max(1),
    })?;
    insert_infallible(builder, move |b: body::BehaviorRandomSitting| {
        RandomSittingGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, still),
            start_chance: b.start_chance,
            stop_chance: b.stop_chance,
            cooldown_ticks: ticks(b.cooldown),
            min_sit_ticks: ticks(b.min_sit_time),
        }
    })?;
    insert(builder, compile_snacking)?;
    insert(builder, move |b: body::BehaviorScared| {
        if b.sound_delay != 0 {
            return Err(PandaError::ScaredSound);
        }
        Ok(ScaredGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, still),
        })
    })?;
    insert(builder, compile_sneeze)?;
    insert_infallible(builder, move |b: body::BehaviorRoll| RollGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, still),
        probability: b.probability,
    })
}

fn ticks(seconds: f32) -> u64 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as u64
}

fn compile_giveable(b: body::Giveable) -> Result<GiveableConfig, PandaError> {
    let triggers = b
        .triggers
        .iter()
        .map(|trigger| {
            Ok(GiveTrigger {
                items: items(trigger.items.iter().map(String::as_str))?,
                cooldown_ticks: ticks(trigger.cooldown),
                on_give: trigger.on_give.as_ref().map(self_event).transpose()?,
            })
        })
        .collect::<Result<Vec<_>, PandaError>>()?;
    Ok(GiveableConfig {
        triggers: triggers.into(),
    })
}

fn compile_snacking(b: body::BehaviorSnacking) -> Result<SnackingGoal, PandaError> {
    // Vanilla writes `{"name": "minecraft:bamboo"}`.
    let names = b
        .items
        .iter()
        .map(|item| match item {
            ItemDescriptor::String(name) => Ok(name.as_str()),
            ItemDescriptor::Map(fields) => fields
                .get("name")
                .filter(|_| fields.len() == 1)
                .map(String::as_str)
                .ok_or_else(|| PandaError::Snack(item.clone())),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(SnackingGoal {
        priority: b.priority,
        controls: controls(
            &b.control_flags,
            GoalControls::MOVE | GoalControls::LOOK | GoalControls::JUMP,
        ),
        items: items(names)?,
        cooldown: TickRange::seconds(FloatRange {
            min: b.snacking_cooldown_min,
            max: b.snacking_cooldown,
        }),
        stop_chance: b.snacking_stop_chance,
    })
}

fn compile_sneeze(b: body::BehaviorSneeze) -> Result<SneezeGoal, PandaError> {
    let sound = |name: String| (!name.is_empty()).then(|| Arc::from(name));
    Ok(SneezeGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        probability: b.probability,
        cooldown_ticks: ticks(b.cooldown_time),
        prepare_ticks: ticks(b.prepare_time),
        prepare_sound: sound(b.prepare_sound),
        sound: sound(b.sound),
        within_radius: f64::from(b.within_radius),
        startles: entries(&b.entity_types)?,
        drop_chance: b.drop_item_chance,
        loot: (!b.loot_table.is_empty())
            .then(|| loot_table(&b.loot_table))
            .transpose()?,
    })
}
