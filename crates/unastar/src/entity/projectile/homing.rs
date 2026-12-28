//! `minecraft:projectile` `homing`: the shulker's bullet, which steers itself
//! to its target.
//!
//! The pack only says that it homes, breaks when it is hurt
//! (`destroy_on_hurt`) and gives its hit's damage and levitation. How it flies is
//! measured on BDS 1.26.71 (`docs/research/shulker-bds-1.26.71.md`):
//!
//! - It starts [`START_AHEAD`] from its shooter's middle, level, toward its target.
//! - It flies along one axis at a time, toward the cell its target is in, for 10
//!   to 50 ticks or until it is level with the target on that axis; then it picks
//!   another. Nearer than [`STRAIGHT_RANGE`] to that cell it heads straight for
//!   the target.
//! - It speeds up by [`GAIN`] a tick and turns to its course by [`TURN`] of the
//!   difference; drag and gravity do not act on it.
//! - It takes no way whose next cell is not air. Once on its way it looks for a block in the
//!   wrong place ([`looks_at`]) and may break on one.
//! - Once its target is dead or gone it falls by [`FALL`] a tick and keeps its way.
//!
//! BDS's flies until it hits something; ours ends after [`LIFETIME`]
//! ticks, so that those that reach nothing do not add up.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::{ProjectileRules, heading};
use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, Position, Rotation, Velocity};
use crate::entity::mob::ai::Candidate;
use crate::entity::mob::life::shulker::{Shell, holds};
use crate::entity::mob::net::sound::level_event;
use crate::entity::systems::BlockSource;
use crate::server::game::block_update::support::Face;
use crate::server::game::redstone::kinds::FACES;
use crate::world::chunk::blocks;

/// The speed of a new course, in blocks a tick, and what it grows by.
const SPEED: f64 = 0.15;
const GAIN: f64 = 1.025;
const TURN: f64 = 0.2;
/// What it falls by once it follows nobody, whatever the pack's `gravity` says.
const FALL: f64 = 0.04;
/// Where it starts: this far from its shooter's middle, level, toward its target, and
/// this high over the shooter's feet, for one on the floor or under a ceiling and for
/// one on a wall.
const START_AHEAD: f64 = 1.0;
const START_HEIGHT: f64 = 0.692;
const START_HEIGHT_ON_A_WALL: f64 = 0.39;
/// Nearer than this to the middle of its target's cell it heads straight for the target.
const STRAIGHT_RANGE: f64 = 2.0;
/// It keeps a course for this many ticks, one to five times.
const COURSE_TICKS: u32 = 10;
/// Tries to find a free way when none leads to the target.
const WAY_TRIES: usize = 5;
/// The ticks one flies at most, a safety cap of ours.
pub(super) const LIFETIME: u64 = 1200;

/// Where a homing projectile is going.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) struct Homing {
    target: Entity,
    /// The way whose end makes it pick again: the one it flies, or any at all while it
    /// heads straight for its target.
    way: Face,
    /// The velocity it turns to.
    course: DVec3,
    /// Ticks until it picks its way again.
    ticks: u32,
}

fn along(way: Option<Face>, other: Face) -> bool {
    way.is_some_and(|way| way == other || way == other.opposite())
}

/// How high over its place a projectile aims at `target`: half the diagonal of its box's
/// width and height, not half its height.
fn aim_height(target: &Candidate) -> f64 {
    let size = target.aabb.max - target.aabb.min;
    size.x.hypot(size.y) / 2.0
}

/// Where a bullet of `shooter` with its feet at `feet` starts to fly at `target`.
fn start(world: &World, shooter: Entity, feet: DVec3, target: Entity) -> DVec3 {
    let on_a_wall = world
        .get::<Shell>(shooter)
        .is_some_and(|shell| shell.face.offset().y == 0);
    let height = if on_a_wall {
        START_HEIGHT_ON_A_WALL
    } else {
        START_HEIGHT
    };
    let ahead = Candidate::of(world, target).map_or(DVec3::ZERO, |target| {
        let toward = target.pos - feet;
        DVec3::new(toward.x, 0.0, toward.z).normalize_or_zero()
    });
    feet + ahead * START_AHEAD + DVec3::Y * height
}

