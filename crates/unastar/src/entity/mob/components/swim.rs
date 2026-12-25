//! The swimming mobs' components (the fish and the tadpole):
//! `minecraft:movement.sway` (the swim control, run by `mob::ai::swim`),
//! the goals that move it (`minecraft:behavior.random_swim`,
//! `minecraft:behavior.swim_wander`, `minecraft:behavior.swim_idle`),
//! `minecraft:flocking` (`mob::ai::swim_flock`) and the squids'
//! `minecraft:behavior.squid_*` goals (`mob::ai::swim_squid`).

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body;

use super::common::insert_infallible;
use super::hostile::controls;
use super::movement::BasicMovementConfig;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::{SWAY_LIFT_FREQUENCY, SWAY_LIFT_SHARE, TICKS_PER_SECOND};

/// Whole ticks in `seconds` (fractions dropped).
fn ticks(seconds: f32) -> u32 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as u32
}

/// `minecraft:movement.sway`: the mob moves with the swim control. Applying
/// it also sets the control's turn limit ([`BasicMovementConfig`]).
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct SwimMovement {
    pub max_turn: f32,
    /// How strongly and how fast it sways aside; every mob but the guardians
    /// authors a strength of 0.
    pub sway_amplitude: f64,
    pub sway_frequency: f64,
}

impl SwimMovement {
    /// The speed the sway adds aside and upward at the tick `phase` of its
    /// swing. Provisional: Java Edition's guardian, whose two constants the
    /// defaults of the component are.
    pub fn sway(&self, phase: u64) -> (f64, f64) {
        let swing = phase as f64 * self.sway_frequency;
        let lift = (swing * SWAY_LIFT_FREQUENCY).sin() * SWAY_LIFT_SHARE;
        (
            swing.sin() * self.sway_amplitude,
            lift * self.sway_amplitude,
        )
    }
}

/// `minecraft:behavior.random_swim`: swim to a random water block.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct RandomSwimGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// 1-in-`interval` chance per tick to start; 0 starts every tick.
    pub interval: i32,
    pub xz_dist: i32,
    pub y_dist: i32,
    pub speed_multiplier: f32,
    /// The target must have water above it.
    pub avoid_surface: bool,
}

/// `minecraft:behavior.swim_wander`: swim straight on, turning away from
/// what is `look_ahead` blocks in front.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct SwimWanderGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Chance per tick to start (the authored `interval`).
    pub chance: f32,
    pub look_ahead: f64,
    pub speed_multiplier: f32,
    pub wander_ticks: u32,
}

/// `minecraft:behavior.swim_idle`: stay in place in water.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct SwimIdleGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Chance per tick to start.
    pub success_rate: f32,
    pub idle_ticks: u32,
}

/// `minecraft:flocking`: how a swimmer keeps to its school. `in_water` is not
/// used: only the swim control flocks, so the dolphin, which authors `false`,
/// flocks in water like the fish.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct FlockingConfig {
    pub influence_radius: f64,
    /// Neighbours looked at, at most.
    pub neighbours: usize,
    /// The fewest neighbours that make a school.
    pub fewest: usize,
    /// How high over the ground under it a school swims, at least and at most.
    pub heights: (f64, f64),
    pub loner_chance: f32,
    /// Only the same variant, mark variant and colours flock together.
    pub match_variants: bool,
    /// Head for the middle of the school, else for its nearest member.
    pub use_center_of_mass: bool,
    pub goal_weight: f64,
    pub cohesion_weight: f64,
    /// Cohesion starts past this distance...
    pub cohesion_threshold: f64,
    /// ... and stops within this one.
    pub inner_cohesion_threshold: f64,
    pub separation_weight: f64,
    pub separation_threshold: f64,
    pub block_distance: f64,
    pub block_weight: f64,
    pub breach_influence: f64,
}

/// The largest school a swimmer looks at, whatever a pack authors.
const MAX_FLOCK_NEIGHBOURS: usize = 16;

/// One of the squids' goals; each is present or not and has only a priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SquidGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
}

