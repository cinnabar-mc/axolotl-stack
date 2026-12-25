//! Body components: `minecraft:breathable`, `minecraft:nameable`,
//! `minecraft:cannot_be_attacked` and
//! `minecraft:pushable_by_entity`/`minecraft:pushable_by_block`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use bevy_ecs::world::EntityWorldMut;
use thiserror::Error;
use unastar_data::actor_components::body;

use super::blocks::NamedBlocks;
use super::common::{
    SelfEvent, SelfEventError, UnknownBlock, insert, insert_infallible, self_event,
};
use super::vehicle::{self, PushPresets};
use crate::entity::components::AirSupply;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Why a body component cannot be compiled.
#[derive(Debug, Error)]
pub enum BodyError {
    #[error(transparent)]
    NameEvent(#[from] SelfEventError),
    #[error("breathable {field} {seconds} s is not a time an air supply can have")]
    BreathTime { field: &'static str, seconds: f32 },
    #[error("breathable can_dehydrate is not implemented")]
    Dehydrate,
    #[error(transparent)]
    UnknownBlock(#[from] UnknownBlock),
}

impl ComponentError for BodyError {}

/// `minecraft:breathable` (run by `mob::environment::breath`). Applying it
/// also (re)creates the [`AirSupply`] pool.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct BreathableConfig {
    /// `total_supply`, ticks.
    pub max_air: i32,
    /// Air regained a tick while breathing: the full supply over
    /// `inhale_time`, all of it at once without one.
    pub inhale_per_tick: i32,
    /// `suffocate_time`, ticks, 0 or below: a mob out of air is hurt when
    /// its supply falls to this, and starts again from 0.
    pub hurt_at: i32,
    pub breathes_air: bool,
    pub breathes_water: bool,
    pub breathes_lava: bool,
    pub breathes_solids: bool,
    /// Blocks it can, and cannot, breathe in whatever the flags above say.
    pub breathe_blocks: NamedBlocks,
    pub non_breathe_blocks: NamedBlocks,
}

/// `minecraft:nameable`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct NameableConfig {
    pub allow_name_tag_renaming: bool,
    pub always_show: bool,
    /// Events of special names: the names and the event of each
    /// `name_actions` entry ("Johnny" on the vindicator).
    pub name_events: Arc<[(Arc<[String]>, SelfEvent)]>,
    /// Fired for any other name.
    pub default_event: Option<SelfEvent>,
}

impl NameableConfig {
    /// The event of being named `name`.
    pub fn event(&self, name: &str) -> Option<&SelfEvent> {
        self.name_events
            .iter()
            .find(|(names, _)| names.iter().any(|special| special == name))
            .map(|(_, event)| event)
            .or(self.default_event.as_ref())
    }
}

/// `minecraft:pushable_by_entity` / `minecraft:pushable_by_block` presence.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pushable {
    pub by_entity: bool,
    pub by_block: bool,
}

/// `minecraft:cannot_be_attacked`: no mob takes the actor as its target (the
/// ghast). Players still hit it. The component that lifts it,
/// `minecraft:ignore_cannot_be_attacked`, is in no vanilla definition.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CannotBeAttacked;

/// Register the breathing, naming and pushing component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Breathable| compile_breathable(&b).map_err(Into::into),
        apply_breathable,
        |entity| {
            entity.remove::<(BreathableConfig, AirSupply)>();
        },
    )?;
    insert(builder, |b: body::Nameable| {
        let mut name_events: Vec<(Arc<[String]>, SelfEvent)> = Vec::new();
        for action in b.name_actions.into_iter().flatten() {
            if let (Some(names), Some(event)) = (action.name_filter, &action.on_named) {
                name_events.push((names.into(), self_event(event)?));
            }
        }
        Ok::<_, BodyError>(NameableConfig {
            allow_name_tag_renaming: b.allow_name_tag_renaming,
            always_show: b.always_show,
            name_events: name_events.into(),
            default_event: b.default_trigger.as_ref().map(self_event).transpose()?,
        })
    })?;
    insert_infallible(builder, |_: body::CannotBeAttacked| CannotBeAttacked)?;
    builder.register(
        |b: body::PushableByEntity| vehicle::push_presets(b).map_err(Into::into),
        |presets: &PushPresets, entity| {
            set_pushable(entity, |p| p.by_entity = true);
            if !presets.0.is_empty() {
                entity.insert(presets.clone());
            }
        },
        |entity| {
            set_pushable(entity, |p| p.by_entity = false);
            entity.remove::<PushPresets>();
        },
    )?;
    builder.register(
        |_: body::PushableByBlock| Ok(()),
        |_, entity| set_pushable(entity, |p| p.by_block = true),
        |entity| set_pushable(entity, |p| p.by_block = false),
    )
}

/// Compile a `minecraft:breathable` body.
pub(crate) fn compile_breathable(b: &body::Breathable) -> Result<BreathableConfig, BodyError> {
    if b.can_dehydrate {
        return Err(BodyError::Dehydrate);
    }
    // Clients are sent the supply as a short.
    let ticks = |field, seconds: f32, range: std::ops::RangeInclusive<i16>| {
        let ticks = seconds * TICKS_PER_SECOND;
        if (f32::from(*range.start())..=f32::from(*range.end())).contains(&ticks) {
            Ok(ticks.round() as i32)
        } else {
            Err(BodyError::BreathTime { field, seconds })
        }
    };
    let max_air = ticks("total_supply", b.total_supply as f32, 0..=i16::MAX)?;
    let inhale = ticks("inhale_time", b.inhale_time, 0..=i16::MAX)?;
    let blocks =
        |names: &Option<Vec<String>>| NamedBlocks::resolve(names.as_deref().unwrap_or_default());
    Ok(BreathableConfig {
        max_air,
        inhale_per_tick: (max_air / inhale.max(1)).max(1),
        hurt_at: ticks("suffocate_time", b.suffocate_time as f32, i16::MIN..=0)?,
        breathes_air: b.breathes_air,
        breathes_water: b.breathes_water,
        breathes_lava: b.breathes_lava,
        breathes_solids: b.breathes_solids,
        breathe_blocks: blocks(&b.breathe_blocks)?,
        non_breathe_blocks: blocks(&b.non_breathe_blocks)?,
    })
}

fn apply_breathable(value: &BreathableConfig, entity: &mut EntityWorldMut<'_>) {
    entity.insert((
        value.clone(),
        AirSupply {
            current_ticks: value.max_air,
            max_ticks: value.max_air,
        },
    ));
}

fn set_pushable(entity: &mut EntityWorldMut<'_>, edit: impl FnOnce(&mut Pushable)) {
    if !entity.contains::<Pushable>() {
        entity.insert(Pushable::default());
    }
    edit(&mut entity.get_mut::<Pushable>().expect("inserted above"));
}