/// `shooter` shot `projectile` at `target`. It flies first along any axis: also that of the
/// wall its shooter sits on.
pub(crate) fn begin(world: &mut World, projectile: Entity, shooter: Entity, target: Entity) {
    let Some(feet) = world.get::<Position>(shooter).map(|position| position.0) else {
        return;
    };
    let start = start(world, shooter, feet, target);
    let mut homing = Homing {
        target,
        way: Face::Down,
        course: DVec3::ZERO,
        ticks: 0,
    };
    choose(world, &mut homing, start, None);
    let (yaw, pitch) = heading(homing.course);
    world.entity_mut(projectile).insert((
        Position(start),
        Velocity(DVec3::ZERO),
        Rotation::with_head_yaw(yaw, pitch, 0.0),
        homing,
    ));
}

/// The target while the projectile follows it: alive and, which is provisional, no spectator.
fn followed(world: &World, target: Entity) -> Option<Candidate> {
    Candidate::of(world, target)
        .filter(|_| world.get::<GameMode>(target) != Some(&GameMode::Spectator))
}

/// The cell `target` is in: a player's is the one its eyes are in.
fn cell_of(target: &Candidate) -> IVec3 {
    target.pos.floor().as_ivec3()
}

/// How a homing projectile may go on.
#[derive(Debug, Clone, PartialEq)]
enum Ways {
    /// Straight at this point.
    Straight(DVec3),
    /// Any of these.
    Nearer(Vec<Face>),
    /// None leads nearer: any at all, a free one if a few tries find one.
    Any,
}

/// The ways on from `at` to `target`, not along the axis of `avoid`. `free` says of each of
/// [`FACES`] whether the cell there is air: only such a one leads nearer.
fn ways(target: &Candidate, at: DVec3, avoid: Option<Face>, free: [bool; 6]) -> Ways {
    let height = aim_height(target);
    let goal = (target.pos + DVec3::Y * height).floor();
    if (goal + DVec3::splat(0.5)).distance(at) < STRAIGHT_RANGE {
        return Ways::Straight(goal + DVec3::new(0.5, height, 0.5));
    }
    let toward = goal.as_ivec3() - at.floor().as_ivec3();
    let nearer: Vec<Face> = FACES
        .into_iter()
        .zip(free)
        .filter(|&(face, free)| free && toward.dot(face.offset()) > 0 && !along(avoid, face))
        .map(|(face, _)| face)
        .collect();
    if nearer.is_empty() {
        Ways::Any
    } else {
        Ways::Nearer(nearer)
    }
}

/// Pick the way on from `at`, not along the axis of `avoid`.
fn choose(world: &mut World, homing: &mut Homing, at: DVec3, avoid: Option<Face>) {
    let Some(target) = followed(world, homing.target) else {
        return;
    };
    let cell = at.floor().as_ivec3();
    let free = FACES.map(|face| world.block_at(cell + face.offset()) == Some(*blocks::AIR));
    let ways = ways(&target, at, avoid, free);
    let rng = &mut world.resource_mut::<EntityRandom>().0;
    let mut any = rng.gen_range(0..FACES.len());
    let (way, point) = match ways {
        Ways::Straight(point) => (FACES[any], point),
        Ways::Nearer(nearer) => {
            let way = nearer[rng.gen_range(0..nearer.len())];
            (way, at + way.offset().as_dvec3())
        }
        Ways::Any => {
            for _ in 0..WAY_TRIES {
                if free[any] {
                    break;
                }
                any = rng.gen_range(0..FACES.len());
            }
            (FACES[any], at + FACES[any].offset().as_dvec3())
        }
    };
    homing.way = way;
    homing.course = (point - at).normalize_or_zero() * SPEED;
    homing.ticks = COURSE_TICKS * rng.gen_range(1..=5);
}

/// The velocity `projectile` moves with this tick, `velocity` being its last.
pub(super) fn steer(
    world: &mut World,
    projectile: Entity,
    _rules: &ProjectileRules,
    velocity: DVec3,
) -> DVec3 {
    let course = world.get::<Homing>(projectile).and_then(|homing| {
        followed(world, homing.target)?;
        Some((homing.course * GAIN).clamp(DVec3::NEG_ONE, DVec3::ONE))
    });
    let Some(course) = course else {
        return velocity - DVec3::Y * FALL;
    };
    if let Some(mut homing) = world.get_mut::<Homing>(projectile) {
        homing.course = course;
    }
    velocity + (course - velocity) * TURN
}

/// The cell BDS looks into, from the one a projectile is in, to see whether its way along
/// `way` is blocked: always the same one for an axis, whatever the way. (As if the number of
/// the axis were that of a side: x 0, down; y 1, up; z 2, north.) So one that flies north
/// turns before a pillar, one that flies south, east or west goes into it, and over the
/// ground each way east and west ends at once.
fn looks_at(way: Face) -> Face {
    match way {
        Face::West | Face::East => Face::Down,
        Face::Down | Face::Up => Face::Up,
        Face::North | Face::South => Face::North,
    }
}

