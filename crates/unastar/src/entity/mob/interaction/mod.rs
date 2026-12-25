//! Players acting on mobs: packet ingress and dispatch ([`actions`]) and
//! item interactions ([`interact`]: dyeing, spawn eggs, feeding, authored
//! `minecraft:interact` rows; [`give`]: food put in a mob's hand; [`handover`]:
//! items given to a mob to hold and taken back; [`leash`]: leads; [`naming`]:
//! name tags; [`pets`]: taming, healing and sitting).

pub mod actions;
#[cfg(test)]
mod bds_mooshroom;
pub mod bribe;
mod give;
mod handover;
pub mod interact;
pub mod leash;
pub mod naming;
mod pets;

use bevy_ecs::prelude::*;
use tracing::{debug, warn};

use super::MobKind;
use super::components::SelfEvent;

/// Fire the event a component names on `mob`, with `other` as its other
/// subject. An event the mob does not define does nothing: the vanilla wolf
/// names `minecraft:on_leash` and `minecraft:on_unleash` without defining
/// them, so every lead put on one would log a warning.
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
        debug!(event = %event.0, "a component names an event its mob does not define");
        return;
    };
    if let Err(error) = super::events::fire_event(world, mob, &handle, other) {
        warn!(event = %event.0, %error, "a component's event failed");
    }
}
