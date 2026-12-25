//! The evoker's spells: `minecraft:behavior.summon_entity` and
//! `minecraft:behavior.send_event` (run by `mob::ai::spell`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, Color255RGBA, SummonShape, SummonTarget};
use unastar_data::actor_identifiers::ActorType;
use unastar_rules::filter::Filter;

use super::common::{FilterError, filter, insert};
use super::hostile::controls;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Most actors one step summons, steps a spell has, and the longest time and
/// distance in it: the packs stay far below, and a cast stays bounded.
const MAX_SUMMONS: i32 = 64;
const MAX_STEPS: usize = 16;
const MAX_SECONDS: f32 = 3600.0;
const MAX_DISTANCE: f32 = 64.0;

/// Why a spell goal cannot be compiled.
#[derive(Debug, Error)]
pub enum SpellError {
    #[error("spell {field} {value} is outside 0..={max}")]
    Range {
        field: &'static str,
        value: f32,
        max: f32,
    },
    #[error("a spell of {0} steps: at most {MAX_STEPS} are supported")]
    Steps(usize),
    #[error("spell particle_color {0:?} is not #RRGGBB or #AARRGGBB")]
    Color(String),
    #[error("summon_entity entity_type {0:?} is not an actor")]
    Actor(String),
    #[error("summon_entity entity_lifespan of {0}: only evocation fangs have one")]
    Lifespan(String),
    #[error("summoned evocation fangs without an entity_lifespan are not implemented")]
    EndlessFang,
    #[error(transparent)]
    Filter(#[from] FilterError),
}

impl ComponentError for SpellError {}

/// What every spell has.
#[derive(Debug, Clone, PartialEq)]
pub struct SpellBase {
    /// The target must be between these distances, blocks.
    pub min_range: f64,
    pub max_range: f64,
    /// Ticks from one cast to the next of this spell.
    pub cooldown_ticks: u64,
    /// Ticks the caster holds its casting pose.
    pub cast_ticks: u32,
    /// The colour of its particles (ARGB); `None`: no casting pose.
    pub colour: Option<i32>,
    pub weight: f32,
    /// Evaluated with the target as `other`.
    pub filter: Filter,
    pub start_sound: Option<&'static str>,
}

/// What a summoning step creates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Summoned {
    /// Evocation fangs that live this long (`entity::evocation_fang`).
    Fangs {
        life_ticks: u64,
    },
    Mob(ActorType),
}

/// One step of a [`SummonSpell`].
#[derive(Debug, Clone, PartialEq)]
pub struct SummonStep {
    /// Ticks after the cast began.
    pub at_tick: u32,
    pub sound: Option<&'static str>,
    pub shape: SummonShape,
    pub centre: SummonTarget,
    pub count: u32,
    /// Ticks between two summons of the step.
    pub ticks_apart: u32,
    /// The circle's radius, or the length of the line.
    pub size: f64,
    pub summons: Summoned,
    /// Fired on each summoned mob.
    pub event: Option<Arc<str>>,
    /// At most this many of the mob within this distance of the caster.
    pub cap: Option<(usize, f64)>,
}

/// One `summon_choices` entry.
#[derive(Debug, Clone, PartialEq)]
pub struct SummonSpell {
    pub base: SpellBase,
    pub steps: Arc<[SummonStep]>,
}

/// `minecraft:behavior.summon_entity`: cast summoning spells at the target.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SummonEntityGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub spells: Arc<[SummonSpell]>,
}

/// One step of an [`EventSpell`].
#[derive(Debug, Clone, PartialEq)]
pub struct EventStep {
    pub at_tick: u32,
    pub sound: Option<&'static str>,
    pub event: Arc<str>,
}

/// One `event_choices` entry.
#[derive(Debug, Clone, PartialEq)]
pub struct EventSpell {
    pub base: SpellBase,
    pub steps: Arc<[EventStep]>,
}

/// `minecraft:behavior.send_event`: cast a spell that fires an event on a
/// nearby actor its filter picks.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SendEventGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub spells: Arc<[EventSpell]>,
}

/// Register the spell goal kinds. Casting holds the caster still and
/// facing its target.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, |b: body::BehaviorSummonEntity| {
        let spells = b
            .summon_choices
            .iter()
            .map(summon_spell)
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, SpellError>(SummonEntityGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            spells: spells.into(),
        })
    })?;
    insert(builder, |b: body::BehaviorSendEvent| {
        let spells = b
            .event_choices
            .iter()
            .map(event_spell)
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, SpellError>(SendEventGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            spells: spells.into(),
        })
    })
}

fn bounded(field: &'static str, value: f32, max: f32) -> Result<f32, SpellError> {
    if (0.0..=max).contains(&value) {
        Ok(value)
    } else {
        Err(SpellError::Range { field, value, max })
    }
}

/// Seconds as whole ticks.
fn ticks(field: &'static str, seconds: f32) -> Result<u32, SpellError> {
    Ok((bounded(field, seconds, MAX_SECONDS)? * TICKS_PER_SECOND).round() as u32)
}

