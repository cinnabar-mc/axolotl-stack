//! What a mob does about its new name: the `minecraft:nameable` events (a
//! vindicator named "Johnny" attacks every mob but illagers, and stops once
//! it gets another name). Names are compared exactly. Whatever sets a
//! name tag calls [`named`].

use bevy_ecs::prelude::*;
use tracing::warn;

use crate::entity::definition::apply_pending_definitions;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::NameableConfig;
use crate::entity::mob::events::fire_event;

/// `mob` was named `name`: fire that name's event on it, else the default
/// one.
pub fn named(world: &mut World, mob: Entity, name: &str) {
    let Some(event) = world
        .get::<NameableConfig>(mob)
        .and_then(|config| config.event(name))
        .cloned()
    else {
        return;
    };
    let Some(handle) = world
        .get::<MobKind>(mob)
        .and_then(|kind| kind.0.events.event(&event.0))
    else {
        warn!(event = %event.0, "nameable names an event the mob does not define");
        return;
    };
    if let Err(error) = fire_event(world, mob, &handle, None) {
        warn!(event = %event.0, %error, "nameable event failed");
        return;
    }
    apply_pending_definitions(world);
}
