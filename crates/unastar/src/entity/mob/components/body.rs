//! Body components: `minecraft:breathable`, `minecraft:nameable` and
//! `minecraft:pushable_by_entity`/`minecraft:pushable_by_block`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use bevy_ecs::world::EntityWorldMut;
use jolyne::valentine::actor_data_i_ds as ids;
use thiserror::Error;
use unastar_data::actor_components::body;

use super::common::{SelfEvent, SelfEventError, self_event};
use crate::entity::components::AirSupply;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};

/// Why a body component cannot be compiled.
#[derive(Debug, Error)]
pub enum BodyError {
    #[error(transparent)]
    NameEvent(#[from] SelfEventError),
}

impl ComponentError for BodyError {}

/// `minecraft:breathable`. Applying it also (re)creates the [`AirSupply`] pool.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct BreathableConfig {
    /// Seconds of air.
    pub total_supply: i32,
    /// Seconds between suffocation damage once out of air.
    pub suffocate_time: i32,
    pub breathes_air: bool,
    pub breathes_water: bool,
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

/// Register the breathing, naming and pushing component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Breathable| {
            Ok(BreathableConfig {
                total_supply: b.total_supply,
                suffocate_time: b.suffocate_time,
                breathes_air: b.breathes_air,
                breathes_water: b.breathes_water,
            })
        },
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
    builder.register(
        |_: body::PushableByEntity| Ok(()),
        |_, entity| set_pushable(entity, |p| p.by_entity = true),
        |entity| set_pushable(entity, |p| p.by_entity = false),
    )?;
    builder.register(
        |_: body::PushableByBlock| Ok(()),
        |_, entity| set_pushable(entity, |p| p.by_block = true),
        |entity| set_pushable(entity, |p| p.by_block = false),
    )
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
    if value.always_show {
        show_name_always(entity, true);
    }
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
    let max_ticks = (value.total_supply * 20).max(0) as u32;
    entity.insert((
        *value,
        AirSupply {
            current_ticks: max_ticks,
            max_ticks,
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
