//! `minecraft:instant_despawn`: the mob is gone on the tick after it gains the
//! component, without dying: no loot, no experience, no death animation. The
//! creaking crumbles this way.

use bevy_ecs::prelude::*;

use crate::entity::mob::components::InstantDespawn;

/// System (`EntityLogicSet`): remove the mobs that are to go at once.
pub fn despawn_instantly(mut commands: Commands, mobs: Query<Entity, Added<InstantDespawn>>) {
    for mob in &mobs {
        commands.entity(mob).despawn();
    }
}
