//! `minecraft:projectile` `homing`: the shulker's bullet, which steers itself
//! to its target.
//!
//! The pack only says that it homes, breaks when it is hurt
//! (`destroy_on_hurt`) and gives its hit's damage and levitation. No capture
//! shows one fly, so its flight is Java Edition's:
//!
//! - It leaves the middle of its shooter, not along the axis the shell sits on.
//! - It flies along one axis at a time, toward the target where that way is
//!   free, for 10 to 50 ticks or until something is ahead or it is level with
//!   the target on that axis; then it picks another. Within [`STRAIGHT_RANGE`]
//!   it heads straight for the middle of the target.
//! - It speeds up by [`GAIN`] a tick and turns to its course by [`TURN`] of the
//!   difference; drag and gravity do not act on it.
//! - Once its target is dead or gone it falls.
//! - It can hit its shooter as soon as it has left it.
//!
//! Java Edition's flies until it hits something; ours ends after [`LIFETIME`]
//! ticks, so that those that reach nothing do not add up.

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;

use super::{ProjectileRules, heading};
use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, PhysicsBody, Position, Rotation, Velocity};
use crate::entity::definition::components::RawCollisionBox;
use crate::entity::mob::ai::Candidate;
use crate::entity::mob::constants::{CRIT_PARTICLE, PROJECTILE_PARTICLE_LEVEL_EVENT};
use crate::entity::mob::life::shulker::Shell;
use crate::entity::mob::net::sound::{level_event, queue_synced_sound};
use crate::entity::systems::BlockSource;
use crate::registry::collision::{Aabb, block_collision_aabbs};
use crate::server::game::block_update::support::Face;
use crate::server::game::redstone::kinds::FACES;
use crate::world::chunk::blocks;

/// The speed of a new course, in blocks a tick, and what it grows by.
const SPEED: f64 = 0.15;
const GAIN: f64 = 1.025;
const TURN: f64 = 0.2;
/// Nearer than this to its target it heads straight for it.
const STRAIGHT_RANGE: f64 = 2.0;
/// It keeps a course for this many ticks, one to five times.
const COURSE_TICKS: u32 = 10;
/// Tries to find a free way when none leads to the target.
const WAY_TRIES: usize = 5;
/// The ticks one flies at most, a safety cap of ours.
pub(super) const LIFETIME: u64 = 1200;
/// It has left its shooter when their boxes are this far apart.
const LEFT_BY: f64 = 1.0;

/// Where a homing projectile is going.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) struct Homing {
    target: Entity,
    /// The way it flies along an axis; none straight at its target.
    way: Option<Face>,
    /// The velocity it turns to.
    course: DVec3,
    /// Ticks until it picks its way again.
    ticks: u32,
    left_shooter: bool,
}

fn along(way: Option<Face>, other: Face) -> bool {
    way.is_some_and(|way| way == other || way == other.opposite())
}

/// `shooter` shot `projectile` at `target`: it starts from the shooter's middle.
pub(crate) fn begin(world: &mut World, projectile: Entity, shooter: Entity, target: Entity) {
    let (Some(feet), Some(height)) = (
        world.get::<Position>(shooter).map(|position| position.0),
        world.get::<PhysicsBody>(shooter).map(|body| body.height),
    ) else {
        return;
    };
    let own = world
        .get::<RawCollisionBox>(projectile)
        .map_or(0.0, |b| f64::from(b.height.max(0.0)));
    let start = feet + DVec3::Y * (height - own) / 2.0;
    let mut homing = Homing {
        target,
        way: None,
        course: DVec3::ZERO,
        ticks: 0,
        left_shooter: false,
    };
    let held_at = world.get::<Shell>(shooter).map(|shell| shell.face);
    choose(world, &mut homing, start, held_at);
    let (yaw, pitch) = heading(homing.course);
    world.entity_mut(projectile).insert((
        Position(start),
        Velocity(DVec3::ZERO),
        Rotation::with_head_yaw(yaw, pitch, 0.0),
        homing,
    ));
}

/// The target while the projectile follows it: alive and no spectator.
fn followed(world: &World, target: Entity) -> Option<Candidate> {
    Candidate::of(world, target)
        .filter(|_| world.get::<GameMode>(target) != Some(&GameMode::Spectator))
}

