//! A projectile that flies into a chorus flower breaks it, and the flower drops
//! (public reference: both editions; which projectiles do it on BDS is not
//! measured, so all do).

use bevy_ecs::prelude::*;
use glam::DVec3;

use crate::entity::components::{GameMode, Player};
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::server::game::blocks::destroy_block;
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::world::rules::GameRules;

/// How far along its flight the block it hit is looked for.
const INTO_BLOCK: f64 = 1.0e-3;

/// A projectile of `owner` that flew from `origin` hit a block at `at`. Whether
/// that was a flower and broke.
pub(super) fn break_flower(
    world: &mut World,
    owner: Option<Entity>,
    origin: DVec3,
    at: DVec3,
) -> bool {
    let cell = (at + (at - origin).normalize_or_zero() * INTO_BLOCK)
        .floor()
        .as_ivec3();
    let is_flower = world
        .block_at(cell)
        .and_then(|state| world.registry().get_by_runtime_id(state))
        .is_some_and(|block| block.block_id() == BlockId::CHORUS_FLOWER);
    let breaks = is_flower && may_break(world, owner);
    if breaks {
        destroy_block(world, cell);
    }
    breaks
}

/// Whether what `owner` shot may break blocks: a player's as the player may, a
/// mob's while `mobGriefing` is on.
fn may_break(world: &World, owner: Option<Entity>) -> bool {
    match owner.filter(|&owner| world.get::<Player>(owner).is_some()) {
        Some(player) => {
            may(world, player, Ability::Mine)
                && world
                    .get::<GameMode>(player)
                    .is_some_and(|mode| matches!(mode, GameMode::Survival | GameMode::Creative))
        }
        None => {
            owner.is_none()
                || world
                    .get_resource::<GameRules>()
                    .is_none_or(|rules| rules.mob_griefing)
        }
    }
}
