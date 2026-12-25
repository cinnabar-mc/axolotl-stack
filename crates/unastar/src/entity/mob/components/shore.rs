//! The components of mobs that live on the shore (the turtle, the frog, the
//! axolotl, the dolphin on land): `minecraft:movement.amphibious`, the goals
//! that look for a block to go to (`minecraft:behavior.move_to_water`,
//! `move_to_land`, `lay_egg` and `stomp_turtle_egg`, run by
//! `mob::ai::shore`), `minecraft:home` with `minecraft:behavior.go_home`
//! (`mob::ai::go_home`) and `minecraft:drying_out_timer`
//! (`mob::life::drying`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body::{self, ActorDefinitionTrigger, EventTrigger};

use super::common::{
    SelfEvent, SelfEventError, UnknownBlock, block_entry, insert, insert_infallible, self_event,
};
use super::hostile::controls;
use super::movement::BasicMovementConfig;
use crate::entity::components::Position;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::{SEEK_MAX_BLOCKS_A_TICK, TICKS_PER_SECOND};
use crate::entity::mob::life::drying::Drying;

/// Why a shore component cannot be compiled.
#[derive(Debug, Error)]
pub enum ShoreError {
    #[error("home restrictions (a radius, a type or a block list) are not implemented")]
    RestrictedHome,
    #[error("lay_egg target material {0:?} is not air, water or lava")]
    Material(String),
    #[error("lay_egg allows {0} blocks above its target; at most 4 are looked at")]
    TooManyMaterials(usize),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error(transparent)]
    Block(#[from] UnknownBlock),
}

impl ComponentError for ShoreError {}

/// Whole ticks in `seconds` (fractions dropped).
pub(super) fn ticks(seconds: f32) -> u32 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as u32
}

/// The event of `trigger`; the published default, an empty name, is none.
pub(super) fn trigger_event(
    trigger: ActorDefinitionTrigger,
) -> Result<Option<SelfEvent>, SelfEventError> {
    if trigger.event.is_empty() {
        return Ok(None);
    }
    self_event(&EventTrigger::Trigger(trigger)).map(Some)
}

fn trigger_events(triggers: Vec<ActorDefinitionTrigger>) -> Result<Arc<[SelfEvent]>, ShoreError> {
    let events: Vec<Option<SelfEvent>> = triggers
        .into_iter()
        .map(trigger_event)
        .collect::<Result<_, _>>()?;
    Ok(events.into_iter().flatten().collect())
}

/// How a goal looks for the block it goes to: `per_tick` random blocks of the
/// box around the mob each tick, as the published `search_count` says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockSeek {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// Half extents of the box searched, in blocks.
    pub range: i32,
    pub height: i32,
    /// At most [`SEEK_MAX_BLOCKS_A_TICK`]; the published 0 ("every block in
    /// one tick") means that many.
    pub per_tick: u32,
    /// The goal is reached this close to its block.
    pub radius: f64,
}

/// The largest search box, whatever a pack authors.
const MAX_SEARCH: i32 = 64;

impl BlockSeek {
    fn new(priority: i32, flags: &[body::GoalsControlFlags], speed_multiplier: f32) -> Self {
        Self {
            priority,
            controls: controls(flags, GoalControls::MOVE),
            speed_multiplier,
            range: 1,
            height: 1,
            per_tick: SEEK_MAX_BLOCKS_A_TICK,
            radius: 0.0,
        }
    }

    fn within(self, range: i32, height: i32, radius: f32) -> Self {
        Self {
            range: range.clamp(1, MAX_SEARCH),
            height: height.clamp(1, MAX_SEARCH),
            radius: f64::from(radius.max(0.0)),
            ..self
        }
    }

    fn looking_at(self, search_count: i32) -> Self {
        let per_tick = match u32::try_from(search_count) {
            Ok(0) | Err(_) => SEEK_MAX_BLOCKS_A_TICK,
            Ok(count) => count.min(SEEK_MAX_BLOCKS_A_TICK),
        };
        Self { per_tick, ..self }
    }

    /// Blocks in the box searched.
    pub fn volume(&self) -> u32 {
        let across = |half: i32| 2 * half.unsigned_abs() + 1;
        across(self.range) * across(self.range) * across(self.height)
    }
}

/// `minecraft:behavior.move_to_water`: a mob out of water goes to some.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct MoveToWaterGoal(pub BlockSeek);

/// `minecraft:behavior.move_to_land`: a mob in water goes ashore.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct MoveToLandGoal(pub BlockSeek);

/// `minecraft:behavior.stomp_turtle_egg`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct StompTurtleEggGoal {
    pub seek: BlockSeek,
    /// 1-in-`interval` chance per tick to start looking.
    pub interval: i32,
}

/// What a block above the one an egg is laid on may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EggRoom {
    Air,
    Water,
    Lava,
}

/// `minecraft:behavior.lay_egg`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct LayEggGoal {
    pub seek: BlockSeek,
    /// Registry ids of the blocks an egg is laid on.
    pub on: Arc<[u32]>,
    /// What the blocks above them must be, bottom up.
    pub room: Arc<[EggRoom]>,
    /// The mob may lay from inside the block it lays on (a frog in water).
    pub from_below: bool,
    pub lay_ticks: u32,
    /// The default state of the egg block.
    pub egg: u32,
    pub sound: Option<Arc<str>>,
    /// The mob shows `LAYING_EGG` while it lays.
    pub animate: bool,
    pub on_lay: Option<SelfEvent>,
}

/// `minecraft:home`: the mob keeps the place it first stood at
/// ([`HomePosition`]).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct HomeConfig;

/// Where the mob is at home (its feet when it spawned).
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct HomePosition(pub DVec3);

