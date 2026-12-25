//! Farmland and dirt paths that turn back to dirt: under a solid block, and
//! farmland under who falls on it.
//!
//! BDS 1.26.51 (`block_updates/support.json`): both are dirt at the first change
//! beside them once a stone lies on them. That a fall tramples farmland, and
//! whose, is Java Edition's rule, not measured on BDS.

use bevy_ecs::prelude::{Entity, World};
use glam::{DVec3, IVec3};
use rand::Rng;

use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, PhysicsBody, Player};
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId};
use crate::server::game::blocks::set_block;
use crate::world::rules::GameRules;

/// A fall of this many blocks never tramples; each block more adds its share to
/// the chance.
const SAFE_FALL: f64 = 0.5;
/// Bodies of no more than this volume are too light.
const LIGHT: f64 = 0.512;

fn dirt(blocks: &impl BlockSource) -> Option<u32> {
    blocks
        .registry()
        .get(BlockId::DIRT.0)
        .map(|dirt| dirt.default_state_id)
}

/// The dirt that the farmland or path `entry` at `pos` becomes at a change
/// beside it, if a solid block lies on it.
pub(crate) fn covered(blocks: &impl BlockSource, pos: IVec3, entry: &BlockEntry) -> Option<u32> {
    if !matches!(entry.block_id(), BlockId::FARMLAND | BlockId::GRASS_PATH) {
        return None;
    }
    let above = blocks.block_at(pos + IVec3::Y)?;
    blocks
        .registry()
        .get_by_runtime_id(above)
        .is_some_and(|above| above.data.solid && above.data.blocks_motion)
        .then(|| dirt(blocks))
        .flatten()
}

/// `actor` landed with its feet at `feet` after falling `fallen` blocks.
pub(crate) fn land(world: &mut World, actor: Entity, feet: DVec3, fallen: f64) {
    if fallen <= SAFE_FALL || !feet.is_finite() {
        return;
    }
    let pos = (feet - DVec3::Y * 0.01).floor().as_ivec3();
    let farmland = world
        .block_at(pos)
        .is_some_and(|state| world.registry().is(state, BlockId::FARMLAND));
    if !farmland || !tramples(world, actor) {
        return;
    }
    let roll = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .r#gen::<f64>();
    if roll < fallen - SAFE_FALL
        && let Some(dirt) = dirt(&*world)
    {
        set_block(world, pos, dirt, false);
    }
}

fn tramples(world: &World, actor: Entity) -> bool {
    if world.get::<Player>(actor).is_some() {
        return world
            .get::<GameMode>(actor)
            .is_none_or(|mode| *mode != GameMode::Spectator);
    }
    world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.mob_griefing)
        && world
            .get::<PhysicsBody>(actor)
            .is_some_and(|body| body.width * body.width * body.height > LIGHT)
}
