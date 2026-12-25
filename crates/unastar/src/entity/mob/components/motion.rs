//! `minecraft:bounciness`, `minecraft:friction_modifier` and
//! `minecraft:air_drag_modifier`: together the [`MotionModifiers`] of the
//! mob's body, which `mob::derive` also shows as the attributes of the same
//! names.

use bevy_ecs::world::EntityWorldMut;
use thiserror::Error;
use unastar_data::actor_components::body;

use crate::entity::components::MotionModifiers;
use crate::entity::definition::{
    ComponentCompileError, ComponentError, ComponentKindsBuilder, DefinitionError,
};

/// The most the friction and air drag attributes hold (BDS 1.26.51 summons).
const MOST_DRAG: f32 = 256.0;

/// A modifier its attribute cannot hold.
#[derive(Debug, Error)]
#[error("{component} {value} is not in 0..={most}")]
pub struct MotionError {
    component: &'static str,
    value: f32,
    most: f32,
}

impl ComponentError for MotionError {}

fn within(component: &'static str, value: f32, most: f32) -> Result<f64, ComponentCompileError> {
    if (0.0..=most).contains(&value) {
        Ok(f64::from(value))
    } else {
        Err(MotionError {
            component,
            value,
            most,
        }
        .into())
    }
}

fn change(entity: &mut EntityWorldMut<'_>, change: impl FnOnce(&mut MotionModifiers)) {
    let mut modifiers = entity
        .get::<MotionModifiers>()
        .copied()
        .unwrap_or(MotionModifiers::NONE);
    change(&mut modifiers);
    entity.insert(modifiers);
}

/// Register the three kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Bounciness| within("bounciness", b.value, 1.0),
        |value, entity| change(entity, |motion| motion.bounciness = *value),
        |entity| change(entity, |motion| motion.bounciness = 0.0),
    )?;
    builder.register(
        |b: body::FrictionModifier| within("friction_modifier", b.value, MOST_DRAG),
        |value, entity| change(entity, |motion| motion.friction = *value),
        |entity| change(entity, |motion| motion.friction = 1.0),
    )?;
    builder.register(
        |b: body::AirDragModifier| within("air_drag_modifier", b.value, MOST_DRAG),
        |value, entity| change(entity, |motion| motion.air_drag = *value),
        |entity| change(entity, |motion| motion.air_drag = 1.0),
    )
}