/// Pick the way on from `at`, not along the axis of `avoid`.
fn choose(world: &mut World, homing: &mut Homing, at: DVec3, avoid: Option<Face>) {
    let Some(target) = followed(world, homing.target) else {
        return;
    };
    let half = (target.aabb.max.y - target.aabb.min.y) / 2.0;
    let goal = (target.feet() + DVec3::Y * half).floor();
    let mut point = goal + DVec3::new(0.5, half, 0.5);
    let mut way = None;
    if (goal + DVec3::splat(0.5)).distance(at) >= STRAIGHT_RANGE {
        let cell = at.floor().as_ivec3();
        let toward = goal.as_ivec3() - cell;
        let free = FACES.map(|face| world.block_at(cell + face.offset()) == Some(*blocks::AIR));
        let nearer: Vec<Face> = FACES
            .into_iter()
            .zip(free)
            .filter(|&(face, free)| free && toward.dot(face.offset()) > 0 && !along(avoid, face))
            .map(|(face, _)| face)
            .collect();
        let rng = &mut world.resource_mut::<EntityRandom>().0;
        let face = if nearer.is_empty() {
            let mut index = rng.gen_range(0..FACES.len());
            for _ in 0..WAY_TRIES {
                if free[index] {
                    break;
                }
                index = rng.gen_range(0..FACES.len());
            }
            FACES[index]
        } else {
            nearer[rng.gen_range(0..nearer.len())]
        };
        point = at + face.offset().as_dvec3();
        way = Some(face);
    }
    homing.way = way;
    homing.course = (point - at).normalize_or_zero() * SPEED;
    homing.ticks = COURSE_TICKS * world.resource_mut::<EntityRandom>().0.gen_range(1..=5);
}

/// The velocity `projectile` moves with this tick, `velocity` being its last.
pub(super) fn steer(
    world: &mut World,
    projectile: Entity,
    rules: &ProjectileRules,
    velocity: DVec3,
) -> DVec3 {
    let course = world.get::<Homing>(projectile).and_then(|homing| {
        followed(world, homing.target)?;
        Some((homing.course * GAIN).clamp(DVec3::NEG_ONE, DVec3::ONE))
    });
    let Some(course) = course else {
        return velocity - DVec3::Y * rules.gravity;
    };
    if let Some(mut homing) = world.get_mut::<Homing>(projectile) {
        homing.course = course;
    }
    velocity + (course - velocity) * TURN
}

/// `projectile` moved to `at`: it may pick another way.
pub(super) fn moved(world: &mut World, projectile: Entity, shooter: Option<Entity>, at: DVec3) {
    let Some(mut homing) = world.get::<Homing>(projectile).copied() else {
        return;
    };
    homing.left_shooter |= !touches(world, projectile, shooter, at);
    if let Some(target) = followed(world, homing.target) {
        if homing.ticks > 0 {
            homing.ticks -= 1;
            if homing.ticks == 0 {
                let way = homing.way;
                choose(world, &mut homing, at, way);
            }
        }
        if let Some(way) = homing.way {
            let step = way.offset();
            let cell = at.floor().as_ivec3();
            let blocked = world
                .block_at(cell + step)
                .is_some_and(|state| block_collision_aabbs(state).next().is_some());
            let level = (target.feet().floor().as_ivec3() - cell).dot(step) == 0;
            if blocked || level {
                choose(world, &mut homing, at, Some(way));
            }
        }
    }
    if let Some(mut stored) = world.get_mut::<Homing>(projectile) {
        *stored = homing;
    }
}

/// Whether `projectile` at `at` is still about its shooter.
fn touches(world: &World, projectile: Entity, shooter: Option<Entity>, at: DVec3) -> bool {
    let Some(shooter) = shooter.and_then(|shooter| Candidate::of(world, shooter)) else {
        return false;
    };
    let (width, height) = world
        .get::<RawCollisionBox>(projectile)
        .map_or((0.0, 0.0), |b| (f64::from(b.width), f64::from(b.height)));
    Aabb::from_feet(at, width, height)
        .inflate(DVec3::splat(LEFT_BY))
        .intersects(&shooter.aabb)
}

/// Whether `projectile` hits its own shooter too: a homing one that left it.
pub(super) fn hits_shooter(world: &World, projectile: Entity) -> bool {
    world
        .get::<Homing>(projectile)
        .is_some_and(|homing| homing.left_shooter)
}

/// `destroy_on_hurt`: a hit breaks `projectile`.
pub(super) fn shatter(world: &mut World, projectile: Entity, rules: &ProjectileRules) {
    let Some(feet) = world.get::<Position>(projectile).map(|position| position.0) else {
        return;
    };
    let height = world
        .get::<RawCollisionBox>(projectile)
        .map_or(0.0, |b| f64::from(b.height.max(0.0)));
    let at = feet + DVec3::Y * (height / 2.0);
    if rules.crit_particle_on_hurt {
        level_event(world, at, PROJECTILE_PARTICLE_LEVEL_EVENT, CRIT_PARTICLE);
    }
    if let Some(sound) = &rules.hit_sound {
        queue_synced_sound(world, None, at, sound, -1);
    }
    world.despawn(projectile);
}
