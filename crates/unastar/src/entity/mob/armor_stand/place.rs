//! Armor stands from their item: into the block on the clicked side, turned
//! to the player in steps of 45 degrees, where nothing is in the way. A
//! dispenser sets one down in front of it, turned as it fires.
//!
//! Provisional, after public descriptions of both editions.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use crate::entity::components::{GameMode, PhysicsBody, Player, Position, Rotation};
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::persistence::mark_exchanged;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::entity::vehicle::place::authored_box;
use crate::registry::collision::Aabb;
use crate::server::game::player_box;

/// The item, and the actor it places.
pub(crate) const ITEM: &str = "minecraft:armor_stand";
/// The sound of setting one down (named by Mojang's protocol docs).
const PLACED: &str = "mob.armor_stand.place";
/// Degrees between two ways a player can turn it.
const STEP: f32 = 45.0;

/// `player` places a stand in the block `pos`. Returns whether it stands.
pub(crate) fn by_player(world: &mut World, player: Entity, pos: IVec3) -> bool {
    let view = world
        .get::<Rotation>(player)
        .map_or(0.0, |rotation| rotation.yaw);
    set_down(world, pos, facing_viewer(view))
}

/// The yaw of a stand that faces a player looking along `yaw`.
fn facing_viewer(yaw: f32) -> f32 {
    (((yaw + 180.0) / STEP).round() * STEP).rem_euclid(360.0)
}

/// A dispenser that fires along `step` sets a stand down in the block `front`.
pub(crate) fn dispense(world: &mut World, front: IVec3, step: IVec3) -> bool {
    let along = step.as_dvec3();
    let yaw = (-along.x).atan2(along.z).to_degrees() as f32;
    set_down(world, front, yaw.rem_euclid(360.0))
}

fn set_down(world: &mut World, pos: IVec3, yaw: f32) -> bool {
    let Some((width, height)) = authored_box(world, ITEM) else {
        return false;
    };
    let feet = pos.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    let aabb = Aabb::from_feet(feet, width, height).inflate(DVec3::splat(-1.0e-6));
    if world.block_at(pos).is_none()
        || collides_with_blocks(&*world, aabb)
        || somebody_in(world, &aabb)
    {
        return false;
    }
    match spawn_mob(world, ITEM, feet, yaw, SpawnCause::Spawned) {
        // It is saved in the same tick as whoever gave the item for it.
        Ok(stand) => mark_exchanged(world, stand),
        Err(error) => {
            tracing::warn!(%error, "an armor stand could not be placed");
            return false;
        }
    }
    play_level_sound(world, None, feet, PLACED, -1);
    true
}

/// Whether a player or an actor with a body is in `aabb`.
fn somebody_in(world: &mut World, aabb: &Aabb) -> bool {
    let mut actors = world.query_filtered::<(&Position, &PhysicsBody), With<MobKind>>();
    let mut players = world.query_filtered::<(&Position, Option<&GameMode>), With<Player>>();
    let actor = actors.iter(world).any(|(position, body)| {
        Aabb::from_feet(position.0, body.width, body.height).intersects(aabb)
    });
    actor
        || players.iter(world).any(|(position, mode)| {
            mode != Some(&GameMode::Spectator) && player_box(position.0).intersects(aabb)
        })
}

#[cfg(test)]
mod tests {
    use super::facing_viewer;

    #[test]
    fn a_stand_faces_its_player_in_eighths_of_a_turn() {
        for (view, stand) in [
            (0.0, 180.0),
            (180.0, 0.0),
            (-90.0, 90.0),
            (10.0, 180.0),
            (30.0, 225.0),
            (179.0, 0.0),
        ] {
            assert_eq!(facing_viewer(view), stand, "a view of {view}");
        }
    }
}
