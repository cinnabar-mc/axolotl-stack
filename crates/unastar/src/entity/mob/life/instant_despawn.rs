//! `minecraft:instant_despawn`: the mob is gone on the tick after it gains the
//! component, without dying: no loot, no experience, no death animation. The
//! creaking crumbles this way, and a copper golem that became a statue. A
//! lead it was on stays behind.

use bevy_ecs::prelude::*;

use crate::entity::mob::components::InstantDespawn;
use crate::entity::mob::leash;

/// System (`EntityLogicSet`, exclusive): remove the mobs that are to go at
/// once.
pub fn despawn_instantly(
    world: &mut World,
    mobs: &mut QueryState<Entity, With<InstantDespawn>>,
    mut going: Local<Vec<Entity>>,
) {
    going.extend(mobs.iter(world));
    for mob in going.drain(..) {
        leash::release(world, mob, None);
        world.despawn(mob);
    }
}
