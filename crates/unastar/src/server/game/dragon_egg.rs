//! The dragon egg teleports when a player uses it or begins to break it.
//!
//! What BDS does is not measured: the reach and the number of tries are Java
//! Edition's, and the fields of the particle event are those public Bedrock
//! servers send with it. In creative it breaks like any other block, as in Java.
//! It falls like sand (`server::game::falling`), also where it lands.

use bevy_ecs::prelude::*;
use glam::IVec3;
use rand::Rng;

use super::blocks::{block_at, set_block};
use crate::entity::EntityRandom;
use crate::entity::mob::net::sound::level_event;
use crate::entity::systems::BlockSource;
use crate::world::chunk::blocks;

const DRAGON_EGG: &str = "minecraft:dragon_egg";
/// How far it goes at most, in blocks on each axis.
const REACH: IVec3 = IVec3::new(15, 7, 15);
/// Random cells it looks at for air.
const TRIES: usize = 1000;
/// `ParticlesDragonEgg` (Mojang's published level events): the trail to where
/// the egg went.
const PARTICLES_DRAGON_EGG: i32 = 2010;

/// `player`'s click or hit on the block at `pos`: whether it was an egg that
/// teleported.
pub(super) fn touched(world: &mut World, pos: IVec3) -> bool {
    let is_egg = |world: &World, state: u32| {
        world
            .registry()
            .get_by_runtime_id(state)
            .is_some_and(|block| block.string_id == DRAGON_EGG)
    };
    let Some(egg) = block_at(world, pos.into()).filter(|&state| is_egg(world, state)) else {
        return false;
    };
    for _ in 0..TRIES {
        let step = {
            let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
            // The difference of two draws: near cells are likelier.
            let mut axis = |reach: i32| rng.gen_range(0..=reach) - rng.gen_range(0..=reach);
            IVec3::new(axis(REACH.x), axis(REACH.y), axis(REACH.z))
        };
        let to = pos + step;
        if block_at(world, to.into()) != Some(*blocks::AIR) {
            continue;
        }
        set_block(world, pos, *blocks::AIR, false);
        set_block(world, to, egg, false);
        level_event(world, pos.as_dvec3(), PARTICLES_DRAGON_EGG, trail(step));
        return true;
    }
    false
}

/// The way of the egg as the particle event has it: a byte per axis (z, y, x from
/// the lowest) and a bit each for the way down the axis.
fn trail(step: IVec3) -> i32 {
    let size = step.abs();
    let sign = |way: i32, bit: i32| i32::from(way < 0) << bit;
    size.z | (size.y << 8) | (size.x << 16) | sign(step.x, 24) | sign(step.y, 25) | sign(step.z, 26)
}

#[cfg(test)]
mod tests;
