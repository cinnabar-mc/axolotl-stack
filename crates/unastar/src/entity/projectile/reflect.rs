//! Projectiles turned back: by a player who hits one (`reflect_on_hurt`), and
//! by a mob they bounce off (`minecraft:reflect_projectiles`, [`bounce`]). A
//! shulker's bullet a player hits breaks (`destroy_on_hurt`,
//! [`super::homing::shatter`]).
//!
//! `reflect_on_hurt`: a player hits a fireball back.
//!
//! The projectile keeps its speed and flies where the player looks, and the
//! player becomes its owner: it can now hit its first shooter, no longer hits
//! the player, and its damage and explosion count for the player. BDS was not
//! asked; the direction is Java Edition's (the published description only
//! says it flies back towards the attacker).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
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
            bounced_off: None,
            ..flight
        },
    ));
    super::own(world, projectile, player);
    true
}

/// Turn `velocity` by `azimuth` degrees around the y axis and `elevation`
/// degrees up, and scale it.
fn turned(velocity: DVec3, azimuth: f32, elevation: f32, scale: f32) -> DVec3 {
    let turn = velocity.z.atan2(velocity.x) + f64::from(azimuth).to_radians();
    let rise = velocity.y.atan2(velocity.with_y(0.0).length()) + f64::from(elevation).to_radians();
    let direction = DVec3::new(rise.cos() * turn.cos(), rise.sin(), rise.cos() * turn.sin());
    direction * velocity.length() * f64::from(scale)
}

/// How much of its climb or fall a bounced projectile keeps, in degrees over degrees: BDS
/// 1.26.71 turned 5.7 to 17.4 degrees down into 2.2 to 8.2, 0.39 to 0.48 of them. The rule
/// behind that is not known.
const FLATTENS: f64 = 0.4;

/// A projectile that bounced off this mob and is still held by it ([`bounce`]).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Held(Entity);

/// `minecraft:reflect_projectiles`: `projectile`, which met `mob` at `at`,
/// bounces off it instead of hitting it, if the mob names its type. Whether it
/// did.
///
/// BDS 1.26.71 turns it and halves its speed once, and then holds it: as long as the mob
/// stands where it was met it stays there, while its motion goes on ageing (gravity,
/// drag). Once the mob is away it flies on with what is left. It stays its owner's: a
/// pearl still takes its thrower along, and flies through them as it did on its way out.
pub(super) fn bounce(world: &mut World, projectile: Entity, mob: Entity, at: DVec3) -> bool {
    if world.get::<Held>(projectile) == Some(&Held(mob)) {
        age(world, projectile);
        return true;
    }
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
    let level = velocity.with_y(0.0).length();
    let pitch = velocity.y.atan2(level) * FLATTENS;
    let flat = velocity.with_y(0.0).normalize_or_zero() * pitch.cos();
    let velocity = (flat + DVec3::Y * pitch.sin()) * velocity.length();
    let velocity = turned(velocity, azimuth, elevation, scale);
    let (yaw, pitch) = heading(velocity);
    world.entity_mut(projectile).insert((
        Position(at),
        Velocity(velocity),
        Rotation::with_head_yaw(yaw, pitch, 0.0),
        // It meets the mob again on every tick it is held.
        ProjectileFlight {
            bounced_off: None,
            ..flight
        },
        Held(mob),
    ));
    age(world, projectile);
    if let Some(centre) = body_centre(world, mob) {
        play_level_sound(world, Some(mob), centre, &config.sound, -1);
    }
    true
}

/// What a tick does to the motion of a projectile that is held.
fn age(world: &mut World, projectile: Entity) {
    let Some(rules) = world
        .get::<ProjectileConfig>(projectile)
        .map(|config| config.0.clone())
    else {
        return;
    };
    if let Some(mut velocity) = world.get_mut::<Velocity>(projectile) {
        velocity.0 *= rules.inertia;
        velocity.0.y -= rules.gravity;
    }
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
