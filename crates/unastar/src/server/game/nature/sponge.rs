//! A dry sponge takes up the water around it and is wet then.
//!
//! Not measured on BDS 1.26.51: how far and how much are Java Edition's, which
//! the Minecraft Wiki gives for Bedrock too.

use std::collections::{HashSet, VecDeque};

use bevy_ecs::prelude::World;
use glam::{DVec3, IVec3};

use super::water_depth;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::server::game::block_update::{NEIGHBOURS, world_changed};
use crate::server::game::blocks::together::{tell, together};
use crate::server::game::blocks::{break_particles, pop_block, write_block};
use crate::server::game::liquids::drain;
use crate::world::chunk::blocks::WATER;

/// Steps from the sponge to the farthest water it takes.
const REACH: u32 = 6;
/// Most cells it empties.
const MOST: usize = 64;

/// The sponge at `pos` looks for water.
pub(super) fn check(world: &mut World, pos: IVec3) {
    // The dry blocks and the wet sponge are one change, told before the sound.
    together(world, |world| take_up(world, pos));
}

fn take_up(world: &mut World, pos: IVec3) {
    let emptied = soak(world, pos);
    if emptied.is_empty() {
        return;
    }
    if let Some(wet) = world
        .registry()
        .get(BlockId::WET_SPONGE.0)
        .map(|entry| entry.default_state_id)
    {
        write_block(world, pos, wet, false);
    }
    tell(world);
    let centre = pos.as_dvec3() + DVec3::splat(0.5);
    play_level_sound(world, None, centre, "sponge.absorb", -1);
    break_particles(world, pos, *WATER);
    // Told once all is dry, or the water still there would flow back.
    world_changed(world, pos, false);
    for at in emptied {
        world_changed(world, at, false);
    }
}

/// Empty the water connected to `pos`; the cells it was in.
fn soak(world: &mut World, pos: IVec3) -> Vec<IVec3> {
    let mut seen = HashSet::from([pos]);
    let mut next = VecDeque::from([(pos, 0)]);
    let mut emptied = Vec::new();
    while let Some((from, steps)) = next.pop_front() {
        for offset in NEIGHBOURS {
            let at = from + offset;
            if emptied.len() >= MOST {
                return emptied;
            }
            if !seen.insert(at) || water_depth(world, at).is_none() {
                continue;
            }
            // Water plants break, and leave the water they stood in.
            if let Some(state) = world.block_at(at)
                && matches!(
                    world.registry().block_id(state),
                    Some(BlockId::KELP | BlockId::SEAGRASS)
                )
            {
                pop_block(world, at, state);
            }
            if !drain(world, at) {
                continue;
            }
            emptied.push(at);
            if steps + 1 < REACH {
                next.push_back((at, steps + 1));
            }
        }
    }
    emptied
}
