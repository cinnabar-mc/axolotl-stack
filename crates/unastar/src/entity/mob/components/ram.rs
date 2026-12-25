//! `minecraft:behavior.ram_attack` and `minecraft:attack_cooldown`: a
//! charging mob (the goat) and the pause it takes before it looks for a new
//! target. Run by `mob::ai::ram`, `mob::combat::ram` and
//! `mob::life::attack_cooldown`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use rand::Rng;
use thiserror::Error;
use unastar_data::actor_components::body::{self, EventTrigger, FloatRange};

use super::common::{SelfEvent, SelfEventError, insert, self_event};
use super::hostile::controls;
use crate::ecs::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::definition::{
    ComponentCompileError, ComponentError, ComponentKindsBuilder, DefinitionError,
};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Why a ram or attack cooldown body cannot be compiled.
#[derive(Debug, Error)]
pub enum RamError {
    #[error(transparent)]
    Event(#[from] SelfEventError),
}

impl ComponentError for RamError {}

/// A range of ticks drawn uniformly, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickRange {
    pub min: u32,
    pub max: u32,
}

impl TickRange {
    /// An authored range of seconds.
    pub fn seconds(range: FloatRange) -> Self {
        let ticks = |seconds: f32| (seconds.max(0.0) * TICKS_PER_SECOND) as u32;
        let min = ticks(range.min);
        Self {
            min,
            max: ticks(range.max).max(min),
        }
    }

    pub fn draw(self, rng: &mut impl Rng) -> u64 {
        u64::from(rng.gen_range(self.min..=self.max))
    }
}

/// `minecraft:behavior.ram_attack`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct RamAttackGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// The target must be at least this far away to be rammed.
    pub min_ram_distance: f64,
    /// Within this distance the mob stops, lowers its head and charges;
    /// farther away it runs closer first.
    pub ram_distance: f64,
    pub run_speed: f32,
    pub ram_speed: f32,
    pub cooldown: TickRange,
    pub knockback_force: f64,
    /// Scales the knockback a baby deals.
    pub baby_knockback_modifier: f64,
    pub on_start: Arc<[SelfEvent]>,
    pub pre_ram_sound: Option<Arc<str>>,
    pub impact_sound: Option<Arc<str>>,
}

/// `minecraft:attack_cooldown`, counting down since the component arrived.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct AttackCooldown {
    /// The server tick the event fires at.
    pub until_tick: u64,
    /// `None` once it has fired, or when none is authored.
    pub on_complete: Option<SelfEvent>,
}

/// The authored cooldown.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AttackCooldownConfig {
    on_complete: Option<SelfEvent>,
    span: TickRange,
}

/// Register the ram goal and attack cooldown kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile_ram)?;
    builder.register(
        |b: body::AttackCooldown| compile_cooldown(b).map_err(ComponentCompileError::from),
        start_cooldown,
        |entity| {
            entity.remove::<AttackCooldown>();
        },
    )
}

fn compile_ram(b: body::BehaviorRamAttack) -> Result<RamAttackGoal, RamError> {
    let on_start = b
        .on_start
        .into_iter()
        .filter(|trigger| !trigger.event.is_empty())
        .map(|trigger| self_event(&EventTrigger::Trigger(trigger)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(RamAttackGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        min_ram_distance: f64::from(b.min_ram_distance),
        ram_distance: f64::from(b.ram_distance),
        run_speed: b.run_speed,
        ram_speed: b.ram_speed,
        cooldown: TickRange::seconds(b.cooldown_range),
        knockback_force: f64::from(b.knockback_force),
        baby_knockback_modifier: f64::from(b.baby_knockback_modifier),
        on_start: on_start.into(),
        pre_ram_sound: b.pre_ram_sound.sound_name().map(Arc::from),
        impact_sound: b.ram_impact_sound.sound_name().map(Arc::from),
    })
}

fn compile_cooldown(b: body::AttackCooldown) -> Result<AttackCooldownConfig, RamError> {
    let complete = b.attack_cooldown_complete_event;
    Ok(AttackCooldownConfig {
        on_complete: (!complete.event.is_empty())
            .then(|| self_event(&EventTrigger::Trigger(complete)))
            .transpose()?,
        span: TickRange::seconds(b.attack_cooldown_time),
    })
}

/// The cooldown runs from the tick the component is added.
fn start_cooldown(config: &AttackCooldownConfig, entity: &mut EntityWorldMut<'_>) {
    let until_tick = entity.world_scope(|world| {
        let now = world.resource::<TickCounter>().current;
        now + config
            .span
            .draw(&mut world.get_resource_or_init::<EntityRandom>().0)
    });
    entity.insert(AttackCooldown {
        until_tick,
        on_complete: config.on_complete.clone(),
    });
}
