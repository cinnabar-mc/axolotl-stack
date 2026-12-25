//! Sculk catalysts: a death within 8 blocks makes the nearest one bloom, and
//! it spreads the experience of the dead as sculk ([`super::spread`]).
//!
//! The experience goes into the catalyst whole and none is dropped. Range,
//! bloom and that a death needs no player are the Minecraft Wiki's for both
//! editions, not measured.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::{Block, Sculk, SculkKind, spread};
use crate::registry::block::StateValue;
use crate::server::game::vibration::{self, Vibrations};

const BLOOM: &str = "bloom";
const BLOOM_TICKS: u64 = 8;
const REACH: i32 = 8;

/// The catalyst that takes the experience of somebody who dies at `at`.
pub(crate) fn near(world: &World, at: DVec3) -> Option<IVec3> {
    let catalysts =
        world
            .get_resource::<Vibrations>()?
            .blocks_near(at, REACH, SculkKind::Catalyst);
    catalysts.first().copied()
}

/// The catalyst at `pos` blooms and spreads `experience` from where the dead
/// stood.
pub(crate) fn feed(world: &mut World, pos: IVec3, at: DVec3, experience: u32) {
    let Some(block) = Block::at(world, pos) else {
        return;
    };
    let now = vibration::now(world);
    let from = (at + DVec3::Y * 0.5).floor().as_ivec3();
    let mut sculk = world.resource_mut::<Sculk>();
    spread::charge(
        sculk.charges.entry(pos.to_array()).or_default(),
        from,
        experience,
    );
    sculk.schedule(pos, now + BLOOM_TICKS);
    block.set(world, pos, BLOOM, StateValue::Byte(1));
    let top = vibration::centre(pos) + DVec3::Y * 0.65;
    let sound = "block.sculk_catalyst.bloom";
    crate::entity::mob::net::sound::play_level_sound(world, None, top, sound, -1);
    crate::entity::mob::net::sound::particle(world, top, "minecraft:sculk_soul_particle");
}

/// Its bloom is over.
pub(super) fn fade(world: &mut World, pos: IVec3, block: &Block) {
    if block.bit(BLOOM) {
        block.set(world, pos, BLOOM, StateValue::Byte(0));
    }
}
