//! What the warden is made of: `minecraft:anger_level` (kept by
//! `mob::life::suspicion`), the goals it feeds (`mob::ai::warden`:
//! `behavior.dig`, `behavior.emerge`, `behavior.roar`, `behavior.sniff`,
//! `behavior.sonic_boom` and `behavior.investigate_suspicious_location`),
//! `minecraft:suspect_tracking`, `minecraft:heartbeat` and
//! `minecraft:movement_sound_distance_offset`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_data_i_ds as ids;
use thiserror::Error;
use unastar_data::actor_components::body::{self, ActorDefinitionTrigger, EventTrigger};
use unastar_rules::filter::Filter;
use unastar_rules::molang::Expr;

use super::common::{
    FilterError, MolangError, SelfEvent, SelfEventError, filter, insert, insert_infallible, molang,
    self_event,
};
use super::hostile::controls;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;
use crate::entity::mob::life::suspicion::Suspicion;

/// The number of the `heartbeat` level sound in `HEARTBEAT_SOUND_EVENT`, and
/// what a mob without a heart carries there (BDS 1.26.51: the warden's and
/// every other mob's summon).
const HEARTBEAT_SOUND: i32 = 376;
const NO_HEARTBEAT_SOUND: i32 = 620;
/// Ticks between two beats until the interval is worked out: a second (the
/// same summon, whose definition says 2 seconds for a calm warden).
const FIRST_HEARTBEAT: i32 = 20;

/// Why a component of this file cannot be compiled.
#[derive(Debug, Error)]
pub enum WardenError {
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Molang(#[from] MolangError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error("heartbeat sound {0:?} is not implemented")]
    Heartbeat(String),
}

impl ComponentError for WardenError {}

/// A sound that plays as anger rises, and the condition it needs.
pub type AngerSound = (Option<Arc<Expr>>, Arc<str>);

/// `minecraft:anger_level`: how much a nuisance angers the mob, and when that
/// is enough.
#[derive(Component, Debug, Clone)]
#[require(Suspicion)]
pub struct AngerConfig {
    /// Ticks between two points of anger it forgets.
    pub decrement_ticks: u64,
    /// Added when a roar turns it on somebody.
    pub angry_boost: i32,
    pub angry_threshold: i32,
    /// What one disturbance adds, and one by a projectile.
    pub annoyingness: i32,
    pub projectile_annoyingness: i32,
    pub max_anger: i32,
    /// Who can be a nuisance, as `other`.
    pub nuisance: Filter,
    /// The first sound whose condition holds plays as its anger rises.
    pub sounds: Arc<[AngerSound]>,
    /// It lets go of a target it is no longer angry at.
    pub drops_calm_targets: bool,
}

/// `minecraft:suspect_tracking`: it remembers where it was disturbed.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuspectTracking;

/// `minecraft:heartbeat`: seconds between two beats; `None` is a second.
#[derive(Component, Debug, Clone)]
pub struct HeartbeatConfig(pub Option<Arc<Expr>>);

/// `minecraft:behavior.dig`: into the ground and gone.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct DigGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub when_named: bool,
    pub digs_in_daylight: bool,
    pub ticks: u64,
    /// Undisturbed for this long, it digs.
    pub idle_ticks: u64,
    pub vibrations_disturb: bool,
    pub suspicions_disturb: bool,
    pub on_start: Option<SelfEvent>,
}

impl TryFrom<body::BehaviorDig> for DigGoal {
    type Error = WardenError;

    fn try_from(b: body::BehaviorDig) -> Result<Self, Self::Error> {
        let stands = GoalControls::MOVE | GoalControls::LOOK;
        Ok(Self {
            priority: b.priority,
            controls: controls(&b.control_flags, stands),
            when_named: b.allow_dig_when_named,
            digs_in_daylight: b.digs_in_daylight,
            ticks: ticks(b.duration),
            idle_ticks: ticks(b.idle_time),
            vibrations_disturb: b.vibration_is_disturbance,
            suspicions_disturb: b.suspicion_is_disturbance,
            on_start: event(b.on_start)?,
        })
    }
}

/// `minecraft:behavior.emerge`: out of the ground.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct EmergeGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub ticks: u64,
    pub on_done: Option<SelfEvent>,
}

/// `minecraft:behavior.roar`: at whom it is angriest at, before it hunts.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct RoarGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub ticks: u64,
}

/// `minecraft:behavior.sniff`: for players near it.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct SniffGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub ticks: u64,
    /// Ticks from one sniff to the next.
    pub cooldown: (u64, u64),
    pub radius: f64,
    /// A player this near, across and up or down, angers it.
    pub suspicion: (f64, f64),
}

impl SniffGoal {
    /// Whether somebody at `other` is near enough to `own` to anger it.
    pub fn is_near(&self, own: DVec3, other: DVec3) -> bool {
        let (across, up) = self.suspicion;
        let apart = other - own;
        apart.with_y(0.0).length_squared() < across * across && apart.y.abs() <= up
    }
}

