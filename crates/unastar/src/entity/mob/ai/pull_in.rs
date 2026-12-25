//! `minecraft:rideable` `pull_in_entities` of a mob: whoever touches it and may
//! ride it gets into a free seat, a drowned onto a wild zombie nautilus. (Boats
//! and minecarts pull in through `entity::vehicle`.) It reads the AI's per-tick
//! index of mobs, so a mob only looks at those that touch its box.
//!
//! Provisional: players are never pulled in, nor a mob that carries somebody.

use bevy_ecs::prelude::*;

use super::Turn;
use super::nearby::Nearby;
use super::targeting::Candidate;
use crate::entity::mob::components::RideableConfig;
use crate::entity::riding::{Boarding, can_ride, mount, mount_of, riders_of};

/// Mobs one mount looks at in a tick.
const MOST_TOUCHED: usize = 16;

/// Seat the mobs that touch one of this tick's living mounts.
pub(super) fn pull_riders_in(world: &mut World, mobs: &[(Entity, Turn)], nearby: &Nearby) {
    for &(carrier, turn) in mobs {
        let pulls = turn != Turn::Die
            && world.get::<RideableConfig>(carrier).is_some_and(|config| {
                config.pulls_in && riders_of(world, carrier).len() < config.seat_count
            });
        if !pulls {
            continue;
        }
        let Some(own) = Candidate::of(world, carrier) else {
            continue;
        };
        let touching: Vec<Entity> = nearby
            .mobs_in(own.aabb)
            .map(|view| view.entity)
            .filter(|&other| other != carrier)
            .take(MOST_TOUCHED)
            .collect();
        for rider in touching {
            let free = world.get_entity(rider).is_ok()
                && mount_of(world, rider).is_none()
                && riders_of(world, rider).is_empty()
                && can_ride(world, rider, carrier).is_ok();
            // Every rider goes through the same checks again as it mounts.
            if free && mount(world, rider, carrier, Boarding::Placed).is_err() {
                break;
            }
        }
    }
}