macro_rules! squid_goals {
    ($($(#[$doc:meta])* $name:ident = $body:ident;)*) => {
        $(
            $(#[$doc])*
            #[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
            pub struct $name(pub SquidGoal);
        )*

        fn register_squid_goals(
            builder: &mut ComponentKindsBuilder,
        ) -> Result<(), DefinitionError> {
            // They hold no control: a squid drifts on whichever goal set its
            // course last, and fleeing overrides the rest.
            $(insert_infallible(builder, |b: body::$body| $name(SquidGoal {
                priority: b.priority,
                controls: controls(&b.control_flags, GoalControls::NONE),
            }))?;)*
            Ok(())
        }
    };
}

squid_goals! {
    /// `minecraft:behavior.squid_idle`.
    SquidIdleGoal = BehaviorSquidIdle;
    /// `minecraft:behavior.squid_dive`.
    SquidDiveGoal = BehaviorSquidDive;
    /// `minecraft:behavior.squid_flee`.
    SquidFleeGoal = BehaviorSquidFlee;
    /// `minecraft:behavior.squid_move_away_from_ground`.
    SquidLeaveGroundGoal = BehaviorSquidMoveAwayFromGround;
    /// `minecraft:behavior.squid_out_of_water`.
    SquidStrandedGoal = BehaviorSquidOutOfWater;
}

fn compile_flocking(b: body::Flocking) -> FlockingConfig {
    FlockingConfig {
        influence_radius: f64::from(b.influence_radius.max(0.0)),
        neighbours: usize::try_from(b.high_flock_limit.saturating_sub(1))
            .unwrap_or(0)
            .min(MAX_FLOCK_NEIGHBOURS),
        fewest: usize::try_from(b.low_flock_limit.saturating_sub(1))
            .unwrap_or(0)
            .min(MAX_FLOCK_NEIGHBOURS),
        heights: (f64::from(b.min_height), f64::from(b.max_height)),
        loner_chance: b.loner_chance.clamp(0.0, 1.0),
        match_variants: b.match_variants,
        use_center_of_mass: b.use_center_of_mass,
        goal_weight: f64::from(b.goal_weight),
        cohesion_weight: f64::from(b.cohesion_weight),
        cohesion_threshold: f64::from(b.cohesion_threshold),
        inner_cohesion_threshold: f64::from(b.innner_cohesion_threshold),
        separation_weight: f64::from(b.separation_weight),
        separation_threshold: f64::from(b.separation_threshold),
        block_distance: f64::from(b.block_distance.max(0.0)),
        block_weight: f64::from(b.block_weight),
        breach_influence: f64::from(b.breach_influence),
    }
}

/// Register the swimming component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::MovementSway| {
            Ok(SwimMovement {
                max_turn: b.max_turn,
                sway_amplitude: f64::from(b.sway_amplitude),
                sway_frequency: f64::from(b.sway_frequency),
            })
        },
        |movement: &SwimMovement, entity| {
            entity.insert((
                *movement,
                BasicMovementConfig {
                    max_turn: movement.max_turn,
                },
            ));
        },
        |entity| {
            entity.remove::<(SwimMovement, BasicMovementConfig)>();
        },
    )?;
    insert_infallible(builder, |b: body::BehaviorRandomSwim| RandomSwimGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE),
        interval: b.interval,
        // Published: at least 1.
        xz_dist: b.xz_dist.max(1),
        y_dist: b.y_dist.max(1),
        speed_multiplier: b.speed_multiplier,
        avoid_surface: b.avoid_surface,
    })?;
    insert_infallible(builder, |b: body::BehaviorSwimWander| SwimWanderGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE),
        chance: b.interval,
        look_ahead: f64::from(b.look_ahead.max(1.0)),
        speed_multiplier: b.speed_multiplier,
        wander_ticks: ticks(b.wander_time),
    })?;
    insert_infallible(builder, |b: body::BehaviorSwimIdle| SwimIdleGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE),
        success_rate: b.success_rate,
        idle_ticks: ticks(b.idle_time),
    })?;
    insert_infallible(builder, compile_flocking)?;
    register_squid_goals(builder)
}
