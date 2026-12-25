//! Where who lives in a village walks, and what a walk costs it:
//! `minecraft:behavior.explore_outskirts`, `.inspect_bookshelf`,
//! `.move_indoors`, `.move_outdoors`, `.play`, `.move_through_village` and
//! `.stroll_towards_village` (run by `mob::ai::village_walks`), and
//! `minecraft:preferred_path` (`mob::ai::path`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use unastar_data::actor_components::body::{self, BlockDescriptor};

use super::common::{UnknownBlock, block_entry, insert, insert_infallible};
use super::goals::GoalBase;
use super::hostile::{HostileError, TargetEntry, controls, entries};
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// The widest and highest any of these goals searches, and the most tries of
/// one search, whatever a definition asks for.
const MAX_RANGE: i32 = 16;
const MAX_HEIGHT: i32 = 8;
const MAX_COUNT: u32 = 16;
const BOOKSHELF: &str = "minecraft:bookshelf";

/// `minecraft:behavior.explore_outskirts`: the mob walks to the edge of its
/// village and looks around there.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ExploreOutskirtsGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    /// How far outside the bounds the point it goes to may be.
    pub beyond: f64,
    /// It explores only this near the border.
    pub margin: DVec3,
    /// Ticks the way there may take.
    pub travel_ticks: u64,
    /// Ticks between two points it explores; it explores for the most of them.
    pub wait: (u64, u64),
    /// The later waits are shorter by this factor.
    pub ratio: f64,
    /// It is there this near.
    pub near: f64,
    /// The smallest perimeter of a village with outskirts.
    pub perimeter: f64,
    /// How far (sideways, up and down) the next point is from the first.
    pub next: (i32, i32),
}

/// Where a goal looks for a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpotSearch {
    pub range: i32,
    pub height: i32,
    /// Random places looked at; 0 looks at all of them.
    pub count: u32,
}

impl SpotSearch {
    fn new(range: i32, height: i32, count: i32) -> Self {
        Self {
            range: range.clamp(0, MAX_RANGE),
            height: height.clamp(0, MAX_HEIGHT),
            count: u32::try_from(count).unwrap_or(0).min(MAX_COUNT),
        }
    }
}

/// `minecraft:behavior.inspect_bookshelf`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct InspectBookshelfGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    pub search: SpotSearch,
    pub radius: f64,
    /// First and last runtime id of the bookshelf's states.
    pub shelves: (u32, u32),
}

/// `minecraft:behavior.move_indoors`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MoveIndoorsGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    /// Ticks before it tries again when it finds no way.
    pub timeout_ticks: u64,
}

/// `minecraft:behavior.move_outdoors`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MoveOutdoorsGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    pub search: SpotSearch,
    pub radius: f64,
    pub timeout_ticks: u64,
}

/// `minecraft:behavior.play`: children run after each other.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct PlayGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    /// The chance per tick to start.
    pub chance: f32,
    /// How near it runs to its friend.
    pub follow: f64,
    /// How far from it friends are.
    pub area: DVec3,
    pub friends: Arc<[TargetEntry]>,
    pub ticks: u64,
    /// How far (sideways, up and down) it runs without a friend.
    pub run: (i32, i32),
}

/// `minecraft:behavior.stroll_towards_village`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct StrollTowardsVillageGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    pub cooldown_ticks: u64,
    pub radius: f64,
    pub range: f64,
    /// The chance per tick to start.
    pub chance: f32,
}

/// `minecraft:behavior.move_through_village`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MoveThroughVillageGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    pub only_at_night: bool,
}

/// `minecraft:preferred_path`: what a step of a walk costs besides its length.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct PreferredPath {
    /// A step onto a block no set lists.
    default_cost: f64,
    pub jump_cost: f64,
    /// The highest drop a path takes.
    pub max_fall: f64,
    /// First and last runtime id of a block's states and what a step onto it
    /// costs, by id.
    costs: Arc<[(u32, u32, f64)]>,
}

impl PreferredPath {
    /// What a step onto a block of `state` costs.
    pub fn cost(&self, state: u32) -> f64 {
        let after = self.costs.partition_point(|(first, ..)| *first <= state);
        self.costs[..after]
            .last()
            .filter(|(_, last, _)| state <= *last)
            .map_or(self.default_cost, |(.., cost)| *cost)
    }

    #[cfg(test)]
    pub(crate) fn test(default_cost: f64, jump_cost: f64, blocks: &[(&str, f64)]) -> Self {
        let mut costs: Vec<_> = blocks
            .iter()
            .map(|(name, cost)| {
                let entry = block_entry(name).unwrap();
                (entry.min_state_id, entry.max_state_id, *cost)
            })
            .collect();
        costs.sort_by_key(|(first, ..)| *first);
        Self {
            default_cost,
            jump_cost,
            max_fall: 3.0,
            costs: costs.into(),
        }
    }

