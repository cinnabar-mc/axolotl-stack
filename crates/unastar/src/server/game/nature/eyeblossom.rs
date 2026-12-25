//! Eyeblossoms are open at night and closed by day. One that turns takes the
//! others around it along, the nearer the sooner.
//!
//! Not measured on BDS 1.26.51: the night, the box and the delays are Java
//! Edition's; the sounds are those the vanilla resource pack names.

use bevy_ecs::prelude::World;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::block;
use crate::entity::EntityRandom;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::server::game::blocks::set_block;
use crate::server::game::blocks::together::tell;
use crate::server::game::creaking_heart::is_night;
use crate::server::game::scheduled::{is_scheduled, schedule};

/// How far a turning flower is seen, sideways and up or down.
const SIDE: i32 = 3;
const HEIGHT: i32 = 2;
/// Ticks until one a block away follows, at least and at most.
const FOLLOWS: (f64, f64) = (5.0, 10.0);

pub(super) fn random_tick(world: &mut World, pos: IVec3) {
    turn(world, pos, true);
}

pub(super) fn check(world: &mut World, pos: IVec3) {
    turn(world, pos, false);
}

/// The flower at `pos` opens or closes if it is time; `first`: by itself, which
/// sounds longer.
fn turn(world: &mut World, pos: IVec3, first: bool) {
    let night = is_night(world);
    let (from, into, sound) = match (block(world, pos), night) {
        (Some(BlockId::CLOSED_EYEBLOSSOM), true) => {
            (BlockId::CLOSED_EYEBLOSSOM, BlockId::OPEN_EYEBLOSSOM, "open")
        }
        (Some(BlockId::OPEN_EYEBLOSSOM), false) => (
            BlockId::OPEN_EYEBLOSSOM,
            BlockId::CLOSED_EYEBLOSSOM,
            "close",
        ),
        _ => return,
    };
    let Some(state) = world.registry().get(into.0).map(|e| e.default_state_id) else {
        return;
    };
    set_block(world, pos, state, false);
    tell(world);
    let long = if first { "_long" } else { "" };
    play_level_sound(
        world,
        None,
        pos.as_dvec3() + DVec3::splat(0.5),
        &format!("block.eyeblossom.{sound}{long}"),
        -1,
    );
    for x in -SIDE..=SIDE {
        for y in -HEIGHT..=HEIGHT {
            for z in -SIDE..=SIDE {
                let offset = IVec3::new(x, y, z);
                let at = pos + offset;
                if block(world, at) != Some(from) || is_scheduled(world, at) {
                    continue;
                }
                let far = offset.as_dvec3().length();
                let ticks = world
                    .get_resource_or_init::<EntityRandom>()
                    .0
                    .gen_range(FOLLOWS.0 * far..=FOLLOWS.1 * far);
                schedule(world, at, (ticks as u64).max(1));
            }
        }
    }
}
