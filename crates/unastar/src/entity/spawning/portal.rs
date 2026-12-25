//! Zombified piglins that come out of Nether portals.
//!
//! The portals call [`emerge`] at the random ticks of their blocks
//! (`dimension::portal::random_tick`). The odds, the place and that it is the
//! Overworld alone are Java Edition's; BDS 1.26.51 was not asked (Q18 lists it as open).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

use crate::dimension::Dimension;
use crate::entity::EntityRandom;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::world::rules::{Difficulty, GameRules};

/// One random tick in this many brings one, times 1 on easy, 2 on normal and 3
/// on hard.
const ONE_IN: u32 = 2000;

/// The portal block at `portal` has a random tick: now and then a zombified
/// piglin stands in the bottom of that portal. `None` when none came.
pub fn emerge(world: &mut World, portal: IVec3) -> Option<Entity> {
    if Dimension::of(world) != Dimension::Overworld
        || !world.resource::<GameRules>().do_mob_spawning
    {
        return None;
    }
    let odds = world.resource::<Difficulty>().wire();
    let roll = world.resource_mut::<EntityRandom>().0.gen_range(0..ONE_IN);
    if roll >= odds {
        return None;
    }
    // A portal is at most 21 blocks high.
    let bottom = (1..=21)
        .map(|down| portal - IVec3::Y * down)
        .find(|below| {
            world
                .block_at(*below)
                .is_none_or(|state| !world.registry().is(state, BlockId::PORTAL))
        })?;
    let feet = (bottom + IVec3::Y).as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    spawn_mob(
        world,
        "minecraft:zombie_pigman",
        feet,
        0.0,
        SpawnCause::Spawned,
    )
    .inspect_err(|error| tracing::warn!(%error, "no zombified piglin came through the portal"))
    .ok()
}
