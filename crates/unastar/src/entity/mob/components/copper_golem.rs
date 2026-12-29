//! The copper golem's goals: `minecraft:behavior.transport_items` (run by
//! `mob::ai::transport`) and `minecraft:behavior.take_flower` with its other
//! half, the iron golem's `minecraft:behavior.offer_flower` (`mob::ai::flower`).

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body::{
    self, BehaviorTransportItemsPlaceStrategy as PlaceStrategy,
    BehaviorTransportItemsSearchStrategy as SearchStrategy, EventTrigger,
};
use unastar_rules::filter::Filter;

use super::carry::{CarryBlocks, CarryError, blocks};
use super::common::{FilterError, SelfEvent, SelfEventError, filter, insert, self_event};
use super::hostile::controls;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// The farthest a definition may have a mob look for chests, along the ground
/// and up and down: a bound on the chunks one search reads.
const MOST_SEARCH: f32 = 64.0;

/// Why one of these components cannot be compiled.
#[derive(Debug, Error)]
pub enum CopperGolemError {
    #[error(transparent)]
    Blocks(#[from] CarryError),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error("transport_items allowed_items and disallowed_items are not implemented")]
    ItemLists,
}

impl ComponentError for CopperGolemError {}

/// `minecraft:behavior.transport_items`: carry items from one kind of
/// container to another.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct TransportItemsGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Where it takes items from, with an empty hand, and where it puts them.
    pub sources: CarryBlocks,
    pub destinations: CarryBlocks,
    /// The most items it takes at once.
    pub most: u8,
    /// It takes the nearest container, not any.
    pub nearest: bool,
    /// How far it looks along the ground, half the authored distance, and up
    /// and down, the whole of it: with 32 and 8 a copper golem of BDS 1.26.71
    /// goes to a chest 16 blocks off and 8 up, not to one at 18 or 10
    /// (`testdata/bds-1.26.71-golems.json`).
    pub reach: (f64, f64),
    /// After so many containers in vain it rests, and forgets them.
    pub most_visited: usize,
    /// Ticks before its first search, and its rest.
    pub initial_cooldown: u64,
    pub idle_cooldown: u64,
    /// Ticks it looks into a container.
    pub visit: u64,
    pub place: PlaceStrategy,
    /// It does not wait for others to leave a container.
    pub shares: bool,
}

/// `minecraft:behavior.take_flower`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct TakeFlowerGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub filter: Option<Filter>,
    /// Ticks it lets the flower be offered first, at least and at most.
    pub wait: (u64, u64),
    /// It takes the flower this close.
    pub touch: f64,
    /// Half the box it looks in.
    pub search: DVec3,
    pub speed: f32,
    pub on_take: Option<SelfEvent>,
}

/// `minecraft:behavior.offer_flower`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct OfferFlowerGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub filter: Option<Filter>,
    /// The chance a tick.
    pub chance: f32,
    pub ticks: u64,
    pub search: DVec3,
}

fn ticks(seconds: f32) -> u64 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as u64
}

fn half_box(area: &body::Vec3) -> DVec3 {
    let area = match area {
        body::Vec3::Array([x, y, z]) => DVec3::new(f64::from(*x), f64::from(*y), f64::from(*z)),
        body::Vec3::Vec3Object(v) => DVec3::new(f64::from(v.x), f64::from(v.y), f64::from(v.z)),
    };
    area.clamp(DVec3::ZERO, DVec3::splat(f64::from(MOST_SEARCH)))
}

/// Register the goals' kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile_transport)?;
    insert(builder, |b: body::BehaviorTakeFlower| {
        let event = &b.on_take_flower;
        Ok::<_, CopperGolemError>(TakeFlowerGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            filter: b.filters.as_ref().map(filter).transpose()?,
            wait: (ticks(b.min_wait_time), ticks(b.max_wait_time)),
            touch: f64::from(b.min_distance_to_target),
            search: half_box(&b.search_area),
            speed: b.speed_multiplier,
            on_take: (!event.event.is_empty())
                .then(|| self_event(&EventTrigger::Trigger(event.clone())))
                .transpose()?,
        })
    })?;
    insert(builder, |b: body::BehaviorOfferFlower| {
        Ok::<_, CopperGolemError>(OfferFlowerGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            filter: b.filters.as_ref().map(filter).transpose()?,
            chance: b.chance_to_start,
            ticks: ticks(b.max_offer_flower_duration),
            search: half_box(&b.search_area),
        })
    })
}

fn compile_transport(
    b: body::BehaviorTransportItems,
) -> Result<TransportItemsGoal, CopperGolemError> {
    const GOAL: &str = "behavior.transport_items";
    if !b.allowed_items.is_empty() || !b.disallowed_items.is_empty() {
        return Err(CopperGolemError::ItemLists);
    }
    let (across, up) = match b.search_distance {
        body::Vec2::Array([x, y]) => (x, y),
        body::Vec2::Vec2Object(v) => (v.x, v.y),
    };
    let reach = |blocks: f32| f64::from(blocks.clamp(0.0, MOST_SEARCH));
    let seconds = |seconds: u32| u64::from(seconds) * TICKS_PER_SECOND as u64;
    Ok(TransportItemsGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        sources: blocks(GOAL, &b.source_container_types)?,
        destinations: blocks(GOAL, &b.destination_container_types)?,
        most: u8::try_from(b.max_stack_size).unwrap_or(u8::MAX),
        nearest: b.search_strategy == SearchStrategy::Nearest,
        reach: (reach(across) / 2.0, reach(up)),
        most_visited: b.max_visited_containers as usize,
        initial_cooldown: seconds(b.initial_cooldown),
        idle_cooldown: seconds(b.idle_cooldown),
        visit: ticks(b.interaction_time).max(1),
        place: b.place_strategy,
        shares: b.allow_simultaneous_interaction,
    })
}