/// `minecraft:behavior.sonic_boom`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SonicBoomGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub ticks: u64,
    /// Ticks until it strikes.
    pub strike_after: u64,
    pub cooldown: u64,
    pub damage: f32,
    /// How far it strikes, across and up or down.
    pub range: (f64, f64),
    pub knockback_across: f64,
    pub knockback_up: f64,
    pub knockback_cap: f64,
    pub charge_sound: Arc<str>,
    pub attack_sound: Arc<str>,
}

/// `minecraft:behavior.investigate_suspicious_location`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct InvestigateGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub radius: f64,
    pub speed_multiplier: f32,
}

/// Seconds a pack authors, as whole ticks.
fn ticks(seconds: f32) -> u64 {
    (seconds.max(0.0) * TICKS_PER_SECOND).round() as u64
}

fn event(trigger: ActorDefinitionTrigger) -> Result<Option<SelfEvent>, SelfEventError> {
    if trigger.event.is_empty() {
        return Ok(None);
    }
    self_event(&EventTrigger::Trigger(trigger)).map(Some)
}

fn anger(b: body::AngerLevel) -> Result<AngerConfig, WardenError> {
    let sounds = b
        .on_increase_sounds
        .iter()
        .map(|sound| Ok((molang(&sound.condition)?, Arc::from(sound.sound.as_str()))))
        .collect::<Result<Vec<_>, MolangError>>()?;
    Ok(AngerConfig {
        decrement_ticks: ticks(b.anger_decrement_interval).max(1),
        angry_boost: b.angry_boost,
        angry_threshold: b.angry_threshold,
        annoyingness: b.default_annoyingness,
        projectile_annoyingness: b.default_projectile_annoyingness,
        max_anger: b.max_anger,
        nuisance: match &b.nuisance_filter {
            Some(json) => filter(json)?,
            None => Filter::always(),
        },
        sounds: sounds.into(),
        drops_calm_targets: b.remove_targets_below_angry_threshold,
    })
}

fn heartbeat(b: body::Heartbeat) -> Result<HeartbeatConfig, WardenError> {
    if let Some(sound) = b.sound_event.filter(|sound| sound != "heartbeat") {
        return Err(WardenError::Heartbeat(sound));
    }
    let interval = b.interval.as_ref().map(molang).transpose()?;
    Ok(HeartbeatConfig(interval.flatten()))
}

/// Register the kinds of this file.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    // The controls of every goal here are Java Edition's: all of them stand
    // still and look, but for the chase to a noise.
    let stands = GoalControls::MOVE | GoalControls::LOOK;
    insert(builder, anger)?;
    insert_infallible(builder, |_: body::SuspectTracking| SuspectTracking)?;
    builder.register(
        |b: body::Heartbeat| Ok(heartbeat(b)?),
        |config: &HeartbeatConfig, entity| {
            if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
                metadata.set_int(ids::HEARTBEAT_INTERVAL_TICKS, FIRST_HEARTBEAT);
                metadata.set_int(ids::HEARTBEAT_SOUND_EVENT, HEARTBEAT_SOUND);
            }
            entity.insert(config.clone());
        },
        |entity| {
            if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
                metadata.set_int(ids::HEARTBEAT_INTERVAL_TICKS, FIRST_HEARTBEAT);
                metadata.set_int(ids::HEARTBEAT_SOUND_EVENT, NO_HEARTBEAT_SOUND);
            }
            entity.remove::<HeartbeatConfig>();
        },
    )?;
    insert(builder, <DigGoal as TryFrom<body::BehaviorDig>>::try_from)?;
    insert(builder, move |b: body::BehaviorEmerge| {
        Ok::<_, WardenError>(EmergeGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, stands),
            ticks: ticks(b.duration),
            on_done: event(b.on_done)?,
        })
    })?;
    insert_infallible(builder, move |b: body::BehaviorRoar| RoarGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, stands),
        ticks: ticks(b.duration),
    })?;
    insert_infallible(builder, move |b: body::BehaviorSniff| SniffGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, stands),
        ticks: ticks(b.duration),
        cooldown: (ticks(b.cooldown_range.min), ticks(b.cooldown_range.max)),
        radius: f64::from(b.sniffing_radius),
        suspicion: (
            f64::from(b.suspicion_radius_horizontal),
            f64::from(b.suspicion_radius_vertical),
        ),
    })?;
    insert_infallible(builder, move |b: body::BehaviorSonicBoom| SonicBoomGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, stands),
        ticks: ticks(b.duration),
        strike_after: ticks(b.duration_until_attack_sound),
        cooldown: ticks(b.attack_cooldown),
        damage: b.attack_damage,
        range: (
            f64::from(b.attack_range_horizontal),
            f64::from(b.attack_range_vertical),
        ),
        knockback_across: f64::from(b.knockback_horizontal_strength),
        knockback_up: f64::from(b.knockback_vertical_strength),
        knockback_cap: f64::from(b.knockback_height_cap),
        charge_sound: Arc::from(b.charge_sound.as_str()),
        attack_sound: Arc::from(b.attack_sound.as_str()),
    })?;
    insert_infallible(
        builder,
        move |b: body::BehaviorInvestigateSuspiciousLocation| InvestigateGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            radius: f64::from(b.goal_radius),
            speed_multiplier: b.speed_multiplier,
        },
    )
}
