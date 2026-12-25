//! `minecraft:behavior.raid_garden`: a mob that eats crops (the rabbit's
//! carrots) or picks berries (the fox), run by `mob::ai::raid_garden`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body;

use super::common::{UnknownBlock, block_entry, insert};
use super::goals::GoalBase;
use super::hostile::controls;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;
use crate::registry::block::StateValue;
use crate::server::game::growth::harvest;

/// The state property that holds a crop's growth stage.
pub const GROWTH_STATE: &str = "growth";
/// A crop's last growth stage.
pub const RIPE_GROWTH: i32 = 7;
/// The largest search the goal makes, whatever a definition asks for.
const MAX_SEARCH_RANGE: i32 = 16;
const MAX_SEARCH_HEIGHT: i32 = 8;

/// Why a `behavior.raid_garden` body cannot be compiled.
#[derive(Debug, Error)]
pub enum RaidGardenError {
    #[error(transparent)]
    Block(#[from] UnknownBlock),
    #[error("raid_garden eats {0}, which has no growth stages or berries; that is not implemented")]
    NoGrowth(String),
}

impl ComponentError for RaidGardenError {}

/// `minecraft:behavior.raid_garden`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct RaidGardenGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    /// First and last runtime id of each crop it eats.
    pub crops: Arc<[(u32, u32)]>,
    /// The states of the plants it picks berries from, bearing some.
    pub berries: Arc<[u32]>,
    pub search_range: i32,
    pub search_height: i32,
    /// Horizontal distance to the crop's centre that counts as there.
    pub goal_radius: f64,
    pub initial_eat_ticks: u32,
    pub eat_ticks: u32,
    pub full_ticks: u32,
    /// Bites until the mob is full; `None` for no limit.
    pub max_to_eat: Option<u32>,
}

impl RaidGardenGoal {
    /// Whether the mob eats the block state `state`.
    pub fn eats(&self, state: u32) -> bool {
        self.crops
            .iter()
            .any(|&(first, last)| (first..=last).contains(&state))
            || self.picks(state)
    }

    /// Whether `state` bears berries the mob picks.
    pub fn picks(&self, state: u32) -> bool {
        self.berries.contains(&state)
    }
}

/// Register the raid garden goal kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile)
}

fn compile(b: body::BehaviorRaidGarden) -> Result<RaidGardenGoal, RaidGardenError> {
    let (mut crops, mut berries) = (Vec::new(), Vec::new());
    for name in &b.blocks {
        let entry = block_entry(name)?;
        let bearing: Vec<u32> = (entry.min_state_id..=entry.max_state_id)
            .filter(|&state| harvest::picked(entry, state).is_some())
            .collect();
        if !bearing.is_empty() {
            berries.extend(bearing);
        } else if let Some(StateValue::Int(_)) =
            entry.state_value(entry.default_state_id, GROWTH_STATE)
        {
            crops.push((entry.min_state_id, entry.max_state_id));
        } else {
            return Err(RaidGardenError::NoGrowth(name.clone()));
        }
    }
    let ticks = |seconds: i32| (seconds.max(0) as f32 * TICKS_PER_SECOND) as u32;
    Ok(RaidGardenGoal {
        base: GoalBase {
            priority: b.priority,
            speed_multiplier: b.speed_multiplier,
        },
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        crops: crops.into(),
        berries: berries.into(),
        search_range: b.search_range.clamp(0, MAX_SEARCH_RANGE),
        search_height: b.search_height.clamp(0, MAX_SEARCH_HEIGHT),
        goal_radius: f64::from(b.goal_radius),
        initial_eat_ticks: ticks(b.initial_eat_delay),
        eat_ticks: ticks(b.eat_delay),
        full_ticks: ticks(b.full_delay),
        max_to_eat: u32::try_from(b.max_to_eat).ok().filter(|&max| max > 0),
    })
}
