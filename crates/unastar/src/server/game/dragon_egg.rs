//! The dragon egg: a click or a survival player's hit makes it teleport.
//!
//! It goes to a random air block up to 15 blocks away across and 7 up (nearer ones
//! are likelier), and falls from there if nothing holds it. A hit in creative
//! breaks it instead. As on BDS 1.26.51 in 241 moves
//! (`docs/research/dimensions-bds-1.26.51.md`, Q21): never down, and more than
//! half of them on the same level. That a place is drawn again until it is air, up
//! to [`TRIES`] times, is Java Edition's.

use bevy_ecs::prelude::*;
use glam::IVec3;
use rand::Rng;

use super::blocks::{block_at, set_block};
use super::nature::zones::may_change;
use super::types::BlockRegistryResource;
use crate::entity::EntityRandom;
use crate::entity::components::GameMode;
use crate::entity::mob::net::sound::level_event;
use crate::registry::block::BlockId;
use crate::world::chunk::blocks::AIR;

/// Places it tries.
const TRIES: u32 = 1000;
/// Places in guarded columns it draws before it stays (ours: each is a look down a
/// whole column).
const GUARDED_TRIES: u32 = 64;
/// How far it goes: less than this across, and up.
const ACROSS: i32 = 16;
const UP: i32 = 8;
/// `LevelEvent` of its particles, with how far it went as [`trail`] packs it.
const TELEPORT_LEVEL_EVENT: i32 = 2010;

fn egg_at(world: &World, pos: IVec3) -> Option<u32> {
    let state = block_at(world, (pos.x, pos.y, pos.z))?;
    let registry = world.get_resource::<BlockRegistryResource>()?;
    (registry.0.block_id(state) == Some(BlockId::DRAGON_EGG)).then_some(state)
}

pub(super) fn is_egg(world: &World, pos: IVec3) -> bool {
    egg_at(world, pos).is_some()
}

/// `player` clicks the block at `pos`: `None` when it is no egg.
pub(super) fn used(world: &mut World, player: Entity, pos: IVec3) -> Option<bool> {
    let egg = egg_at(world, pos)?;
    Some(teleport(world, player, pos, egg))
}

/// `player` hits the block at `pos`; whether an egg went away.
pub(super) fn punched(world: &mut World, player: Entity, pos: IVec3) -> bool {
    if world.get::<GameMode>(player) == Some(&GameMode::Creative) {
        return false;
    }
    egg_at(world, pos).is_some_and(|egg| teleport(world, player, pos, egg))
}

/// Move the `egg` at `from`, which `player` touched; whether it found a place. It goes
/// into no column where the player may not build.
fn teleport(world: &mut World, player: Entity, from: IVec3, egg: u32) -> bool {
    let mut guarded = 0;
    let to = (0..TRIES).find_map(|_| {
        if guarded == GUARDED_TRIES {
            return None;
        }
        let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
        let mut far = |most: i32| rng.gen_range(0..most) - rng.gen_range(0..most);
        let to = from + IVec3::new(far(ACROSS), far(UP).max(0), far(ACROSS));
        if block_at(world, (to.x, to.y, to.z)) != Some(*AIR) {
            return None;
        }
        let free = may_change(world, player, to);
        guarded += u32::from(!free);
        free.then_some(to)
    });
    let Some(to) = to else {
        return false;
    };
    level_event(
        world,
        from.as_dvec3(),
        TELEPORT_LEVEL_EVENT,
        trail(from - to),
    );
    super::blocks::together::together(world, |world| {
        set_block(world, from, *AIR, false);
        set_block(world, to, egg, false);
    });
    true
}

/// How far the egg went, as the level event carries it: a byte for each of x, y
/// and z, and above them a bit for each that is negative.
fn trail(gone: IVec3) -> i32 {
    let size = gone.abs().min(IVec3::splat(255));
    let sign = |axis: i32, bit: u32| i32::from(axis < 0) << bit;
    sign(gone.x, 24) | sign(gone.y, 25) | sign(gone.z, 26) | (size.x << 16) | (size.y << 8) | size.z
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trail_carries_each_axis_and_its_sign() {
        assert_eq!(trail(IVec3::new(3, -2, 5)), (1 << 25) | 0x03_02_05);
        assert_eq!(trail(IVec3::new(-15, 7, -15)), (5 << 24) | 0x0f_07_0f);
    }
}