/// A particle colour as ARGB, opaque when it names no alpha.
fn argb(colour: &Color255RGBA) -> Result<i32, SpellError> {
    match colour {
        Color255RGBA::String(text) => {
            let hex = text.strip_prefix('#').unwrap_or(text);
            let value = u32::from_str_radix(hex, 16).ok();
            match (hex.len(), value) {
                (8, Some(value)) => Ok(value as i32),
                (6, Some(value)) => Ok((value | 0xFF00_0000) as i32),
                _ => Err(SpellError::Color(text.clone())),
            }
        }
        Color255RGBA::Array([r, g, b, a]) => {
            let byte = |channel: &i32| (*channel).clamp(0, 255) as u32;
            Ok(((byte(a) << 24) | (byte(r) << 16) | (byte(g) << 8) | byte(b)) as i32)
        }
    }
}

fn summon_spell(b: &body::SummonActorGoalDefinitionSpellData) -> Result<SummonSpell, SpellError> {
    if b.sequence.len() > MAX_STEPS {
        return Err(SpellError::Steps(b.sequence.len()));
    }
    let mut at_tick = 0;
    let steps = b
        .sequence
        .iter()
        .map(|step| {
            at_tick += ticks("base_delay", step.base_delay)?;
            summon_step(step, at_tick)
        })
        .collect::<Result<Vec<_>, SpellError>>()?;
    let colour = argb(&b.particle_color)?;
    Ok(SummonSpell {
        base: SpellBase {
            min_range: f64::from(b.min_activation_range),
            max_range: f64::from(bounded(
                "max_activation_range",
                b.max_activation_range,
                MAX_DISTANCE,
            )?),
            cooldown_ticks: u64::from(ticks("cooldown_time", b.cooldown_time)?),
            cast_ticks: ticks("cast_duration", b.cast_duration)?,
            colour: b.do_casting.then_some(colour),
            weight: bounded("weight", b.weight, f32::MAX)?,
            filter: match &b.filters {
                Some(json) => filter(json)?,
                None => Filter::always(),
            },
            start_sound: b.start_sound_event.sound_name(),
        },
        steps: steps.into(),
    })
}

fn summon_step(
    b: &body::SummonActorGoalDefinitionSpellStage,
    at_tick: u32,
) -> Result<SummonStep, SpellError> {
    let actor = ActorType::from_name(&b.entity_type)
        .ok_or_else(|| SpellError::Actor(b.entity_type.clone()))?;
    let summons = match (actor, b.entity_lifespan) {
        (ActorType::EvocationFang, life) if life > 0.0 => Summoned::Fangs {
            life_ticks: u64::from(ticks("entity_lifespan", life)?),
        },
        (ActorType::EvocationFang, _) => return Err(SpellError::EndlessFang),
        (_, life) if life > 0.0 => return Err(SpellError::Lifespan(b.entity_type.clone())),
        _ => Summoned::Mob(actor),
    };
    let count = bounded(
        "num_entities_spawned",
        b.num_entities_spawned as f32,
        MAX_SUMMONS as f32,
    )?;
    let cap_radius = bounded("summon_cap_radius", b.summon_cap_radius, MAX_DISTANCE)?;
    Ok(SummonStep {
        at_tick,
        sound: b.sound_event.sound_name(),
        shape: b.shape,
        centre: b.target,
        count: count as u32,
        ticks_apart: ticks("delay_per_summon", b.delay_per_summon)?,
        size: f64::from(bounded("size", b.size, MAX_DISTANCE)?),
        summons,
        event: (!b.summon_event.is_empty()).then(|| Arc::from(b.summon_event.as_str())),
        cap: (b.summon_cap > 0).then_some((b.summon_cap as usize, f64::from(cap_radius))),
    })
}

fn event_spell(b: &body::SendEventChoice) -> Result<EventSpell, SpellError> {
    if b.sequence.len() > MAX_STEPS {
        return Err(SpellError::Steps(b.sequence.len()));
    }
    let mut at_tick = 0;
    let steps = b
        .sequence
        .iter()
        .map(|step| {
            at_tick += ticks("base_delay", step.base_delay)?;
            Ok(EventStep {
                at_tick,
                sound: step.sound_event.sound_name(),
                event: Arc::from(step.event.as_str()),
            })
        })
        .collect::<Result<Vec<_>, SpellError>>()?;
    Ok(EventSpell {
        base: SpellBase {
            min_range: f64::from(b.min_activation_range),
            max_range: f64::from(bounded(
                "max_activation_range",
                b.max_activation_range,
                MAX_DISTANCE,
            )?),
            cooldown_ticks: u64::from(ticks("cooldown_time", b.cooldown_time)?),
            cast_ticks: ticks("cast_duration", b.cast_duration)?,
            colour: Some(argb(&b.particle_color)?),
            weight: bounded("weight", b.weight, f32::MAX)?,
            filter: match &b.filters {
                Some(json) => filter(json)?,
                None => Filter::always(),
            },
            start_sound: b.start_sound_event.sound_name(),
        },
        steps: steps.into(),
    })
}
