//! Building golems: a carved or lit pumpkin placed last on two snow blocks
//! makes a snow golem, on a T of four iron blocks an iron golem, on a copper
//! block a copper golem.
//!
//! The pumpkin is the head. The body leads away from it in any of the six
//! directions, and the iron golem's arms lie across the body along either
//! other axis, so a golem may be built upright, lying down or upside down.
//! The four corners beside an iron golem's head and feet must be air, not even
//! grass or water. The blocks go without drops, their break particles show; the
//! iron golem gets its `minecraft:from_player` event, so it never turns on
//! players.
//!
//! The golem comes below, above or beside its head, as low as the lowest block
//! of its body: the snow golem in the middle of the cell and a twentieth of a
//! block up, the iron golem on the cell's edge, a block along z where its arms
//! lie along x, along x where they lie along z, and both where they stand up.
//!
//! The copper golem stands where the pumpkin was, as oxidised as the copper
//! block (`minecraft:from_player_default` and its like), and the block becomes
//! a copper chest as old, facing as the pumpkin did. Waxed copper builds too;
//! neither the golem nor the chest is waxed then (Minecraft Wiki, for both
//! editions).
//!
//! All of that is measured on BDS 1.26.51 (`measured/mobs/golems.json`), for a
//! pumpkin that a player, a dispenser ([`pumpkin_dispensed`]) or `/setblock`
//! puts there. Whether one that a piston moves there or shears carve there
//! builds is not, and does not here.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::blocks::{break_particles, set_block, write_block};
use super::copper;
use super::types::BlockRegistryResource;
use crate::entity::mob::persistence::mark_exchanged;
use crate::entity::mob::{ActorReference, SpawnCause, spawn_mob_as};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;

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
    copper: [CopperStage; 4],
}

/// The copper blocks of one oxidation stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CopperStage {
    /// First and last state of the plain and the waxed block.
    blocks: [(u32, u32); 2],
    /// The default state of the copper chest.
    chest: u32,
    golem: &'static str,
}

/// The golem of each oxidation stage, youngest first.
const COPPER_GOLEMS: [&str; 4] = [
    "minecraft:copper_golem<minecraft:from_player_default>",
    "minecraft:copper_golem<minecraft:from_player_exposed>",
    "minecraft:copper_golem<minecraft:from_player_weathered>",
    "minecraft:copper_golem<minecraft:from_player_oxidized>",
];

