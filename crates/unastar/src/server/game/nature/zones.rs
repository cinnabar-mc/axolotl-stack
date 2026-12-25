//! Allow, deny and border blocks: who may not run commands neither builds nor
//! breaks above a deny block, up to the top of the world or the next allow block,
//! and may again above that; and nowhere above or below a border block, whatever
//! else its column has.
//!
//! The rules are those the game itself tells players
//! (`howtoplay.permissionBlocks` in the vanilla language file), which speak of
//! players alone: explosions, pistons, liquids and mobs go on. Not measured on BDS
//! 1.26.51. An operator stands in for a player with the ability to build
//! anywhere, which the server does not know yet.

use bevy_ecs::prelude::{Entity, World};
use glam::IVec3;

use crate::entity::components::{GameMode, Player};
use crate::registry::block::BlockId;
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::server::game::types::BlockRegistryResource;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};
use crate::world::rules::GameRules;

/// Whether `player` may change the block at `pos` as far as allow, deny and border
/// blocks go. Looks down one column, once an action.
pub(crate) fn may_change(world: &World, player: Entity, pos: IVec3) -> bool {
    !denied(world, pos) || may(world, player, Ability::OperatorCommands)
}

/// Who is behind a change to a block that nobody makes by hand there: a projectile's
/// hit, a potion, a death, lightning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Doer {
    /// A dispenser, the weather.
    Nobody,
    /// A mob, also one that is gone by now.
    Mob,
    /// A player, `None` when it is not here any more.
    Player(Option<Entity>),
}

impl Doer {
    /// `actor`, which is in the world.
    pub(crate) fn of(world: &World, actor: Entity) -> Self {
        if world.get::<Player>(actor).is_some() {
            Self::Player(Some(actor))
        } else {
            Self::Mob
        }
    }
}

/// Whether `doer` may change the block at `pos` from afar: a player as if it broke
/// (`ability` [`Ability::Mine`]) or placed ([`Ability::Build`]) it there itself, in a
/// game mode that does so freely, a mob where `mobGriefing` lets it, whether it still
/// lives or not. A player that is gone changes nothing, because nobody can tell what
/// it might. For nobody only the path's own game rule counts, which its caller asks.
///
/// Every cell is asked for on its own: a deny block guards single columns.
pub(crate) fn may_change_afar(world: &World, doer: Doer, ability: Ability, pos: IVec3) -> bool {
    match doer {
        Doer::Nobody => true,
        Doer::Mob => mob_griefing(world),
        Doer::Player(None) => false,
        Doer::Player(Some(player)) => {
            matches!(
                world.get::<GameMode>(player),
                Some(GameMode::Survival | GameMode::Creative)
            ) && may(world, player, ability)
                && may_change(world, player, pos)
        }
    }
}

/// The `mobGriefing` rule.
pub(crate) fn mob_griefing(world: &World) -> bool {
    world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.mob_griefing)
}

/// Whether the column of `pos` has a border block, or the nearest allow or deny block
/// at or below `pos` denies. A deny block guards itself too.
fn denied(world: &World, pos: IVec3) -> bool {
    let (Some(chunks), Some(registry)) = (
        world.get_resource::<ChunkManager>(),
        world.get_resource::<BlockRegistryResource>(),
    ) else {
        return false;
    };
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    let Some(chunk) = chunks
        .get_by_coords(cx, cz)
        .and_then(|chunk| world.get::<ChunkData>(chunk))
    else {
        return false;
    };
    let default = |block: BlockId| registry.0.get(block.0).map(|entry| entry.default_state_id);
    let (allow, deny) = (default(BlockId::ALLOW), default(BlockId::DENY));
    let at = |y: i32| {
        let (x, y, z) = world_to_local_coords(pos.x, y, pos.z);
        chunk.inner.get_block(x, y, z)
    };
    let bounds = chunk.inner.block_bounds();
    if bounds
        .clone()
        .any(|y| registry.0.is(at(y), BlockId::BORDER_BLOCK))
    {
        return true;
    }
    (bounds.start..=pos.y)
        .rev()
        .map(|y| Some(at(y)))
        .find(|&state| state == allow || state == deny)
        .is_some_and(|state| state == deny)
}
