//! Body components: `minecraft:breathable`, `minecraft:nameable`,
//! `minecraft:cannot_be_attacked` and
//! `minecraft:pushable_by_entity`/`minecraft:pushable_by_block`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use bevy_ecs::world::EntityWorldMut;
use jolyne::valentine::actor_data_i_ds as ids;
use thiserror::Error;
use unastar_data::actor_components::body;

use super::ball::{self, BallPresets};
use super::blocks::NamedBlocks;
use super::common::{
    FilterError, SelfEvent, SelfEventError, UnknownBlock, insert_infallible, self_event,
};
use super::vehicle::{self, PushPresets};
use crate::entity::components::AirSupply;
use crate::entity::definition::metadata::EntityMetadata;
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
    #[error("pushable_by_entity: {0}")]
    PushFilter(#[from] FilterError),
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
    /// A name tag renames the mob.
    pub allow_name_tag_renaming: bool,
    /// The name shows from afar, not only when looked at (actor data
    /// `NAMETAG_ALWAYS_SHOW`, 1 for BDS's players, whose definition sets it).
    pub always_show: bool,
    /// Special names and the event each fires.
    name_actions: Arc<[(Arc<[String]>, SelfEvent)]>,
    /// Fired for every other name.
    default_trigger: Option<SelfEvent>,
}

impl NameableConfig {
    /// The event being named `name` fires.
    pub fn event(&self, name: &str) -> Option<&SelfEvent> {
        self.name_actions
            .iter()
            .find(|(names, _)| names.iter().any(|special| special == name))
            .map(|(_, event)| event)
            .or(self.default_trigger.as_ref())
    }
}

/// `minecraft:pushable_by_entity` / `minecraft:pushable_by_block` presence.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pushable {
    pub by_entity: bool,
    pub by_block: bool,
}

/// The `none` preset of a mount's `minecraft:pushable_by_entity`: a sulfur cube with
/// a block in it does not push it while a player drives it. Every such preset of the
/// packs asks for that, so its filter is not kept.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SteadyUnderway;

/// `minecraft:cannot_be_attacked`: no mob takes the actor as its target (the
/// ghast). Players still hit it. The component that lifts it,
/// `minecraft:ignore_cannot_be_attacked`, is in no vanilla definition.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CannotBeAttacked;

/// `minecraft:not_pickable_from_inside`: a player whose eyes are inside the
/// mob's box cannot hit it (`mob::combat::player_attack`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotPickableFromInside;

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
    builder.register(
        |b: body::Nameable| Ok(compile_nameable(&b)?),
        apply_nameable,
        remove_nameable,
    )?;
    insert_infallible(builder, |_: body::CannotBeAttacked| CannotBeAttacked)?;
    insert_infallible(builder, |_: body::NotPickableFromInside| {
        NotPickableFromInside
    })?;
    builder.register(
        |b: body::PushableByEntity| {
            let balls = ball::presets(&b).map_err(BodyError::from)?;
            let steady = b
                .presets
                .iter()
                .any(|preset| preset.push_mode == body::PushMode::None);
            Ok((vehicle::push_presets(b)?, balls, steady))
        },
        |(vehicles, balls, steady): &(PushPresets, Option<BallPresets>, bool), entity| {
            set_pushable(entity, |p| p.by_entity = true);
            if !vehicles.0.is_empty() {
                entity.insert(vehicles.clone());
            }
            if let Some(balls) = balls {
                entity.insert(balls.clone());
            }
            if *steady {
                entity.insert(SteadyUnderway);
            }
        },
        |entity| {
            set_pushable(entity, |p| p.by_entity = false);
            entity.remove::<(PushPresets, BallPresets, SteadyUnderway)>();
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

fn compile_nameable(b: &body::Nameable) -> Result<NameableConfig, BodyError> {
    let actions = b
        .name_actions
        .iter()
        .flatten()
        .filter_map(|action| {
            let event = action.on_named.as_ref()?;
            let names: Arc<[String]> = action.name_filter.iter().flatten().cloned().collect();
            Some(self_event(event).map(|event| (names, event)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(NameableConfig {
        allow_name_tag_renaming: b.allow_name_tag_renaming,
        always_show: b.always_show,
        name_actions: actions.into(),
        default_trigger: b.default_trigger.as_ref().map(self_event).transpose()?,
    })
}

fn apply_nameable(value: &NameableConfig, entity: &mut EntityWorldMut<'_>) {
    // Also a 0: actors that do not live have -1 there, but BDS 1.26.51's cushion,
    // the one of them with this component, has 0.
    show_name_always(entity, value.always_show);
    entity.insert(value.clone());
}

fn remove_nameable(entity: &mut EntityWorldMut<'_>) {
    let config = entity.take::<NameableConfig>();
    if config.is_some_and(|config| config.always_show) {
        show_name_always(entity, false);
    }
}

fn show_name_always(entity: &mut EntityWorldMut<'_>, always: bool) {
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_byte(ids::NAMETAG_ALWAYS_SHOW, i8::from(always));
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn nameable(actor: &str) -> NameableConfig {
        let definition = unastar_data::actor_definitions::get(actor).unwrap();
        let body = definition.components["minecraft:nameable"].clone();
        compile_nameable(&serde_json::from_value(body).unwrap()).unwrap()
    }

    #[test]
    fn a_special_name_fires_its_event_and_any_other_name_the_default_one() {
        let vindicator = nameable("minecraft:vindicator");
        let event = |name| vindicator.event(name).map(|event| event.0.to_string());
        assert_eq!(event("Johnny").as_deref(), Some("minecraft:start_johnny"));
        assert_eq!(event("johnny").as_deref(), Some("minecraft:stop_johnny"));
        assert_eq!(nameable("minecraft:cow").event("Johnny"), None);
    }

    #[test]
    fn always_show_shows_the_name_while_the_component_lasts() {
        let player = nameable("minecraft:player");
        assert!(player.always_show && !player.allow_name_tag_renaming);
        let mut world = World::new();
        let mut entity = world.spawn(EntityMetadata::living_base());
        let shown = |entity: &EntityWorldMut<'_>| {
            let metadata = entity.get::<EntityMetadata>().unwrap();
            format!("{:?}", metadata.get(ids::NAMETAG_ALWAYS_SHOW).unwrap())
        };
        let hidden = shown(&entity);
        apply_nameable(&player, &mut entity);
        assert_ne!(shown(&entity), hidden);
        remove_nameable(&mut entity);
        assert_eq!(shown(&entity), hidden);
        apply_nameable(&nameable("minecraft:cow"), &mut entity);
        assert_eq!(shown(&entity), hidden);
    }
}
