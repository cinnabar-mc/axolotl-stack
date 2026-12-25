//! The dolphin's components: `minecraft:behavior.swim_up_for_breath`,
//! `random_breach` and `swim_with_entity` (run by `mob::ai::dolphin`) and
//! `minecraft:bribeable` (`mob::interaction::bribe`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body;
use unastar_rules::filter::Filter;

use super::common::{
    FilterError, ItemMatcher, ItemNameError, filter, insert, insert_infallible, items,
};
use super::hostile::controls;
use super::shore::ticks;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// Why a dolphin component cannot be compiled.
#[derive(Debug, Error)]
pub enum DolphinError {
    #[error("swim_up_for_breath material {0:?} is not implemented (only water is)")]
    Material(String),
    #[error("swim_with_entity's entity types cannot be checked: {0}")]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Item(#[from] ItemNameError),
}

impl ComponentError for DolphinError {}

/// The largest search a goal here makes, whatever a pack authors: blocks up,
/// and blocks aside.
const MAX_CLIMB: i32 = 32;
const MAX_ASIDE: i32 = 32;
/// The farthest a treasure is looked for, in chunks.
const MAX_TREASURE_CHUNKS: i32 = 32;

/// `minecraft:behavior.swim_up_for_breath`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct SwimUpForBreathGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// How far up and aside air is looked for.
    pub height: i32,
    pub radius: i32,
    pub speed_multiplier: f32,
}

/// `minecraft:behavior.random_breach`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct RandomBreachGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// 1-in-`interval` chance per tick to start; 0 starts every tick.
    pub interval: i32,
    pub xz_dist: i32,
    pub y_dist: i32,
    pub cooldown_ticks: u32,
    pub speed_multiplier: f32,
}

/// `minecraft:behavior.swim_with_entity`. `stop_distance` (5, less than the
/// `catch_up_threshold` of 12) is not used: what it does is not measured.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SwimWithEntityGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Whom it swims with: any one of these passing.
    pub types: Arc<[Filter]>,
    /// Chance per tick to start.
    pub success_rate: f32,
    /// Chance per check to leave one that no longer swims.
    pub chance_to_stop: f32,
    pub check_ticks: u32,
    /// Beyond this it swims `catch_up_multiplier` times as fast.
    pub catch_up_distance: f64,
    pub catch_up_multiplier: f32,
    /// Within this it swims alongside, the way the other one goes.
    pub match_distance: f64,
    pub speed_multiplier: f32,
    pub search_range: f64,
}

/// `minecraft:behavior.find_underwater_treasure`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct FindTreasureGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// How far it looks, in chunks.
    pub range: i32,
    pub speed_multiplier: f32,
    /// How far it swims before it stops.
    pub stop_distance: f64,
}

/// `minecraft:bribeable`.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct BribeableConfig {
    pub items: Arc<[ItemMatcher]>,
    pub cooldown_ticks: u32,
}

/// Register the dolphin component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, |b: body::BehaviorSwimUpForBreath| {
        if b.material_type != "water" {
            return Err(DolphinError::Material(b.material_type));
        }
        Ok(SwimUpForBreathGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            height: b.search_height.clamp(1, MAX_CLIMB),
            radius: b.search_radius.clamp(0, MAX_ASIDE),
            speed_multiplier: b.speed_mod,
        })
    })?;
    insert_infallible(builder, |b: body::BehaviorRandomBreach| RandomBreachGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::JUMP),
        interval: b.interval,
        // Published: at least 1.
        xz_dist: b.xz_dist.clamp(1, MAX_ASIDE),
        y_dist: b.y_dist.clamp(1, MAX_CLIMB),
        cooldown_ticks: ticks(b.cooldown_time),
        speed_multiplier: b.speed_multiplier,
    })?;
    insert(builder, compile_swim_with_entity)?;
    insert_infallible(builder, |b: body::BehaviorFindUnderwaterTreasure| {
        FindTreasureGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            range: b.search_range.clamp(0, MAX_TREASURE_CHUNKS),
            speed_multiplier: b.speed_multiplier,
            stop_distance: f64::from(b.stop_distance.max(0.0)),
        }
    })?;
    insert(builder, |b: body::Bribeable| {
        let names = b.bribe_items.unwrap_or_default();
        Ok::<_, DolphinError>(BribeableConfig {
            items: items(names.iter().map(String::as_str))?,
            cooldown_ticks: ticks(b.bribe_cooldown),
        })
    })
}

fn compile_swim_with_entity(
    b: body::BehaviorSwimWithEntity,
) -> Result<SwimWithEntityGoal, DolphinError> {
    let types = b
        .entity_types
        .iter()
        .map(|entry| match &entry.filters {
            Some(json) => filter(json),
            None => Ok(Filter::always()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(SwimWithEntityGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        types: types.into(),
        success_rate: b.success_rate,
        chance_to_stop: b.chance_to_stop,
        check_ticks: ticks(b.state_check_interval).max(1),
        catch_up_distance: f64::from(b.catch_up_threshold.max(0.0)),
        catch_up_multiplier: b.catch_up_multiplier,
        match_distance: f64::from(b.match_direction_threshold.max(0.0)),
        speed_multiplier: b.speed_multiplier,
        search_range: f64::from(b.search_range.max(0.0)).min(f64::from(MAX_ASIDE)),
    })
}