/// Whether BDS takes the way along `way` from `cell` for blocked: by a block that holds a
/// shulker.
fn blocked(world: &World, cell: IVec3, way: Face) -> bool {
    world
        .block_at(cell + looks_at(way).offset())
        .is_some_and(|state| holds(world, state))
}

/// Whether a projectile at `at` that flies along `way` is to pick another.
fn ends(world: &World, target: &Candidate, at: DVec3, way: Face) -> bool {
    let cell = at.floor().as_ivec3();
    blocked(world, cell, way) || (cell_of(target) - cell).dot(way.offset()) == 0
}

/// `projectile` moved to `at`: it may pick another way.
pub(super) fn moved(world: &mut World, projectile: Entity, _shooter: Option<Entity>, at: DVec3) {
    let Some(mut homing) = world.get::<Homing>(projectile).copied() else {
        return;
    };
    if let Some(target) = followed(world, homing.target) {
        homing.ticks = homing.ticks.saturating_sub(1);
        if homing.ticks == 0 {
            let way = homing.way;
            choose(world, &mut homing, at, Some(way));
        }
        let way = homing.way;
        if ends(world, &target, at, way) {
            choose(world, &mut homing, at, Some(way));
        }
    }
    if let Some(mut stored) = world.get_mut::<Homing>(projectile) {
        *stored = homing;
    }
}

/// Whether `projectile` hits its own shooter too: BDS's never does. 40 bullets that came down
/// on theirs, long after they had left it, went through it to the floor.
pub(super) fn hits_shooter(_world: &World, _projectile: Entity) -> bool {
    false
}

/// The `LevelEvent` of a bullet a player broke, and its data (BDS 1.26.71).
const BROKEN_EVENT: i32 = 2012;
const BROKEN_DATA: i32 = 15;

/// `destroy_on_hurt`: a hit breaks `projectile`. It is seen where it was, and not heard.
pub(super) fn shatter(world: &mut World, projectile: Entity, rules: &ProjectileRules) {
    let Some(at) = world.get::<Position>(projectile).map(|position| position.0) else {
        return;
    };
    if rules.crit_particle_on_hurt {
        level_event(world, at, BROKEN_EVENT, BROKEN_DATA);
    }
    world.despawn(projectile);
}

/// Flies `bullet` of `shooter` at `target` along `path`, where BDS's was after each tick:
/// the first tick after which ours could not be there, whatever it drew. The target is
/// gone from tick `lost` on. A place is as good as another within `off`.
#[cfg(test)]
pub(crate) fn follow_recorded(
    world: &mut World,
    [bullet, shooter, target]: [Entity; 3],
    path: &[DVec3],
    lost: Option<usize>,
    off: f64,
) -> Option<usize> {
    /// Enough draws that a way in six and a length in five are not missed.
    const DRAWS: usize = 240;
    let rules = std::sync::Arc::clone(
        &world
            .get::<super::ProjectileConfig>(bullet)
            .expect("a projectile")
            .0,
    );
    let here = |world: &World| *world.get::<Homing>(bullet).expect("it homes");
    // Every state ours may be in that brought it where BDS's was.
    let mut states: Vec<(Homing, DVec3, DVec3)> = Vec::new();
    for _ in 0..DRAWS {
        begin(world, bullet, shooter, target);
        let start = world.get::<Position>(bullet).expect("it is somewhere").0;
        let state = (here(world), DVec3::ZERO, start);
        if !states.contains(&state) {
            states.push(state);
        }
    }
    for (tick, there) in path.iter().enumerate() {
        if lost == Some(tick) {
            world.despawn(target);
        }
        let mut next = Vec::new();
        for (homing, velocity, at) in states.drain(..) {
            world.entity_mut(bullet).insert(homing);
            let velocity = steer(world, bullet, &rules, velocity);
            let at = at + velocity;
            if at.distance(*there) > off {
                continue;
            }
            let steered = here(world);
            let kept = Homing {
                ticks: steered.ticks.saturating_sub(1),
                ..steered
            };
            for _ in 0..DRAWS {
                world.entity_mut(bullet).insert(steered);
                moved(world, bullet, None, at);
                let state = here(world);
                if !next.contains(&(state, velocity, at)) {
                    next.push((state, velocity, at));
                }
                // Nothing was drawn.
                if state == kept {
                    break;
                }
            }
        }
        if next.is_empty() {
            return Some(tick);
        }
        states = next;
    }
    None
}
