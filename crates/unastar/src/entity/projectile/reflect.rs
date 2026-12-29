//! Projectiles turned back: by a player who hits one (`reflect_on_hurt`), and
//! by a mob they bounce off (`minecraft:reflect_projectiles`, [`bounce`]). A
//! shulker's bullet a player hits breaks (`destroy_on_hurt`,
//! [`super::homing::shatter`]).
//!
//! `reflect_on_hurt`: a player hits a projectile back. It flies where the player
//! looks, and the player becomes its owner: it can now hit its first shooter, no
//! longer hits the player, and its damage and explosion count for the player.
//!
//! Measured on BDS 1.26.71 are three of them. A ghast's fireball flies at
//! [`REFLECTED_SPEED`] whatever its speed was, and a player's arrow, snowball or egg
//! sends it back as well ([`shoot_back`], `mob/testdata/bds-1.26.71-nether.json`).
//! Nothing sends a blaze's small fireball back, though it authors the field too. A blue
//! wither skull a player hits by hand flies at [`REFLECTED_SPEED`] as well
//! (`tools/bds-sweep/technical/wither_cases.js`, `backs`); the black one does not author
//! the field. The others (wind charges, the dragon's fireball) were not tried: only a hit
//! by hand turns them, at the speed they had, as Java Edition's.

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

/// The speed of a ghast's fireball or a blue wither skull that was hit back, blocks a
/// tick.
pub const REFLECTED_SPEED: f64 = 1.0;

fn is(world: &World, projectile: Entity, actor: ActorType) -> bool {
    world
        .get::<MobKind>(projectile)
        .is_some_and(|kind| kind.0.actor_type == Some(actor))
}

/// Whether arrows, snowballs and eggs meet `projectile` and may send it back: a
/// ghast's fireball. They fly through a blaze's; the others were not tried.
pub(super) fn is_ball(world: &World, projectile: Entity) -> bool {
    is(world, projectile, ActorType::Fireball)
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
    !is(world, projectile, ActorType::SmallFireball)
        && config
            .0
            .reflects_after
            .is_some_and(|after| now.saturating_sub(flight.launched_tick) >= after)
        && world.get::<Stuck>(projectile).is_none()
}

/// Send `projectile` where `owner` looks; it is theirs from now on.
fn send_back(world: &mut World, projectile: Entity, owner: Entity) -> bool {
    let Some(look) = world.get::<Rotation>(owner).copied() else {
        return false;
    };
    let dangerous = world
        .get::<ProjectileConfig>(projectile)
        .is_some_and(|config| config.0.dangerous);
    let speed = if dangerous || is_ball(world, projectile) {
        REFLECTED_SPEED
    } else {
        let Some(velocity) = world.get::<Velocity>(projectile) else {
            return false;
        };
        velocity.0.length()
    };
    let velocity = view_direction(look.yaw, look.pitch) * speed;
    if !velocity.is_finite() {
        return false;
    }
    let (yaw, pitch) = heading(velocity);
    let mut entity = world.entity_mut(projectile);
    // A projectile's head yaw stays 0, as at its launch.
    entity.insert((Velocity(velocity), Rotation::with_head_yaw(yaw, pitch, 0.0)));
    super::own(world, projectile, owner);
    true
}

/// Whether `shot` meets a ghast's fireball ([`is_ball`]): arrows, snowballs and eggs
/// do (BDS 1.26.71), the others were not tried.
pub(super) fn meets_balls(world: &World, shot: Entity) -> bool {
    let kind = world
        .get::<MobKind>(shot)
        .and_then(|kind| kind.0.actor_type);
    matches!(
        kind,
        Some(ActorType::Arrow | ActorType::Snowball | ActorType::Egg)
    )
}

/// `shot` met the fireball `ball`: a player's sends it where the player looks.
/// The arrow bounces off, a snowball and an egg break. Whether `shot` is gone.
/// Provisional: what a mob or nobody shot does nothing to it.
pub(super) fn shoot_back(world: &mut World, shot: Entity, ball: Entity) -> bool {
    let kind = world
        .get::<MobKind>(shot)
        .and_then(|kind| kind.0.actor_type);
    let shooter = world
        .get::<ProjectileFlight>(shot)
        .and_then(|flight| flight.owner)
        .filter(|&owner| world.get::<Player>(owner).is_some());
    if let Some(shooter) = shooter
        && reflects(world, ball)
        && may(world, shooter, Ability::AttackMobs)
    {
        send_back(world, ball, shooter);
    }
    kind != Some(ActorType::Arrow)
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
    let Some(velocity) = world.get::<Velocity>(projectile).map(|v| v.0) else {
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
