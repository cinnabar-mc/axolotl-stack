//! Copper chests: a double chest is one block type, whatever ages it.
//!
//! Which block two halves become when they join follows the public reference
//! (not measured on BDS): the younger of the two ages, and no wax when only
//! one of them was waxed. Afterwards a half that ages, is waxed or is scraped
//! takes the other with it.

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::super::copper::{Scrape, age, scrape};
use super::super::types::BlockRegistryResource;
use super::{BlockContainers, halves, kind_at, send_client_state};
use crate::block_entity::ContainerKind;

/// The block id of the copper chest at `pos`.
fn chest(world: &World, pos: IVec3) -> Option<u32> {
    let (kind, state) = kind_at(world, pos)?;
    let blocks = &world.resource::<BlockRegistryResource>().0;
    (kind == ContainerKind::CopperChest)
        .then(|| blocks.get_by_runtime_id(state).map(|entry| entry.id))
        .flatten()
}

/// Turn the copper chest at `pos` into the block `into`, facing the same way.
fn turn_into(world: &mut World, pos: IVec3, into: u32) {
    let Some((ContainerKind::CopperChest, state)) = kind_at(world, pos) else {
        return;
    };
    let blocks = world.resource::<BlockRegistryResource>().0.clone();
    let (Some(from), Some(into)) = (blocks.get_by_runtime_id(state), blocks.get(into)) else {
        return;
    };
    if from.id != into.id {
        let state = into.state_like(from, state);
        super::super::blocks::set_block(world, pos, state, false);
    }
}

/// The block both halves become when the chest `placed` joins `existing`.
fn joined(existing: u32, placed: u32) -> u32 {
    let unwaxed = |id| match scrape(id) {
        Some(Scrape::WaxOff(unwaxed)) => unwaxed,
        _ => id,
    };
    let (plain_existing, plain_placed) = (unwaxed(existing), unwaxed(placed));
    let same_wax = (plain_existing == existing) == (plain_placed == placed);
    match (same_wax, age(plain_existing) <= age(plain_placed)) {
        (true, true) => existing,
        (true, false) => placed,
        (false, true) => plain_existing,
        (false, false) => plain_placed,
    }
}

/// Make one block type of the halves of a double chest just joined.
pub(super) fn join(world: &mut World, existing: IVec3, placed: IVec3) {
    let (Some(a), Some(b)) = (chest(world, existing), chest(world, placed)) else {
        return;
    };
    let into = joined(a, b);
    turn_into(world, existing, into);
    turn_into(world, placed, into);
    // Neither half has to follow the other: they are alike now.
    let mut containers = world.resource_mut::<BlockContainers>();
    containers
        .reaged
        .retain(|pos| ![existing, placed].contains(pos));
}

/// Let the other half follow every half that became another block since the
/// last tick, and send the chests' actors again: a client drops the actor of a
/// block that changes.
pub(super) fn match_halves(world: &mut World) {
    let reaged = std::mem::take(&mut world.resource_mut::<BlockContainers>().reaged);
    for pos in reaged {
        let Some(block) = chest(world, pos) else {
            continue;
        };
        if let Some((lead, Some(other))) = halves(world, pos) {
            turn_into(world, if pos == lead { other } else { lead }, block);
        }
        send_client_state(world, pos);
    }
}
