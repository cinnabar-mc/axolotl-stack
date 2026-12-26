//! Projectiles turned back: by a player who hits one (`reflect_on_hurt`), and
//! by a mob they bounce off (`minecraft:reflect_projectiles`, [`bounce`]). A
//! shulker's bullet a player hits breaks (`destroy_on_hurt`,
//! [`super::homing::shatter`]).
//!
//! `reflect_on_hurt`: a player hits a fireball back, by hand or with an arrow
//! ([`shoot_back`]).
//!
//! The fireball flies where the player looks, at [`REFLECTED_SPEED`] whatever its
//! speed was, and the player becomes its owner: it can now hit its first shooter,
//! no longer hits the player, and its damage and explosion count for the player.
//! Measured on BDS 1.26.71 (`mob/testdata/bds-1.26.71-nether.json`), where nothing
//! sends a blaze's small fireball back, though it authors `reflect_on_hurt` too.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use unastar_data::actor_identifiers::ActorType;
use unastar_rules::molang::Expr;
use unastar_rules::molang::eval::evaluate_num;

use super::launch::view_direction;
use super::{ProjectileConfig, ProjectileFlight, Stuck, heading};
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, Health, Player, Position, Rotation, Velocity};
use crate::entity::definition::components::RawCollisionBox;
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::death::RewardMolang;
use crate::entity::mob::components::ReflectConfig;
use crate::entity::mob::constants::MELEE_REACH;
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::registry::collision::Aabb;
use crate::server::game::client_packets::permissions::{Ability, may};

/// The speed of a projectile that was hit back, blocks a tick.
pub const REFLECTED_SPEED: f64 = 1.0;

/// Whether hits do anything to `projectile`: none does to a blaze's small fireball,
/// which shots fly through.
pub(super) fn minds_hits(world: &World, projectile: Entity) -> bool {
    world
        .get::<MobKind>(projectile)
        .is_some_and(|kind| kind.0.actor_type != Some(ActorType::SmallFireball))
}

/// Whether a hit sends `projectile` back by now.
fn reflects(world: &World, projectile: Entity) -> bool {
    let (Some(config), Some(flight)) = (
        world.get::<ProjectileConfig>(projectile),
        world.get::<ProjectileFlight>(projectile),
    ) else {
        return false;
    };
    let now = world.resource::<TickCounter>().current;
    minds_hits(world, projectile)
        && config
            .0
            .reflects_after
            .is_some_and(|after| now.saturating_sub(flight.launched_tick) >= after)
        && world.get::<Stuck>(projectile).is_none()
}

/// Send `projectile` where `owner` looks; it is theirs from now on.
fn send_back(world: &mut World, projectile: Entity, owner: Entity) -> bool {
    let (Some(look), Some(flight)) = (
        world.get::<Rotation>(owner).copied(),
        world.get::<ProjectileFlight>(projectile).copied(),
    ) else {
        return false;
    };
    let velocity = view_direction(look.yaw, look.pitch) * REFLECTED_SPEED;
    if !velocity.is_finite() {
        return false;
    }
    let (yaw, pitch) = heading(velocity);
    let mut entity = world.entity_mut(projectile);
    // A projectile's head yaw stays 0, as at its launch.
    entity.insert((
        Velocity(velocity),
        Rotation::with_head_yaw(yaw, pitch, 0.0),
        ProjectileFlight {
            bounced_off: None,
            ..flight
        },
    ));
    super::own(world, projectile, owner);
    true
}

/// Whether `shot` meets projectiles that are hit back: arrows, snowballs and eggs do
/// (BDS 1.26.71), the others were not tried.
pub(super) fn meets_balls(world: &World, shot: Entity) -> bool {
    let kind = world
        .get::<MobKind>(shot)
        .and_then(|kind| kind.0.actor_type);
    matches!(
        kind,
        Some(ActorType::Arrow | ActorType::Snowball | ActorType::Egg)
    )
}

