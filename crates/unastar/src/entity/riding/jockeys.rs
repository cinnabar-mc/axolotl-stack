//! `minecraft:addrider`: a mob spawns with its riders (the spider jockeys).

use bevy_ecs::prelude::*;
use tracing::{debug, warn};

use super::{Boarding, mount, place_of};
use crate::entity::mob::components::riding::RidersDue;
use crate::entity::mob::net::network::record_spawn_state;
use crate::entity::mob::{ActorReference, SpawnCause, spawn_mob_as};

/// System (exclusive, after the tick's spawns and before viewers are told):
/// spawn the riders of the mobs that just gained an `addrider`, each on its
/// seat. A rider the mount has no seat for is not kept, which also ends a
/// chain of riders that bring riders.
pub fn spawn_riders(
    world: &mut World,
    due: &mut QueryState<(Entity, &RidersDue)>,
    mut mounts: Local<Vec<(Entity, RidersDue)>>,
) {
    mounts.extend(due.iter(world).map(|(mount, due)| (mount, due.clone())));
    for (mount, due) in mounts.drain(..) {
        world.entity_mut(mount).remove::<RidersDue>();
        for rider in due.0.iter().take(super::MAX_SEATS) {
            spawn_rider(world, mount, rider);
        }
    }
}

/// Spawn `reference` riding `on`; `None` when it cannot be spawned or seated. The
/// seats' `family_types` are asked: BDS 1.26.71's strider that is to bring a
/// zombified piglin comes alone, because the event the piglin spawns with gives it
/// no family.
pub fn spawn_rider(world: &mut World, on: Entity, reference: &ActorReference) -> Option<Entity> {
    let place = place_of(world, on)?;
    let actor = &reference.identifier;
    let rider = match spawn_mob_as(world, reference, place.feet, place.yaw, SpawnCause::Spawned) {
        Ok(rider) => rider,
        Err(error) => {
            warn!(%actor, %error, "a rider could not be spawned");
            return None;
        }
    };
    if let Err(refusal) = mount(world, rider, on, Boarding::Placed) {
        debug!(%actor, %refusal, "a spawned rider could not mount");
        world.despawn(rider);
        return None;
    }
    // Its viewers first see it on its seat.
    record_spawn_state(world, rider, None);
    Some(rider)
}
