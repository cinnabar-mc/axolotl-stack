//! `minecraft:annotation.open_door`: a mob opens the doors its path leads
//! through and closes them behind it.
//!
//! A per-tick check after the AI moved every mob, like door breaking. A
//! closed door (not iron) in the cell of the waypoint walked to, or of the
//! next, opens once the mob touches that cell. The mob remembers one door. It
//! closes it when it is [`CLOSE_DISTANCE`] away or walks nowhere any more,
//! unless another stands in it.
//!
//! BDS 1.26.71's piglin and brute (`mob/testdata/bds-1.26.71-nether.json`)
//! walked against the door, opened it there, 0.8 blocks from its middle, and shut
//! it 1.53 blocks behind it; when their target was gone as it opened they shut it
//! in the next tick, still leaning on it.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;

use super::nearby::Nearby;
use super::{MobBrain, PathBlockTable};
use crate::entity::components::{PhysicsBody, Position};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::systems::BlockSource;
use crate::registry::collision::Aabb;
use crate::server::game::block_use::swing_door;

/// A mob touches a door's cell when it is this near to it.
const TOUCH: f64 = 0.01;
/// How far past it the mob closes it again.
const CLOSE_DISTANCE: f64 = 1.5;

/// The door a mob opened and is to close.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct OpenedDoor {
    /// Its lower half.
    pub lower: IVec3,
}

fn away(feet: DVec3, cell: IVec3) -> f64 {
    let middle = cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    (feet - middle).with_y(0.0).length()
}

pub(super) fn tick_door_openers(
    world: &mut World,
    mobs: impl Iterator<Item = Entity>,
    nearby: &Nearby,
) {
    for mob in mobs {
        let opener = world
            .get::<ActorFlags>(mob)
            .is_some_and(|flags| flags.get(actor_flags::DOOR_OPENER).unwrap_or(false));
        if !opener {
            continue;
        }
        let Some(feet) = world.get::<Position>(mob).map(|position| position.0) else {
            continue;
        };
        if let Some(door) = world.get::<OpenedDoor>(mob).copied() {
            let walks = world
                .get::<MobBrain>(mob)
                .is_some_and(|brain| brain.nav.current().is_some());
            let passed = away(feet, door.lower) > CLOSE_DISTANCE || !walks;
            if !passed || occupied(nearby, mob, door.lower) {
                continue;
            }
            swing_door(world, door.lower, false);
            world.entity_mut(mob).remove::<OpenedDoor>();
        }
        if let Some(cell) = door_ahead(world, mob, feet)
            && let Some(lower) = swing_door(world, cell, true)
        {
            world.entity_mut(mob).insert(OpenedDoor { lower });
        }
    }
}

/// The cell of a door on the mob's path within its reach.
fn door_ahead(world: &World, mob: Entity, feet: DVec3) -> Option<IVec3> {
    let (index, path) = world.get::<MobBrain>(mob)?.nav.current()?;
    let table = world.resource::<PathBlockTable>();
    let width = world.get::<PhysicsBody>(mob)?.width;
    let near = |cell: IVec3| {
        let beyond = (feet - cell.as_dvec3() - DVec3::splat(0.5)).abs() - 0.5 - width / 2.0;
        beyond.x.max(beyond.z) <= TOUCH
    };
    path.iter()
        .skip(index)
        .take(2)
        .map(|waypoint| waypoint.feet.floor().as_ivec3())
        .find(|&cell| {
            near(cell)
                && world
                    .block_at(cell)
                    .is_some_and(|state| table.is_door(state) && !table.is_iron_door(state))
        })
}

/// Whether a player or a mob other than `opener` stands in the door.
fn occupied(nearby: &Nearby, opener: Entity, lower: IVec3) -> bool {
    let corner = lower.as_dvec3();
    let doorway = Aabb::new(corner, corner + DVec3::new(1.0, 2.0, 1.0));
    nearby.mobs_in(doorway).any(|mob| mob.entity != opener)
        || nearby
            .players_within(corner + DVec3::new(0.5, 0.0, 0.5), 1.0)
            .next()
            .is_some()
}
