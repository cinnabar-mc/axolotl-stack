//! `minecraft:annotation.open_door`: a mob opens the doors its path leads
//! through and closes them behind it.
//!
//! A per-tick check after the AI moved every mob, like door breaking. A
//! closed door (not iron) in the cell of the waypoint walked to, or of the
//! next, opens once the mob is within [`OPEN_DISTANCE`] of its middle. The
//! mob remembers one door. It closes it when it is [`CLOSE_DISTANCE`] away or
//! [`CLOSE_TICKS`] later, unless someone stands in it.
//!
//! Provisional: the distances are Java Edition's, and no mob opening a door
//! is captured on BDS.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;

use super::nearby::Nearby;
use super::{MobBrain, PathBlockTable};
use crate::entity::components::Position;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::systems::BlockSource;
use crate::registry::collision::Aabb;
use crate::server::game::block_use::swing_door;

/// How near a mob opens a door, horizontally.
const OPEN_DISTANCE: f64 = 1.5;
/// How far past it the mob closes it again.
const CLOSE_DISTANCE: f64 = 1.5;
/// The longest a door is kept open.
const CLOSE_TICKS: u64 = 100;

/// The door a mob opened and is to close.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct OpenedDoor {
    /// Its lower half.
    pub lower: IVec3,
    pub close_at: u64,
}

fn away(feet: DVec3, cell: IVec3) -> f64 {
    let middle = cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    (feet - middle).with_y(0.0).length()
}

pub(super) fn tick_door_openers(
    world: &mut World,
    mobs: impl Iterator<Item = Entity>,
    nearby: &Nearby,
    tick: u64,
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
            let passed = away(feet, door.lower) > CLOSE_DISTANCE || tick >= door.close_at;
            if !passed || occupied(nearby, door.lower) {
                continue;
            }
            swing_door(world, door.lower, false);
            world.entity_mut(mob).remove::<OpenedDoor>();
        }
        if let Some(cell) = door_ahead(world, mob, feet)
            && let Some(lower) = swing_door(world, cell, true)
        {
            world.entity_mut(mob).insert(OpenedDoor {
                lower,
                close_at: tick + CLOSE_TICKS,
            });
        }
    }
}

/// The cell of a door on the mob's path within its reach.
fn door_ahead(world: &World, mob: Entity, feet: DVec3) -> Option<IVec3> {
    let (index, path) = world.get::<MobBrain>(mob)?.nav.current()?;
    let table = world.resource::<PathBlockTable>();
    path.iter()
        .skip(index)
        .take(2)
        .map(|waypoint| waypoint.feet.floor().as_ivec3())
        .find(|&cell| {
            away(feet, cell) <= OPEN_DISTANCE
                && world
                    .block_at(cell)
                    .is_some_and(|state| table.is_door(state) && !table.is_iron_door(state))
        })
}

/// Whether a mob or a player stands in the door.
fn occupied(nearby: &Nearby, lower: IVec3) -> bool {
    let corner = lower.as_dvec3();
    let doorway = Aabb::new(corner, corner + DVec3::new(1.0, 2.0, 1.0));
    nearby.mobs_in(doorway).next().is_some()
        || nearby
            .players_within(corner + DVec3::new(0.5, 0.0, 0.5), 1.0)
            .next()
            .is_some()
}
