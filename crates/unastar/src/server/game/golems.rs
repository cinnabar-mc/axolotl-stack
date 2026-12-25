//! Building golems: a carved or lit pumpkin placed last on two snow blocks
//! makes a snow golem, on a T of four iron blocks an iron golem.
//!
//! The pumpkin is the head. The body leads away from it in any of the six
//! directions, and the iron golem's arms lie across the body along either
//! other axis, so a golem may be built upright, lying down or upside down.
//! The four corners beside an iron golem's head and feet must be air. The
//! blocks go without drops, their break particles show, and the golem stands
//! at the end of the body; the iron golem gets its `minecraft:from_player`
//! event, so it never turns on players.
//!
//! No block states the pattern in the packs and BDS was not asked: the
//! orientations, the empty corners and the place the golem appears are Java
//! Edition's (see the parity rows of the two pumpkins).
//!
//! Only a pumpkin a player places builds. One that reaches a finished body
//! another way does not: set by `/setblock`, moved by a piston, or carved
//! there with shears. Whether BDS builds then is not measured. Dispensers do
//! not dispense yet.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::blocks::{break_particles, write_block};
use super::types::BlockRegistryResource;
use crate::entity::mob::persistence::mark_exchanged;
use crate::entity::mob::{ActorReference, SpawnCause, spawn_mob_as};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;

/// The directions a body may lead away from its head.
pub(super) const DIRECTIONS: [IVec3; 6] = [
    IVec3::NEG_Y,
    IVec3::Y,
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// The block states golems are built of, resolved once ([`Self::of`] caches
/// them in the world).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
struct GolemBlocks {
    air: u32,
    /// First and last state of each head block.
    heads: [(u32, u32); 2],
    snow: (u32, u32),
    iron: (u32, u32),
}

impl GolemBlocks {
    fn resolve(registry: &BlockRegistry) -> Option<Self> {
        let states = |name: &str| {
            registry
                .get_by_name(name)
                .map(|entry| (entry.min_state_id, entry.max_state_id))
        };
        Some(Self {
            air: registry.default_state_id_by_name("minecraft:air")?,
            heads: [
                states("minecraft:carved_pumpkin")?,
                states("minecraft:lit_pumpkin")?,
            ],
            snow: states("minecraft:snow")?,
            iron: states("minecraft:iron_block")?,
        })
    }

    fn of(world: &mut World) -> Option<Self> {
        if let Some(blocks) = world.get_resource::<Self>() {
            return Some(*blocks);
        }
        let blocks = Self::resolve(&world.get_resource::<BlockRegistryResource>()?.0)?;
        world.insert_resource(blocks);
        Some(blocks)
    }

    fn is_head(&self, state: u32) -> bool {
        self.heads.iter().any(|range| holds(*range, state))
    }
}

fn holds((first, last): (u32, u32), state: u32) -> bool {
    (first..=last).contains(&state)
}

/// A golem's blocks, head first and the end of its body last.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Built {
    actor: &'static str,
    blocks: Vec<IVec3>,
}

const SNOW_GOLEM: &str = "minecraft:snow_golem";
const IRON_GOLEM: &str = "minecraft:iron_golem<minecraft:from_player>";

/// The golem whose head is the pumpkin at `head`, if its body stands.
fn built_at(blocks: &impl BlockSource, ids: &GolemBlocks, head: IVec3) -> Option<Built> {
    let is = |pos: IVec3, range| {
        blocks
            .block_at(pos)
            .is_some_and(|state| holds(range, state))
    };
    if !blocks
        .block_at(head)
        .is_some_and(|state| ids.is_head(state))
    {
        return None;
    }
    for down in DIRECTIONS {
        let (chest, legs) = (head + down, head + down * 2);
        if is(chest, ids.snow) && is(legs, ids.snow) {
            return Some(Built {
                actor: SNOW_GOLEM,
                blocks: vec![head, chest, legs],
            });
        }
        if !(is(chest, ids.iron) && is(legs, ids.iron)) {
            continue;
        }
        let across = [IVec3::X, IVec3::Y, IVec3::Z]
            .into_iter()
            .filter(|axis| axis.dot(down) == 0);
        for arm in across {
            let arms = [chest + arm, chest - arm];
            let corners = [head + arm, head - arm, legs + arm, legs - arm];
            if arms.iter().all(|&pos| is(pos, ids.iron))
                && corners.iter().all(|&pos| is(pos, (ids.air, ids.air)))
            {
                return Some(Built {
                    actor: IRON_GOLEM,
                    blocks: vec![head, chest, arms[0], arms[1], legs],
                });
            }
        }
    }
    None
}

/// A player placed a block at `pos`: when it completes a golem, its blocks
/// become the golem.
pub(super) fn block_placed(world: &mut World, pos: IVec3) {
    let Some(ids) = GolemBlocks::of(world) else {
        return;
    };
    let Some(built) = built_at(&*world, &ids, pos) else {
        return;
    };
    let legs = built.blocks[built.blocks.len() - 1];
    let feet = legs.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    let reference: ActorReference = match built.actor.parse() {
        Ok(reference) => reference,
        Err(error) => {
            tracing::error!(%error, "a golem's actor reference does not parse");
            return;
        }
    };
    // The golem comes first: if it cannot, its blocks stay.
    match spawn_mob_as(world, &reference, feet, 0.0, SpawnCause::Spawned) {
        Ok(golem) => mark_exchanged(world, golem),
        Err(error) => {
            tracing::warn!(%error, actor = built.actor, "a built golem could not spawn");
            return;
        }
    }
    clear_away(world, &built.blocks);
}

/// The blocks a mob was built of go without drops, their particles showing.
pub(super) fn clear_away(world: &mut World, blocks: &[IVec3]) {
    let air = *crate::world::chunk::blocks::AIR;
    for &block in blocks {
        if let Some(state) = world.block_at(block) {
            break_particles(world, block, state);
        }
        write_block(world, block, air, false);
    }
    for &block in blocks {
        super::block_update::world_changed(world, block, false);
    }
}

#[cfg(test)]
mod tests;
