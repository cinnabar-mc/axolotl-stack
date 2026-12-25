//! Falls and rides. A ride hands a fall over and never ends one, so nobody
//! escapes a fall by mounting, changing mounts or getting off in mid-air:
//!
//! - who mounts while falling lands on the mount
//!   (`player_life::environment::land_fall`);
//! - a mount that lands lands its riders with it, from the same height and on
//!   the same block, and each is hurt by its own rule. A mount that falls
//!   take nothing from (the chicken) spares its riders too;
//! - a rider that gets off a falling mount falls on from there, or lands when
//!   it is put on the ground beside it.
//!
//! None of it is measured on BDS (`mobs.riding` in the parity catalog).

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::{MAX_STACK, Seated, mount_of, riders_of};
use crate::entity::components::{FallDistance, Player, Position, Velocity};
use crate::entity::mob::MobKind;
use crate::entity::player_life::environment::PlayerFall;

/// A fall going on: the blocks fallen so far and the vertical velocity.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Falling {
    pub distance: f64,
    pub speed: f64,
}

/// The fall `mount` is in, and the height it landed from this tick.
fn of_mount(world: &World, mount: Entity) -> (Falling, Option<f64>) {
    let immune = world
        .get::<MobKind>(mount)
        .is_some_and(|kind| kind.0.native.fall_damage_multiplier == 0.0);
    let Some(fall) = world.get::<FallDistance>(mount).filter(|_| !immune) else {
        return (Falling::default(), None);
    };
    let falling = match world.get::<Seated>(mount) {
        // A mount that rides falls with what carries it.
        Some(seated) => seated.falling,
        None => Falling {
            distance: fall.distance,
            speed: world.get::<Velocity>(mount).map_or(0.0, |v| v.0.y.min(0.0)),
        },
    };
    (falling, fall.landed)
}

/// Hand `mount`'s fall of this tick to its riders. A mob rider's own fall from
/// before it mounted lands here.
pub(super) fn pass_on(world: &mut World, mount: Entity) {
    let (falling, landed) = of_mount(world, mount);
    for rider in riders_of(world, mount).to_vec() {
        let mut rider = world.entity_mut(rider);
        if let Some(mut seated) = rider.get_mut::<Seated>() {
            seated.falling = falling;
        }
        if let Some(mut fall) = rider.get_mut::<PlayerFall>() {
            if let Some(height) = landed {
                fall.landing = Some(fall.landing.map_or(height, |other| other.max(height)));
            }
        } else if let Some(mut fall) = rider.get_mut::<FallDistance>() {
            let own = (fall.distance > 0.0).then_some(fall.distance);
            *fall = FallDistance {
                distance: 0.0,
                landed: landed.into_iter().chain(own).reduce(f64::max),
            };
        }
    }
}

/// `rider`, off its mount, falls on with `falling`.
pub(super) fn go_on(world: &mut World, rider: Entity, falling: Falling) {
    let fall = FallDistance {
        distance: falling.distance,
        landed: None,
    };
    let mut rider = world.entity_mut(rider);
    if let Some(mut own) = rider.get_mut::<PlayerFall>() {
        own.fall = fall;
    }
    if let Some(mut own) = rider.get_mut::<FallDistance>() {
        *own = fall;
    }
    if !rider.contains::<Player>()
        && let Some(mut velocity) = rider.get_mut::<Velocity>()
    {
        velocity.0.y = falling.speed;
    }
}

/// The feet a riding `actor` lands on: those of the mount at the bottom of
/// its stack. `None` for an actor on foot.
pub fn landing_feet(world: &World, actor: Entity) -> Option<DVec3> {
    let mut bottom = mount_of(world, actor)?;
    for _ in 0..MAX_STACK {
        match mount_of(world, bottom) {
            Some(next) => bottom = next,
            None => break,
        }
    }
    world.get::<Position>(bottom).map(|position| position.0)
}
