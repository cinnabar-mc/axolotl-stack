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
use glam::{DVec3, IVec3};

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
    if has_border(world, pos.x, pos.z) {
        return true;
    }
    let default = |block: BlockId| registry.0.get(block.0).map(|entry| entry.default_state_id);
    let (allow, deny) = (default(BlockId::ALLOW), default(BlockId::DENY));
    let at = |y: i32| {
        let (x, y, z) = world_to_local_coords(pos.x, y, pos.z);
        chunk.inner.get_block(x, y, z)
    };
    (chunk.inner.block_bounds().start..=pos.y)
        .rev()
        .map(|y| Some(at(y)))
        .find(|&state| state == allow || state == deny)
        .is_some_and(|state| state == deny)
}

/// Whether border blocks let a player in `mode` through: an operator in creative mode, as
/// BDS does, and a spectator, whom no block stops. `operator` says whether it may run
/// commands ([`Ability::OperatorCommands`]).
pub(crate) fn passes_borders(mode: GameMode, operator: impl FnOnce() -> bool) -> bool {
    match mode {
        GameMode::Spectator => true,
        GameMode::Creative => operator(),
        _ => false,
    }
}

/// Whether border blocks let `actor` through ([`passes_borders`]); no mob, as far as
/// something else than its own flight puts it somewhere.
pub(crate) fn crosses_borders(world: &World, actor: Entity) -> bool {
    world.get::<Player>(actor).is_some()
        && world.get::<GameMode>(actor).is_some_and(|mode| {
            passes_borders(*mode, || may(world, actor, Ability::OperatorCommands))
        })
}

/// Whether the server may not put `player`, which is at `from`, at `to`: a border block
/// is between, or there, and it holds the player.
pub(crate) fn walled_off(world: &World, player: Entity, from: DVec3, to: DVec3) -> bool {
    let column = |at: DVec3| (at.x.floor() as i32, at.z.floor() as i32);
    border_between(world, column(from), column(to)) && !crosses_borders(world, player)
}

/// Whether a border block stands anywhere in the column at `x`, `z`; no when it is not
/// loaded.
pub(crate) fn has_border(world: &World, x: i32, z: i32) -> bool {
    let (cx, cz) = world_to_chunk_coords(x, z);
    world
        .get_resource::<ChunkManager>()
        .and_then(|chunks| chunks.get_by_coords(cx, cz))
        .and_then(|chunk| world.get::<ChunkData>(chunk)?.inner.borders())
        .is_some_and(|columns| columns[(z & 15) as usize] & (1 << (x & 15)) != 0)
}

/// Whether a border block stands in a column that the straight way from the middle of
/// the column `from` (x, z) to that of `to` touches, `to` included and `from` not.
/// Between two columns that meet at a corner both beside it count.
pub(crate) fn border_between(world: &World, from: (i32, i32), to: (i32, i32)) -> bool {
    let (dx, dz) = ((to.0 - from.0).abs(), (to.1 - from.1).abs());
    let (sx, sz) = ((to.0 - from.0).signum(), (to.1 - from.1).signum());
    let (mut x, mut z) = from;
    let (mut ix, mut iz) = (0, 0);
    while ix < dx || iz < dz {
        let side = (1 + 2 * ix) * dz - (1 + 2 * iz) * dx;
        if side == 0 && (has_border(world, x + sx, z) || has_border(world, x, z + sz)) {
            return true;
        }
        if side <= 0 {
            (x, ix) = (x + sx, ix + 1);
        }
        if side >= 0 {
            (z, iz) = (z + sz, iz + 1);
        }
        if has_border(world, x, z) {
            return true;
        }
    }
    false
}