    fn new(b: &body::PreferredPath) -> Result<Self, PathError> {
        let mut costs: Vec<(u32, u32, f64)> = Vec::new();
        for set in &b.preferred_path_blocks {
            let cost = f64::from(set.cost.unwrap_or(0.0)).max(0.0);
            for block in &set.blocks {
                let BlockDescriptor::String(name) = block else {
                    return Err(PathError::Descriptor);
                };
                let entry = block_entry(name)?;
                // A block that two sets list keeps the first cost.
                if !costs.iter().any(|known| known.0 == entry.min_state_id) {
                    costs.push((entry.min_state_id, entry.max_state_id, cost));
                }
            }
        }
        costs.sort_by_key(|(first, ..)| *first);
        Ok(Self {
            default_cost: f64::from(b.default_block_cost).max(0.0),
            jump_cost: f64::from(b.jump_cost).max(0.0),
            max_fall: f64::from(b.max_fall_blocks.max(0)),
            costs: costs.into(),
        })
    }
}

/// Why a `minecraft:preferred_path` cannot be compiled.
#[derive(Debug, thiserror::Error)]
pub enum PathError {
    #[error("preferred_path_blocks by states or tags are not implemented")]
    Descriptor,
    #[error(transparent)]
    Block(#[from] UnknownBlock),
}

impl crate::entity::definition::ComponentError for PathError {}

fn ticks(seconds: f32) -> u64 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as u64
}

fn base(priority: i32, speed_multiplier: f32) -> GoalBase {
    GoalBase {
        priority,
        speed_multiplier,
    }
}

pub(super) fn vector(value: &body::Vec3) -> DVec3 {
    let (x, y, z) = match value {
        body::Vec3::Array([x, y, z]) => (*x, *y, *z),
        body::Vec3::Vec3Object(v) => (v.x, v.y, v.z),
    };
    let most = DVec3::splat(f64::from(MAX_RANGE));
    DVec3::new(f64::from(x), f64::from(y), f64::from(z)).clamp(DVec3::ZERO, most)
}

const WALK: GoalControls = GoalControls::MOVE;

/// Register the goals' kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |b: body::BehaviorExploreOutskirts| {
        let least = ticks(b.min_wait_time).max(1);
        ExploreOutskirtsGoal {
            base: base(b.priority, b.speed_multiplier),
            controls: controls(&b.control_flags, WALK),
            beyond: f64::from(b.explore_dist).clamp(0.0, f64::from(MAX_RANGE)),
            margin: vector(&b.dist_from_boundary),
            travel_ticks: ticks(b.max_travel_time),
            wait: (least, ticks(b.max_wait_time).max(least)),
            ratio: f64::from(b.timer_ratio).max(1.0),
            near: f64::from(b.min_dist_from_target),
            perimeter: f64::from(b.min_perimeter),
            next: (b.next_xz.clamp(0, MAX_RANGE), b.next_y.clamp(0, MAX_HEIGHT)),
        }
    })?;
    insert(builder, |b: body::BehaviorInspectBookshelf| {
        let shelf = block_entry(BOOKSHELF)?;
        Ok::<_, UnknownBlock>(InspectBookshelfGoal {
            base: base(b.priority, b.speed_multiplier),
            controls: controls(&b.control_flags, WALK | GoalControls::LOOK),
            search: SpotSearch::new(b.search_range, b.search_height, b.search_count),
            radius: f64::from(b.goal_radius),
            shelves: (shelf.min_state_id, shelf.max_state_id),
        })
    })?;
    insert_infallible(builder, |b: body::BehaviorMoveIndoors| MoveIndoorsGoal {
        base: base(b.priority, b.speed_multiplier),
        controls: controls(&b.control_flags, WALK),
        timeout_ticks: ticks(b.timeout_cooldown),
    })?;
    insert_infallible(builder, |b: body::BehaviorMoveOutdoors| MoveOutdoorsGoal {
        base: base(b.priority, b.speed_multiplier),
        controls: controls(&b.control_flags, WALK),
        search: SpotSearch::new(b.search_range, b.search_height, b.search_count),
        radius: f64::from(b.goal_radius),
        timeout_ticks: ticks(b.timeout_cooldown),
    })?;
    insert(builder, |b: body::BehaviorPlay| {
        Ok::<_, HostileError>(PlayGoal {
            base: base(b.priority, b.speed_multiplier),
            controls: controls(&b.control_flags, WALK),
            chance: b.chance_to_start,
            follow: f64::from(b.follow_distance),
            area: vector(&b.friend_search_area),
            friends: entries(&b.friend_types)?,
            ticks: ticks(b.max_play_duration_seconds),
            run: (
                b.random_pos_search_range.clamp(1, MAX_RANGE),
                b.random_pos_search_height.clamp(0, MAX_HEIGHT),
            ),
        })
    })?;
    insert_infallible(builder, |b: body::BehaviorStrollTowardsVillage| {
        StrollTowardsVillageGoal {
            base: base(b.priority, b.speed_multiplier),
            controls: controls(&b.control_flags, WALK),
            cooldown_ticks: ticks(b.cooldown_time),
            radius: f64::from(b.goal_radius),
            range: f64::from(b.search_range.max(0)),
            chance: b.start_chance,
        }
    })?;
    insert_infallible(builder, |b: body::BehaviorMoveThroughVillage| {
        MoveThroughVillageGoal {
            base: base(b.priority, b.speed_multiplier),
            controls: controls(&b.control_flags, WALK),
            only_at_night: b.only_at_night,
        }
    })?;
    insert(builder, |b: body::PreferredPath| PreferredPath::new(&b))
}