/// `minecraft:behavior.go_home`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct GoHomeGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// 1-in-`interval` chance per tick to start; 0 starts every tick.
    pub interval: i32,
    /// Home is reached this close to it.
    pub radius: f64,
    /// The next stretch of the way is looked for this close to the end of
    /// the last.
    pub next_leg_radius: f64,
    pub on_home: Arc<[SelfEvent]>,
    pub on_failed: Arc<[SelfEvent]>,
}

/// `minecraft:drying_out_timer`.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct DryingOutConfig {
    pub total_ticks: u32,
    /// Ticks a splash water bottle adds.
    pub refill_ticks: u32,
    pub dried_out: Option<SelfEvent>,
    pub stopped: Option<SelfEvent>,
    pub recovered: Option<SelfEvent>,
}

/// Register the shore component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    // Swimming or walking follows from the path (`mob::ai`); the component
    // itself only limits the turn.
    insert_infallible(builder, |b: body::MovementAmphibious| BasicMovementConfig {
        max_turn: b.max_turn,
    })?;
    insert_infallible(builder, |b: body::BehaviorMoveToWater| {
        MoveToWaterGoal(
            BlockSeek::new(b.priority, &b.control_flags, b.speed_multiplier)
                .within(b.search_range, b.search_height, b.goal_radius)
                .looking_at(b.search_count),
        )
    })?;
    insert_infallible(builder, |b: body::BehaviorMoveToLand| {
        MoveToLandGoal(
            BlockSeek::new(b.priority, &b.control_flags, b.speed_multiplier)
                .within(b.search_range, b.search_height, b.goal_radius)
                .looking_at(b.search_count),
        )
    })?;
    insert_infallible(builder, |b: body::BehaviorStompTurtleEgg| {
        StompTurtleEggGoal {
            seek: BlockSeek::new(b.priority, &b.control_flags, b.speed_multiplier)
                .within(b.search_range, b.search_height, b.goal_radius)
                .looking_at(b.search_count),
            interval: b.interval,
        }
    })?;
    insert(builder, compile_lay_egg)?;
    builder.register(
        |b: body::Home| {
            let restricted = b.restriction_radius != 0
                || b.restriction_type != body::RestrictionType::None
                || !b.home_block_list.is_empty();
            if restricted {
                return Err(ShoreError::RestrictedHome.into());
            }
            Ok(HomeConfig)
        },
        // Home is where the component arrived; a re-applied composition (or
        // a restored save, `mob::life::shore_records`) keeps it.
        |home: &HomeConfig, entity| {
            entity.insert(*home);
            if !entity.contains::<HomePosition>()
                && let Some(feet) = entity.get::<Position>().map(|position| position.0)
            {
                entity.insert(HomePosition(feet));
            }
        },
        |entity| {
            entity.remove::<(HomeConfig, HomePosition)>();
        },
    )?;
    insert(builder, |b: body::BehaviorGoHome| {
        Ok::<_, ShoreError>(GoHomeGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            speed_multiplier: b.speed_multiplier,
            interval: b.interval,
            radius: f64::from(b.goal_radius.max(0.0)),
            next_leg_radius: f64::from(b.calculate_new_path_radius.max(0.0)),
            on_home: trigger_events(b.on_home)?,
            on_failed: trigger_events(b.on_failed)?,
        })
    })?;
    builder.register(
        |b: body::DryingOutTimer| {
            let event = |trigger: Option<EventTrigger>| {
                trigger.as_ref().map(self_event).transpose()
            };
            Ok(DryingOutConfig {
                total_ticks: ticks(b.total_time),
                refill_ticks: ticks(b.water_bottle_refill_time),
                dried_out: event(b.dried_out_event).map_err(ShoreError::from)?,
                stopped: event(b.stopped_drying_out_event).map_err(ShoreError::from)?,
                recovered: event(b.recover_after_dried_out_event).map_err(ShoreError::from)?,
            })
        },
        |config: &DryingOutConfig, entity| {
            entity.insert(config.clone());
        },
        // The next timer starts anew.
        |entity| {
            entity.remove::<(DryingOutConfig, Drying)>();
        },
    )
}

/// The most blocks above a target that are looked at.
const MAX_EGG_ROOM: usize = 4;

fn compile_lay_egg(b: body::BehaviorLayEgg) -> Result<LayEggGoal, ShoreError> {
    if b.target_materials_above_block.len() > MAX_EGG_ROOM {
        return Err(ShoreError::TooManyMaterials(
            b.target_materials_above_block.len(),
        ));
    }
    let room = b
        .target_materials_above_block
        .iter()
        .map(|material| match material.to_ascii_lowercase().as_str() {
            "air" => Ok(EggRoom::Air),
            "water" => Ok(EggRoom::Water),
            "lava" => Ok(EggRoom::Lava),
            _ => Err(ShoreError::Material(material.clone())),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let on = b
        .target_blocks
        .iter()
        .map(|name| Ok(block_entry(name)?.id))
        .collect::<Result<Vec<_>, ShoreError>>()?;
    let mut seek = BlockSeek::new(b.priority, &b.control_flags, b.speed_multiplier).within(
        b.search_range,
        b.search_height,
        b.goal_radius,
    );
    seek.controls = controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK);
    Ok(LayEggGoal {
        seek,
        on: on.into(),
        room: room.into(),
        from_below: b.allow_laying_from_below,
        lay_ticks: ticks(b.lay_seconds),
        egg: block_entry(&b.egg_type)?.default_state_id,
        sound: b.lay_egg_sound.sound_name().map(Arc::from),
        animate: b.use_default_animation,
        on_lay: trigger_event(b.on_lay)?,
    })
}
