//! What villagers and their golems do for the village: having children
//! (`behavior.make_love`, `behavior.receive_love`), sharing food
//! (`behavior.share_items`), farming (`behavior.harvest_farm_block`,
//! `behavior.fertilize_farm_block` and the composting of
//! `behavior.work_composter`) and defending it
//! (`behavior.defend_village_target`). They run in `mob::village::love`,
//! `mob::ai::{courtship, share, farm, defend}` and `server::game::farming`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body;

use super::common::{insert, insert_infallible};
use super::goals::GoalBase;
use super::hostile::{
    HostileError, TargetEntry, TargetGoalBase, controls, entries, seconds_to_ticks,
};
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// The widest and highest a farmer searches, whatever a definition asks for.
const MAX_FARM_RANGE: i32 = 16;
const MAX_FARM_HEIGHT: i32 = 4;

/// `minecraft:behavior.defend_village_target`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct DefendVillageGoal {
    pub base: TargetGoalBase,
    /// The chance per tick to turn on an enemy, `0..=1`.
    pub chance: f32,
}

/// `minecraft:behavior.make_love`: the villager looks for a mate.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MakeLoveGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
}

/// `minecraft:behavior.receive_love`: the villager stops for one that found
/// it.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ReceiveLoveGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
}

/// `minecraft:behavior.share_items`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ShareItemsGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    /// Who it gives to.
    pub entries: Arc<[TargetEntry]>,
    pub goal_radius: f64,
    pub max_dist: f64,
}

/// Where and how often a farmer looks for work.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FarmSearch {
    /// Blocks sideways.
    pub range: i32,
    /// Blocks up and down.
    pub height: i32,
    /// Random blocks looked at in one search; 0 looks at all of them.
    pub count: u32,
    /// A search that found nothing is repeated within this many ticks.
    pub cooldown_ticks: u64,
    /// The farmer works on a block this near.
    pub goal_radius: f64,
}

/// `minecraft:behavior.harvest_farm_block`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct HarvestFarmGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    pub search: FarmSearch,
    /// The first search comes within this many ticks.
    pub first_search_ticks: u64,
    /// Ticks from one block to the next.
    pub rest_ticks: u64,
}

/// `minecraft:behavior.fertilize_farm_block`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct FertilizeFarmGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    pub search: FarmSearch,
    /// Bone meal used on one crop at most.
    pub uses: u32,
}

/// How a farmer uses its composter while it works there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompostRules {
    /// Ticks between two uses, at least and at most.
    pub interval: (u64, u64),
    /// Uses in one stretch of work.
    pub uses: u32,
    /// Items put in at one use.
    pub items: u32,
    /// Items of a kind it keeps.
    pub keep: u32,
    pub fills: bool,
    pub empties: bool,
}

impl CompostRules {
    pub fn new(b: &body::BehaviorWorkComposter) -> Self {
        let count = |value: i32| u32::try_from(value).unwrap_or(0);
        let least = u64::from(count(b.use_block_min)).max(1);
        Self {
            interval: (least, u64::from(count(b.use_block_max)).max(least)),
            uses: count(b.block_interaction_max),
            items: count(b.items_per_use_max),
            keep: count(b.min_item_count),
            fills: b.can_fill_composter,
            empties: b.can_empty_composter,
        }
    }
}

fn ticks(seconds: f32) -> u64 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as u64
}

fn base(priority: i32, speed_multiplier: f32) -> GoalBase {
    GoalBase {
        priority,
        speed_multiplier,
    }
}

/// Register the component kinds of village life.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, |b: body::BehaviorDefendVillageTarget| {
        Ok::<_, HostileError>(DefendVillageGoal {
            base: TargetGoalBase {
                priority: b.priority,
                entries: entries(&b.entity_types)?,
                attack_owner: b.attack_owner,
                must_reach: b.must_reach,
                must_see: b.must_see,
                must_see_forget_ticks: seconds_to_ticks(b.must_see_forget_duration),
                persist_ticks: seconds_to_ticks(b.persist_time),
            },
            chance: b.attack_chance.clamp(0.0, 1.0),
        })
    })?;
    insert_infallible(builder, |b: body::BehaviorMakeLove| MakeLoveGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
    })?;
    insert_infallible(builder, |b: body::BehaviorReceiveLove| ReceiveLoveGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
    })?;
    insert(builder, |b: body::BehaviorShareItems| {
        Ok::<_, HostileError>(ShareItemsGoal {
            base: base(b.priority, b.speed_multiplier),
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            entries: entries(&b.entity_types)?,
            goal_radius: f64::from(b.goal_radius),
            max_dist: f64::from(b.max_dist),
        })
    })?;
    insert_infallible(builder, |b: body::BehaviorHarvestFarmBlock| {
        HarvestFarmGoal {
            base: base(b.priority, b.speed_multiplier),
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            search: FarmSearch {
                range: b.search_range.clamp(0, MAX_FARM_RANGE),
                height: b.search_height.clamp(0, MAX_FARM_HEIGHT),
                count: u32::try_from(b.search_count).unwrap_or(0),
                cooldown_ticks: ticks(b.search_cooldown_max_seconds),
                goal_radius: f64::from(b.goal_radius),
            },
            first_search_ticks: ticks(b.max_seconds_before_search),
            rest_ticks: ticks(b.seconds_until_new_task),
        }
    })?;
    insert_infallible(builder, |b: body::BehaviorFertilizeFarmBlock| {
        FertilizeFarmGoal {
            base: base(b.priority, b.speed_multiplier),
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            search: FarmSearch {
                range: b.search_range.clamp(0, MAX_FARM_RANGE),
                height: b.search_height.clamp(0, MAX_FARM_HEIGHT),
                count: u32::try_from(b.search_count).unwrap_or(0),
                cooldown_ticks: ticks(b.search_cooldown_max_seconds),
                goal_radius: f64::from(b.goal_radius),
            },
            uses: u32::try_from(b.max_fertilizer_usage).unwrap_or(0),
        }
    })
}
