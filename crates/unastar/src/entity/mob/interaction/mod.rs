//! Players acting on mobs: packet ingress and dispatch ([`actions`]) and
//! item interactions ([`interact`]: dyeing, spawn eggs, feeding, authored
//! `minecraft:interact` rows; [`leash`]: leads; [`naming`]: name tags).

pub mod actions;
#[cfg(test)]
mod bds_mooshroom;
pub mod interact;
pub mod leash;
pub mod naming;

use bevy_ecs::prelude::*;
use tracing::warn;

use super::MobKind;
use super::components::SelfEvent;

/// Fire the event a component names on `mob`, with `other` as its other
/// subject.
pub(crate) fn fire_self_event(
    world: &mut World,
    mob: Entity,
    event: &SelfEvent,
    other: Option<Entity>,
) {
    let Some(handle) = world
        .get::<MobKind>(mob)
        .and_then(|kind| kind.0.events.event(&event.0))
    else {
        warn!(event = %event.0, "a component names an event its mob does not define");
        return;
    };
    if let Err(error) = super::events::fire_event(world, mob, &handle, other) {
        warn!(event = %event.0, %error, "a component's event failed");
    }
}
