//! The sounds of a player's head going under water and coming out of it.
//!
//! BDS 1.26.51 sends `ambient.underwater.enter` and `ambient.underwater.exit`
//! at the middle of the player, as its own sound, to it and to the players
//! around it (347 and 98 of them recorded). A player that is teleported out of
//! the water comes out silently; one that is teleported into it is heard.
//!
//! Provisional: the head is under water when the eyes are, by the rule the
//! player's breath follows ([`super::breath`]).

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::Dead;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{GameMode, Player, Position};
use crate::entity::mob::constants::PLAYER_BOX_HEIGHT;
use crate::entity::mob::events::under_water_at;
use crate::entity::mob::net::sound::play_level_sound;
use crate::world::ecs::AwaitingSpawnStatus;

/// A move of this many blocks in one tick is a teleport.
const TELEPORT: f64 = 8.0;

/// Where a player's eyes were a tick ago, and whether that was under water.
#[derive(Component, Debug, Clone, Copy)]
pub struct Submerged {
    eyes: DVec3,
    under: bool,
}

type Swimmers = QueryState<
    (
        Entity,
        &'static Position,
        &'static GameMode,
        Option<&'static Submerged>,
    ),
    (With<Player>, Without<Dead>, Without<AwaitingSpawnStatus>),
>;

/// The middle of a player whose eyes are at `eyes`.
pub(crate) fn middle(eyes: DVec3) -> DVec3 {
    eyes - DVec3::Y * (PLAYER_EYE_HEIGHT - PLAYER_BOX_HEIGHT / 2.0)
}

/// System (exclusive, after the breath): the sounds of this tick. Where a
/// player joins is no sound.
pub fn hear_heads(
    world: &mut World,
    players: &mut Swimmers,
    mut moved: Local<Vec<(Entity, Submerged)>>,
) {
    for (player, position, mode, before) in players.iter(world) {
        let eyes = position.0;
        if *mode == GameMode::Spectator {
            continue;
        }
        let Some(under) = under_water_at(world, eyes) else {
            continue;
        };
        moved.push((player, Submerged { eyes, under }));
        let Some(before) = before.filter(|before| before.under != under) else {
            continue;
        };
        let sound = if under {
            "ambient.underwater.enter"
        } else if before.eyes.distance_squared(eyes) < TELEPORT * TELEPORT {
            "ambient.underwater.exit"
        } else {
            continue;
        };
        play_level_sound(world, Some(player), middle(eyes), sound, -1);
    }
    for (player, now) in moved.drain(..) {
        world.entity_mut(player).insert(now);
    }
}
