//! Frosted ice, the ice Frost Walker leaves on water ([`super::super::boots`]).
//!
//! It is looked at every second or two. One look in three, and each one while
//! fewer than four frosted blocks are beside it, cracks it a stage further, and
//! after the last stage it is water again; but only in light that is bright
//! enough for its stage, so it stays in the dark. Ice that melts takes along
//! what is left with fewer than two frosted neighbours, so a path does not end
//! in single blocks.
//!
//! Not measured on BDS 1.26.51: the times and rules are Java Edition's. Ice
//! whose wait a restart forgot goes on at a random tick.

use bevy_ecs::prelude::*;
use glam::IVec3;
use rand::Rng;

use super::NEIGHBOURS;
use crate::entity::EntityRandom;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::blocks::{set_block, write_block};
use crate::server::game::liquids::evaporate::melted_ice;
use crate::server::game::scheduled::{is_scheduled, schedule};
use crate::world::light::brightness;

const AGE: &str = "age";
const LAST_AGE: i32 = 3;
/// Ticks until new ice is looked at, and from each look to the next.
const FIRST_LOOK: std::ops::RangeInclusive<u64> = 60..=120;
const NEXT_LOOK: std::ops::RangeInclusive<u64> = 20..=40;
/// One look in this many cracks ice that is held on all sides.
const CRACKS: u32 = 3;
/// Ice with fewer frosted neighbours cracks at every look; with fewer than the
/// second it goes when one beside it melts.
const HELD: usize = 4;
const ALONE: usize = 2;
/// Whole ice cracks in more light than this, less for each stage and what the
/// ice itself dampens.
const DARK: i32 = 11;
/// The most blocks that go with one that melts; the others melt by their own
/// looks.
const MELTS_ALONG: usize = 64;

fn is_frosted(world: &World, pos: IVec3) -> bool {
    world
        .block_at(pos)
        .is_some_and(|state| world.registry().is(state, BlockId::FROSTED_ICE))
}

fn frosted_beside(world: &World, pos: IVec3) -> usize {
    NEIGHBOURS
        .into_iter()
        .filter(|offset| is_frosted(world, pos + *offset))
        .count()
}

fn wait(world: &mut World, pos: IVec3, ticks: std::ops::RangeInclusive<u64>) {
    let ticks = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(ticks);
    schedule(world, pos, ticks);
}

/// The ticks after which the frosted ice of a chunk that loaded is looked at.
pub(crate) const LOADED_LOOK: u64 = *NEXT_LOOK.start();

/// A block was set at `pos`: new frosted ice waits for its first look.
pub(crate) fn placed(world: &mut World, pos: IVec3) {
    if is_frosted(world, pos) && !is_scheduled(world, pos) {
        wait(world, pos, FIRST_LOOK);
    }
}

/// A random tick on frosted ice: it goes on if nothing else will look at it.
pub(crate) fn random_tick(world: &mut World, pos: IVec3) {
    if !is_scheduled(world, pos) {
        wait(world, pos, NEXT_LOOK);
    }
}

/// The look due at `pos`, where `state` of `entry` stands. Whether it is
/// frosted ice.
pub(crate) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    if entry.block_id() != BlockId::FROSTED_ICE {
        return false;
    }
    let age = match entry.state_value(state, AGE) {
        Some(StateValue::Int(age)) => age,
        _ => LAST_AGE,
    };
    let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
    let cracks = rng.gen_ratio(1, CRACKS) || frosted_beside(world, pos) < HELD;
    let own = i32::from(unastar_data::light::of(state).dampening);
    if cracks && i32::from(brightness(world, pos)) > DARK - age - own {
        if age >= LAST_AGE {
            melt(world, pos);
            return true;
        }
        if let Some(next) = entry.with_state_value(state, AGE, StateValue::Int(age + 1)) {
            write_block(world, pos, next, false);
        }
    }
    wait(world, pos, NEXT_LOOK);
    true
}

/// The ice at `pos` turns to water, and with it the neighbours it leaves alone.
fn melt(world: &mut World, pos: IVec3) {
    let mut going = vec![pos];
    let mut gone = 0;
    while let Some(pos) = going.pop() {
        if gone > MELTS_ALONG || !is_frosted(world, pos) {
            continue;
        }
        gone += 1;
        let left = melted_ice(world);
        set_block(world, pos, left.0, false);
        for offset in NEIGHBOURS {
            let beside = pos + offset;
            if is_frosted(world, beside) && frosted_beside(world, beside) < ALONE {
                going.push(beside);
            }
        }
    }
}
