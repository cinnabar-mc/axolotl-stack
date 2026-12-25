//! A player hits a projectile: a fireball flies back (`reflect_on_hurt`), a
//! shulker's bullet breaks (`destroy_on_hurt`, [`super::homing::shatter`]).
//!
//! The projectile keeps its speed and flies where the player looks, and the
//! player becomes its owner: it can now hit its first shooter, no longer hits
//! the player, and its damage and explosion count for the player. BDS was not
//! asked; the direction is Java Edition's (the published description only
//! says it flies back towards the attacker).

use bevy_ecs::prelude::*;

use super::launch::view_direction;
use super::{ProjectileConfig, ProjectileFlight, Stuck, heading};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{GameMode, Health, Player, Position, Rotation, Velocity};
use crate::entity::definition::components::RawCollisionBox;
use crate::entity::mob::constants::MELEE_REACH;
use crate::registry::collision::Aabb;
use crate::server::game::client_packets::permissions::{Ability, may};

/// `player` attacks `projectile`; returns whether it was reflected or broke. The
/// server's own positions decide the reach, as for a hit on a mob
/// (`mob::combat::player_attack`).
pub fn struck_by_player(world: &mut World, player: Entity, projectile: Entity) -> bool {
    let able = world.get::<Player>(player).is_some()
        && world
            .get::<GameMode>(player)
            .is_some_and(|mode| *mode != GameMode::Spectator)
        && !world.get::<Health>(player).is_some_and(Health::is_dead)
        && may(world, player, Ability::AttackMobs);
    let (Some(eye), Some(look), Some(feet), Some(velocity), Some(flight), Some(rules)) = (
        world.get::<Position>(player).map(|p| p.0),
        world.get::<Rotation>(player).copied(),
        world.get::<Position>(projectile).map(|p| p.0),
        world.get::<Velocity>(projectile).map(|v| v.0),
        world.get::<ProjectileFlight>(projectile).copied(),
        world
            .get::<ProjectileConfig>(projectile)
            .map(|config| config.0.clone()),
    ) else {
        return false;
    };
    let now = world.resource::<TickCounter>().current;
    let ready = rules
        .reflects_after
        .is_some_and(|after| now.saturating_sub(flight.launched_tick) >= after)
        && world.get::<Stuck>(projectile).is_none();
    let (width, height) = world
        .get::<RawCollisionBox>(projectile)
        .map_or((0.0, 0.0), |b| (f64::from(b.width), f64::from(b.height)));
    let aabb = Aabb::from_feet(feet, width, height);
    let direction = view_direction(look.yaw, look.pitch);
    // A position or rotation that is not a number is in reach of nothing.
    let in_reach = eye.distance_squared(eye.clamp(aabb.min, aabb.max)) <= MELEE_REACH * MELEE_REACH;
    if rules.destroy_on_hurt && able && in_reach {
        super::homing::shatter(world, projectile, &rules);
        return true;
    }
    if !(able && ready && in_reach && direction.is_finite()) {
        return false;
    }
    let velocity = direction * velocity.length();
    let (yaw, pitch) = heading(velocity);
    let mut entity = world.entity_mut(projectile);
    // A projectile's head yaw stays 0, as at its launch.
    entity.insert((
        Velocity(velocity),
        Rotation::with_head_yaw(yaw, pitch, 0.0),
        ProjectileFlight {
            owner: Some(player),
            ..flight
        },
    ));
    true
}
