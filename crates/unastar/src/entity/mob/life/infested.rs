//! Infested blocks changing under silverfish: a silverfish merging into a
//! host block, a silverfish waking the ones hidden around it (the goals
//! are `mob::ai::silverfish`) and one that is broken. Measured on BDS
//! 1.26.51 (`sweep.py silverfish`, `sweep.py scenarios --family
//! infested_break` and the tables `infested_release.json` and
//! `block_updates/tile_drops.json` of `unastar-data/data/measured`):
//!
//! - A merge sends the mob's `SilverfishMergeAnim` actor event, turns the
//!   block into its infested form (`UpdateBlock`, no particles) and removes
//!   the mob without a death.
//! - A woken block with mobGriefing on shows its destroy particles (level
//!   event 2001 at the block centre, the infested block's network id),
//!   becomes air and lets out a silverfish (the measured released actor) at
//!   the block's corner, pushed out of it ([`released_at`]); with doTileDrops
//!   off the blocks break and none comes out. With mobGriefing off it turns
//!   back into its host block.
//! - A survival player's break, an explosion and a command's `destroy` let one
//!   out at the same place in the tick the block goes, unhurt by the explosion,
//!   but not with Silk Touch, with doTileDrops off or on peaceful
//!   ([`broken`]). A creative break and a plain `/setblock` let none out.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::EnumsActorEvent;
use unastar_rules::ids::Enchantment;

use crate::entity::mob::ai::silverfish::SilverfishWork;
use crate::entity::mob::components::{InfestedBlocks, MergeWithStoneGoal, WakeUpFriendsGoal};
use crate::entity::mob::constants::{LEVEL_EVENT_PARTICLES_DESTROY_BLOCK, SILVERFISH_RELEASE_PUSH};
use crate::entity::mob::interaction::interact::broadcast_actor_event;
use crate::entity::mob::net::sound::level_event;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::systems::BlockSource;
use crate::item::ItemStack;
use crate::server::game::blocks::set_block;
use crate::server::game::tile_drops;
use crate::world::chunk::blocks;
use crate::world::rules::{Difficulty, GameRules};

/// Do what a silverfish goal asked for this tick.
pub fn finish(world: &mut World, mob: Entity, work: SilverfishWork) {
    match work {
        SilverfishWork::Merge(pos) => merge(world, mob, pos),
        SilverfishWork::Wake(woken) => wake(world, mob, &woken),
    }
}

fn merge(world: &mut World, mob: Entity, pos: IVec3) {
    let Some(infested) = world
        .get::<MergeWithStoneGoal>(mob)
        .zip(world.block_at(pos))
        .and_then(|(goal, state)| goal.blocks.infested_state(state))
    else {
        return;
    };
    broadcast_actor_event(world, mob, EnumsActorEvent::SilverfishMergeAnim, 0);
    set_block(world, pos, infested, false);
    world.despawn(mob);
}

fn wake(world: &mut World, mob: Entity, woken: &[IVec3]) {
    let Some(table) = world
        .get::<WakeUpFriendsGoal>(mob)
        .map(|goal| goal.blocks.clone())
    else {
        return;
    };
    let griefing = world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.mob_griefing);
    for &pos in woken {
        let Some(state) = world
            .block_at(pos)
            .filter(|&state| table.is_infested(state))
        else {
            continue;
        };
        if !griefing {
            if let Some(host) = table.host_state(state) {
                set_block(world, pos, host, false);
            }
            continue;
        }
        let network_id = crate::server::game::types::block_network_ids(world).to_wire(state);
        level_event(
            world,
            pos.as_dvec3() + DVec3::splat(0.5),
            LEVEL_EVENT_PARTICLES_DESTROY_BLOCK,
            network_id as i32,
        );
        set_block(world, pos, *blocks::AIR, false);
        if tile_drops(world) {
            release(world, &table, pos);
        }
    }
}

/// A survival player broke the block `broken` at `pos` with `tool`, or an
/// explosion or a command's `destroy` did with none: an infested block lets
/// its silverfish out. BDS 1.26.51 lets none out of a break with Silk Touch,
/// with doTileDrops off or on peaceful
/// (`unastar-data/data/measured/infested/`).
pub fn broken(world: &mut World, pos: IVec3, broken: u32, tool: Option<&ItemStack>) {
    let table = match InfestedBlocks::vanilla() {
        Ok(table) => table,
        Err(error) => {
            tracing::warn!(%error, "no infested block table, so no silverfish comes out");
            return;
        }
    };
    let silk_touch = tool.is_some_and(|tool| tool.enchantment_level(Enchantment::SilkTouch) > 0);
    let peaceful = world.get_resource::<Difficulty>() == Some(&Difficulty::Peaceful);
    if table.is_infested(broken) && !silk_touch && !peaceful && tile_drops(world) {
        release(world, &table, pos);
    }
}

/// Where a silverfish let out of the block at `pos` stands: it starts on the
/// block's lowest corner while the block is still there and is pushed out of it
/// by its half width along x or z, whichever overlap is smaller in single
/// precision, x when they are equal (BDS 1.26.51, `infested_release.json`: all
/// 45 a command let out).
pub fn released_at(pos: IVec3) -> DVec3 {
    let overlap = |edge: i32| {
        let edge = edge as f32;
        edge + SILVERFISH_RELEASE_PUSH - edge
    };
    let out = if overlap(pos.z) < overlap(pos.x) {
        DVec3::Z
    } else {
        DVec3::X
    };
    pos.as_dvec3() - out * f64::from(SILVERFISH_RELEASE_PUSH)
}

/// Let the silverfish out of the infested block that broke at `pos`.
pub fn release(world: &mut World, table: &InfestedBlocks, pos: IVec3) {
    let feet = released_at(pos);
    if let Err(error) = spawn_mob(world, table.released(), feet, 0.0, SpawnCause::Spawned) {
        tracing::warn!(%error, "an infested block's silverfish could not spawn");
    }
}