/// `shot` met the projectile `ball`. A player's arrow sends a fireball where its
/// archer looks and bounces off; a snowball and an egg break on it and change
/// nothing (BDS 1.26.71). Whether `shot` is gone. Provisional: a mob's arrow does
/// nothing to it.
pub(super) fn shoot_back(world: &mut World, shot: Entity, ball: Entity) -> bool {
    let kind = world
        .get::<MobKind>(shot)
        .and_then(|kind| kind.0.actor_type);
    if kind != Some(ActorType::Arrow) {
        return true;
    }
    let archer = world
        .get::<ProjectileFlight>(shot)
        .and_then(|flight| flight.owner)
        .filter(|&owner| world.get::<Player>(owner).is_some());
    if let Some(archer) = archer
        && reflects(world, ball)
        && may(world, archer, Ability::AttackMobs)
    {
        send_back(world, ball, archer);
    }
    false
}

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
    let (Some(eye), Some(feet), Some(rules)) = (
        world.get::<Position>(player).map(|p| p.0),
        world.get::<Position>(projectile).map(|p| p.0),
        world
            .get::<ProjectileConfig>(projectile)
            .map(|config| config.0.clone()),
    ) else {
        return false;
    };
    let (width, height) = world
        .get::<RawCollisionBox>(projectile)
        .map_or((0.0, 0.0), |b| (f64::from(b.width), f64::from(b.height)));
    let aabb = Aabb::from_feet(feet, width, height);
    // A position that is not a number is in reach of nothing.
    let in_reach = eye.distance_squared(eye.clamp(aabb.min, aabb.max)) <= MELEE_REACH * MELEE_REACH;
    if rules.destroy_on_hurt && able && in_reach {
        super::homing::shatter(world, projectile, &rules);
        return true;
    }
    able && in_reach && reflects(world, projectile) && send_back(world, projectile, player)
}

/// Turn `velocity` by `azimuth` degrees around the y axis and `elevation`
/// degrees up, and scale it.
fn turned(velocity: DVec3, azimuth: f32, elevation: f32, scale: f32) -> DVec3 {
    let turn = velocity.z.atan2(velocity.x) + f64::from(azimuth).to_radians();
    let rise = velocity.y.atan2(velocity.with_y(0.0).length()) + f64::from(elevation).to_radians();
    let direction = DVec3::new(rise.cos() * turn.cos(), rise.sin(), rise.cos() * turn.sin());
    direction * velocity.length() * f64::from(scale)
}

/// `minecraft:reflect_projectiles`: `projectile`, which met `mob` at `at`,
/// bounces off it instead of hitting it, if the mob names its type. Whether it
/// did. It stays its owner's, so a pearl still takes its thrower along and a
/// kill is the shooter's, but from then on it can hit its owner too, and not the
/// mob again. Provisional: what BDS makes of the owner is not measured.
pub(super) fn bounce(world: &mut World, projectile: Entity, mob: Entity, at: DVec3) -> bool {
    let Some(config) = world.get::<ReflectConfig>(mob) else {
        return false;
    };
    let named = world
        .get::<MobKind>(projectile)
        .and_then(|kind| kind.0.actor_type)
        .is_some_and(|actor| config.projectiles.contains(&actor));
    if !named {
        return false;
    }
    let config = config.clone();
    let seed = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .r#gen::<u64>();
    let mut molang = RewardMolang {
        world,
        mob,
        last_hit_by_player: false,
        rng: StdRng::seed_from_u64(seed),
    };
    let mut value = |expression: &Option<Arc<Expr>>, default: f32| {
        expression
            .as_ref()
            .and_then(|expression| evaluate_num(expression, &mut molang).ok())
            .filter(|value| value.is_finite())
            .unwrap_or(default)
    };
    let (azimuth, elevation) = (value(&config.azimuth, 0.0), value(&config.elevation, 0.0));
    let scale = value(&config.scale, 1.0);
    let (Some(velocity), Some(flight)) = (
        world.get::<Velocity>(projectile).map(|v| v.0),
        world.get::<ProjectileFlight>(projectile).copied(),
    ) else {
        return false;
    };
    let velocity = turned(velocity, azimuth, elevation, scale);
    let (yaw, pitch) = heading(velocity);
    world.entity_mut(projectile).insert((
        Position(at),
        Velocity(velocity),
        Rotation::with_head_yaw(yaw, pitch, 0.0),
        ProjectileFlight {
            bounced_off: Some(mob),
            ..flight
        },
    ));
    if let Some(centre) = body_centre(world, mob) {
        play_level_sound(world, Some(mob), centre, &config.sound, -1);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_half_turn_sends_a_projectile_back_the_way_it_came() {
        let velocity = DVec3::new(1.2, -0.3, 0.9);
        let back = turned(velocity, 180.0, 0.0, 0.5);
        let expected = DVec3::new(-0.6, -0.15, -0.45);
        assert!(back.distance(expected) < 1.0e-6, "{back}");
        let up = turned(DVec3::X, 0.0, 90.0, 2.0);
        assert!(up.distance(DVec3::Y * 2.0) < 1.0e-6, "{up}");
    }
}
