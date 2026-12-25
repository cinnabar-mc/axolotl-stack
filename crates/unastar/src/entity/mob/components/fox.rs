//! The fox's components: `minecraft:trust` and the goals that make a fox
//! sleep, hide, pounce, eat what it carries, sit and defend the players it
//! trusts (run by `mob::ai::{fox, pounce}` and `mob::life::trust`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body::{self, EventTrigger, FloatRange};
use unastar_rules::filter::Filter;

use super::block_filter::block_filter;
use super::common::{
    FilterError, SelfEvent, SelfEventError, filter, insert, insert_infallible, self_event,
};
use super::goals::GoalBase;
use super::hostile::{HostileError, TargetGoalBase, controls, owner_target_base, seconds_to_ticks};
use super::ram::TickRange;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Why one of the fox's bodies cannot be compiled.
#[derive(Debug, Error)]
pub enum FoxError {
    #[error("random_look_around_and_sit {0} is not implemented")]
    Sit(&'static str),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error(transparent)]
    Target(#[from] HostileError),
}

impl ComponentError for FoxError {}

/// `minecraft:trust`: the mob can trust players (`mob::life::trust`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrustsPlayers;

/// `minecraft:behavior.nap`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct NapGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub cooldown: TickRange,
    /// Actors this far from the mob's box keep it awake.
    pub detect: DVec3,
    pub can_nap: Filter,
    /// Actors that do not wake it, as `other`.
    pub ignores: Option<Filter>,
}

/// `minecraft:behavior.find_cover`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct FindCoverGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    pub cooldown_ticks: u64,
}

/// `minecraft:behavior.stalk_and_pounce_on_target`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct PounceGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub stalk_speed: f32,
    pub max_stalk_dist: f64,
    pub pounce_max_dist: f64,
    pub interest_ticks: u64,
    /// The leap's speed up, and the most it has forward.
    pub leap_height: f64,
    pub leap_dist: f64,
    pub strike_dist: f64,
    pub stuck_ticks: u64,
    /// The mob gets stuck in blocks that pass.
    pub stuck_blocks: Option<Filter>,
    pub set_persistent: bool,
}

/// `minecraft:behavior.eat_carried_item`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct EatCarriedGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub delay_ticks: u64,
}

/// `minecraft:behavior.random_look_around_and_sit`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct LookAndSitGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub probability: f32,
    pub looks: (i32, i32),
    /// Ticks of one look.
    pub look_ticks: (i32, i32),
    /// Degrees from the body's direction.
    pub angles: (f32, f32),
    pub cooldown_ticks: u64,
}

/// `minecraft:behavior.defend_trusted_target`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct DefendTrustedGoal {
    pub base: TargetGoalBase,
    pub within_radius: f64,
    pub sound: Option<Arc<str>>,
    pub on_start: Option<SelfEvent>,
}

/// Register the fox's kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |_: body::Trust| TrustsPlayers)?;
    insert(builder, compile_nap)?;
    insert_infallible(builder, |b: body::BehaviorFindCover| FindCoverGoal {
        base: GoalBase {
            priority: b.priority,
            speed_multiplier: b.speed_multiplier,
        },
        controls: controls(&b.control_flags, GoalControls::MOVE),
        cooldown_ticks: ticks(b.cooldown_time),
    })?;
    insert(builder, compile_pounce)?;
    insert_infallible(builder, |b: body::BehaviorEatCarriedItem| EatCarriedGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::NONE),
        delay_ticks: ticks(b.delay_before_eating),
    })?;
    insert(builder, compile_look_and_sit)?;
    insert(builder, compile_defend)
}

fn ticks(seconds: f32) -> u64 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as u64
}

fn compile_nap(b: body::BehaviorNap) -> Result<NapGoal, FoxError> {
    let reach = f64::from(b.mob_detect_dist.max(0.0));
    Ok(NapGoal {
        priority: b.priority,
        controls: controls(
            &b.control_flags,
            GoalControls::MOVE | GoalControls::LOOK | GoalControls::JUMP,
        ),
        cooldown: TickRange::seconds(FloatRange {
            min: b.cooldown_min,
            max: b.cooldown_max,
        }),
        detect: DVec3::new(reach, f64::from(b.mob_detect_height.max(0.0)), reach),
        can_nap: match &b.can_nap_filters {
            Some(json) => filter(json)?,
            None => Filter::always(),
        },
        ignores: b.wake_mob_exceptions.as_ref().map(filter).transpose()?,
    })
}

fn compile_pounce(b: body::BehaviorStalkAndPounceOnTarget) -> Result<PounceGoal, FoxError> {
    Ok(PounceGoal {
        priority: b.priority,
        controls: controls(
            &b.control_flags,
            GoalControls::MOVE | GoalControls::LOOK | GoalControls::JUMP,
        ),
        stalk_speed: b.stalk_speed,
        max_stalk_dist: f64::from(b.max_stalk_dist),
        pounce_max_dist: f64::from(b.pounce_max_dist),
        interest_ticks: ticks(b.interest_time),
        leap_height: f64::from(b.leap_height),
        leap_dist: f64::from(b.leap_dist),
        strike_dist: f64::from(b.strike_dist),
        stuck_ticks: ticks(b.stuck_time),
        stuck_blocks: b.stuck_blocks.as_ref().map(block_filter).transpose()?,
        set_persistent: b.set_persistent,
    })
}

fn compile_look_and_sit(
    b: body::BehaviorRandomLookAroundAndSit,
) -> Result<LookAndSitGoal, FoxError> {
    // No vanilla mob authors these.
    for (set, field) in [
        (b.continue_if_leashed, "continue_if_leashed"),
        (b.continue_sitting_on_reload, "continue_sitting_on_reload"),
    ] {
        if set {
            return Err(FoxError::Sit(field));
        }
    }
    Ok(LookAndSitGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        probability: b.probability,
        looks: (b.min_look_count, b.max_look_count),
        look_ticks: (b.min_look_time, b.max_look_time),
        angles: (
            b.min_angle_of_view_horizontal,
            b.max_angle_of_view_horizontal,
        ),
        cooldown_ticks: ticks(b.random_look_around_cooldown as f32),
    })
}

fn compile_defend(b: body::BehaviorDefendTrustedTarget) -> Result<DefendTrustedGoal, FoxError> {
    let mut base = owner_target_base(b.priority, &b.entity_types)?;
    base.must_see = b.must_see;
    base.must_see_forget_ticks = seconds_to_ticks(b.must_see_forget_duration);
    let on_start = (!b.on_defend_start.event.is_empty())
        .then(|| self_event(&EventTrigger::Trigger(b.on_defend_start)))
        .transpose()?;
    Ok(DefendTrustedGoal {
        base,
        within_radius: f64::from(b.within_radius),
        sound: b.aggro_sound.sound_name().map(Arc::from),
        on_start,
    })
}