impl GolemBlocks {
    fn resolve(registry: &BlockRegistry) -> Option<Self> {
        let states = |name: &str| {
            registry
                .get_by_name(name)
                .map(|entry| (entry.min_state_id, entry.max_state_id))
        };
        let mut block = registry.get_by_name("minecraft:copper_block")?.id;
        let mut chest = registry.get_by_name("minecraft:copper_chest")?.id;
        let range = |id: u32| {
            let entry = registry.get(id)?;
            Some((entry.min_state_id, entry.max_state_id))
        };
        let mut stages = [None; 4];
        for (stage, golem) in stages.iter_mut().zip(COPPER_GOLEMS) {
            *stage = Some(CopperStage {
                blocks: [range(block)?, range(copper::wax(block)?)?],
                chest: registry.get(chest)?.default_state_id,
                golem,
            });
            block = copper::older(block).unwrap_or(block);
            chest = copper::older(chest).unwrap_or(chest);
        }
        let [Some(a), Some(b), Some(c), Some(d)] = stages else {
            return None;
        };
        Some(Self {
            copper: [a, b, c, d],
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
    /// Where it comes.
    feet: DVec3,
    /// The copper block that becomes this chest.
    chest: Option<(IVec3, u32)>,
}

/// How high over the ground a built snow golem comes.
const SNOW_GOLEM_LIFT: f64 = 0.05;
const SNOW_GOLEM: &str = "minecraft:snow_golem";
const IRON_GOLEM: &str = "minecraft:iron_golem<minecraft:from_player>";

/// The golem whose head is the pumpkin at `head`, if its body stands.
fn built_at(blocks: &impl BlockSource, ids: &GolemBlocks, head: IVec3) -> Option<Built> {
    blocks
        .block_at(head)
        .filter(|&state| ids.is_head(state))
        .and_then(|_| body_of(blocks, ids, head))
}

/// The golem that a pumpkin at `head` would finish.
fn body_of(blocks: &impl BlockSource, ids: &GolemBlocks, head: IVec3) -> Option<Built> {
    let is = |pos: IVec3, range| {
        blocks
            .block_at(pos)
            .is_some_and(|state| holds(range, state))
    };
    for down in DIRECTIONS {
        let (chest, legs) = (head + down, head + down * 2);
        if is(chest, ids.snow) && is(legs, ids.snow) {
            let lowest = head.y.min(legs.y);
            return Some(Built {
                actor: SNOW_GOLEM,
                blocks: vec![head, chest, legs],
                feet: head.with_y(lowest).as_dvec3() + DVec3::new(0.5, SNOW_GOLEM_LIFT, 0.5),
                chest: None,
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
                let blocks = vec![head, chest, arms[0], arms[1], legs];
                let lowest = blocks.iter().map(|block| block.y).min().unwrap_or(head.y);
                // The edge that its arms do not lie along.
                let edge = (IVec3::ONE - arm).with_y(0);
                return Some(Built {
                    actor: IRON_GOLEM,
                    feet: (head.with_y(lowest) + edge).as_dvec3(),
                    blocks,
                    chest: None,
                });
            }
        }
    }
    DIRECTIONS.into_iter().find_map(|down| {
        let body = head + down;
        let stage = ids
            .copper
            .iter()
            .find(|stage| stage.blocks.iter().any(|&range| is(body, range)))?;
        Some(Built {
            actor: stage.golem,
            blocks: vec![head],
            feet: head.as_dvec3() + DVec3::new(0.5, 0.0, 0.5),
            chest: Some((body, stage.chest)),
        })
    })
}

/// A player or `/setblock` placed a block at `pos`: when it completes a golem,
/// its blocks become the golem.
pub(crate) fn block_placed(world: &mut World, pos: IVec3) {
    let Some(ids) = GolemBlocks::of(world) else {
        return;
    };
    let Some(built) = built_at(&*world, &ids, pos) else {
        return;
    };
    let reference: ActorReference = match built.actor.parse() {
        Ok(reference) => reference,
        Err(error) => {
            tracing::error!(%error, "a golem's actor reference does not parse");
            return;
        }
    };
    let facing = facing(world, pos);
    // The copper golem looks where its pumpkin did, the others south.
    let yaw = match (&built.chest, &facing) {
        (Some(_), Some(StateValue::Str("north"))) => 180.0,
        (Some(_), Some(StateValue::Str("east"))) => -90.0,
        (Some(_), Some(StateValue::Str("west"))) => 90.0,
        _ => 0.0,
    };
    // The golem comes first: if it cannot, its blocks stay.
    match spawn_mob_as(world, &reference, built.feet, yaw, SpawnCause::Spawned) {
        Ok(golem) => mark_exchanged(world, golem),
        Err(error) => {
            tracing::warn!(%error, actor = built.actor, "a built golem could not spawn");
            return;
        }
    }
    clear_away(world, &built.blocks);
    if let Some((at, chest)) = built.chest {
        let turned = facing.and_then(|facing| {
            world
                .registry()
                .get_by_runtime_id(chest)?
                .with_state_value(chest, FACING, facing)
        });
        set_block(world, at, turned.unwrap_or(chest), false);
        super::containers::placed(world, at, None);
    }
}

/// A dispenser fires a carved pumpkin into the air at `pos`: where it finishes a
/// golem it does so and is used up.
pub(super) fn pumpkin_dispensed(world: &mut World, pos: IVec3) -> bool {
    let Some(ids) = GolemBlocks::of(world) else {
        return false;
    };
    if world.block_at(pos) != Some(ids.air) || body_of(&*world, &ids, pos).is_none() {
        return false;
    }
    let Some(pumpkin) = world
        .registry()
        .default_state_id_by_name("minecraft:carved_pumpkin")
    else {
        return false;
    };
    set_block(world, pos, pumpkin, false);
    block_placed(world, pos);
    true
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

const FACING: &str = "minecraft:cardinal_direction";

/// The way the block at `pos` faces.
fn facing(world: &World, pos: IVec3) -> Option<StateValue> {
    let state = world.block_at(pos)?;
    world
        .registry()
        .get_by_runtime_id(state)?
        .state_value(state, FACING)
}

#[cfg(test)]
mod tests;
