//! Taking a box of the world into a structure, and putting one back.

use std::collections::{BTreeMap, HashMap};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::{Rng, SeedableRng};
use zuri_nbt::{NBTTag, tag};

use super::build::Animation;
use super::template::{StructureTemplate, VOID};
use super::turn::Turn;
use crate::entity::EntityRandom;
use crate::entity::components::{DroppedItem, FallingBlock, Position};
use crate::entity::mob::MobKind;
use crate::entity::mob::leash::knot::LeashKnot;
use crate::entity::mob::persistence::{copy_record, spawn_copy};
use crate::entity::mob::state::Dead;
use crate::entity::painting::Painting;
use crate::entity::xp_orb::XpOrb;
use crate::registry::BlockRegistry;
use crate::server::game::block_actors::{self, byte};
use crate::server::game::block_update::world_changed;
use crate::server::game::blocks::{block_at, layer_at, queue_update, store_layer};
use crate::server::game::containers::settle_furnaces;
use crate::server::game::liquids::holds_water;
use crate::world::chunk::blocks::{AIR, FLOWING_WATER, WATER};
use crate::world::ecs::BlockBroadcastEvent;

/// What of a box is saved or loaded.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Contents {
    pub blocks: bool,
    pub actors: bool,
}

/// How a structure is loaded.
#[derive(Debug, Clone)]
pub(crate) struct Placement {
    pub turn: Turn,
    pub contents: Contents,
    /// The share of blocks placed, in percent.
    pub integrity: f32,
    /// The seed of the blocks left out; 0 draws one.
    pub seed: u64,
    /// A block that can hold water does so if it is put into some.
    pub waterlogged: bool,
    pub animation: Option<Animation>,
}

/// The actors a structure keeps.
type Kept = Or<(
    With<MobKind>,
    With<DroppedItem>,
    With<XpOrb>,
    With<FallingBlock>,
    With<Painting>,
    With<LeashKnot>,
)>;

/// The box of `size` from `min` on: its blocks, liquids and block actors as
/// they are in the world (air where nothing is loaded), and the actors whose
/// feet are in it.
pub(super) fn capture(
    world: &mut World,
    min: IVec3,
    size: IVec3,
    contents: Contents,
) -> StructureTemplate {
    let volume = (size.x * size.y * size.z) as usize;
    let mut blocks = Vec::with_capacity(volume);
    let mut liquids = Vec::new();
    for x in 0..size.x {
        for y in 0..size.y {
            for z in 0..size.z {
                // Wrapping: a command can name the edge of the numbers, where
                // nothing is loaded.
                let at = min.wrapping_add(IVec3::new(x, y, z));
                let block = contents
                    .blocks
                    .then(|| block_at(world, (at.x, at.y, at.z)))
                    .flatten();
                let liquid = block.and_then(|_| layer_at(world, at));
                if let Some(liquid) = liquid.filter(|liquid| *liquid != *AIR) {
                    liquids.resize(blocks.len(), VOID);
                    liquids.push(liquid);
                }
                blocks.push(block.unwrap_or(*AIR));
            }
        }
    }
    let mut template = StructureTemplate {
        size,
        liquids: (!liquids.is_empty()).then(|| {
            liquids.resize(blocks.len(), VOID);
            liquids
        }),
        blocks,
        place_data: BTreeMap::new(),
        actors: Vec::new(),
        disk: false,
        origin: min,
    };
    let max = min.wrapping_add(size - IVec3::ONE);
    if contents.blocks {
        settle_furnaces(world, min, max);
        for (pos, actor) in block_actors::in_box(world, min, max) {
            let at = pos - min;
            template.set_block_actor(template.index(at.x, at.y, at.z), actor);
        }
    }
    if contents.actors {
        let mut actors = world.query_filtered::<(Entity, &Position), (Kept, Without<Dead>)>();
        let mut inside: Vec<Entity> = actors
            .iter(world)
            .filter(|(_, position)| {
                let at = position.0.floor();
                at.cmpge(min.as_dvec3()).all() && at.cmple(max.as_dvec3()).all()
            })
            .map(|(actor, _)| actor)
            .collect();
        inside.sort_unstable();
        template.actors = inside
            .into_iter()
            .filter_map(|actor| copy_record(world, actor))
            .collect();
    }
    template
}

/// Puts `template` into the world with its lowest corner at `origin`. Places
/// that are not loaded are left out.
pub(super) fn place(
    world: &mut World,
    template: &StructureTemplate,
    origin: IVec3,
    placement: &Placement,
) {
    let cells = chosen(world, template, placement);
    let written = place_cells(world, template, origin, placement, &cells);
    settle(world, written);
    if placement.contents.actors {
        place_actors(world, template, origin, placement.turn);
    }
}

/// The places of the box whose block a load places.
pub(super) fn chosen(
    world: &mut World,
    template: &StructureTemplate,
    placement: &Placement,
) -> Vec<IVec3> {
    if !placement.contents.blocks {
        return Vec::new();
    }
    let size = template.size;
    let seed = match placement.seed {
        0 if placement.integrity < 100.0 => {
            let mut random = world.get_resource_or_insert_with(EntityRandom::default);
            random.0.gen_range(1..=u64::MAX)
        }
        seed => seed,
    };
    let mut random = rand::rngs::StdRng::seed_from_u64(seed);
    let mut cells = Vec::with_capacity(template.blocks.len());
    for x in 0..size.x {
        for y in 0..size.y {
            for z in 0..size.z {
                if placement.integrity < 100.0
                    && random.gen_range(0.0..100.0) >= placement.integrity
                {
                    continue;
                }
                if template.blocks[template.index(x, y, z)] != VOID {
                    cells.push(IVec3::new(x, y, z));
                }
            }
        }
    }
    cells
}

/// Puts the blocks of `cells` where the turned box has them, and returns those whose
/// neighbours have to hear of it ([`settle`]).
pub(super) fn place_cells(
    world: &mut World,
    template: &StructureTemplate,
    origin: IVec3,
    placement: &Placement,
    cells: &[IVec3],
) -> Vec<IVec3> {
    let (size, turn) = (template.size, placement.turn);
    let registry = BlockRegistry::vanilla();
    let mut turned: HashMap<u32, u32> = HashMap::new();
    let (mut blocks, mut liquids, mut actors) = (Vec::new(), Vec::new(), Vec::new());
    for &cell in cells {
        let index = template.index(cell.x, cell.y, cell.z);
        let at = origin.wrapping_add(turn.cell(size, cell));
        let Some(before) = block_at(world, (at.x, at.y, at.z)) else {
            continue;
        };
        let block = *turned
            .entry(template.blocks[index])
            .or_insert_with(|| turn.state(registry, template.blocks[index]));
        blocks.push((at, block));
        let liquid = template.liquids.as_ref().map(|liquids| liquids[index]);
        if let Some(liquid) = liquid.filter(|liquid| *liquid != VOID) {
            liquids.push((at, liquid));
        } else if (before == *WATER
            || layer_at(world, at).is_some_and(|l| l == *WATER || l == *FLOWING_WATER))
            && holds_water(registry, block)
        {
            // Put into water a block keeps it, unless the load says otherwise.
            let layer = if placement.waterlogged { *WATER } else { *AIR };
            liquids.push((at, layer));
        }
        if let Some(actor) = template.block_actor(index) {
            actors.push((at, turned_actor(actor.clone(), template, origin, turn)));
        }
    }
    let pasted = block_actors::paste(world, &blocks, actors);
    // BDS 1.26.51 sends every block of the box again, changed or not.
    for &(at, _) in &blocks {
        queue_update(world, at, 0, BlockBroadcastEvent::COPIED);
    }
    for (at, liquid) in liquids {
        if layer_at(world, at) != Some(liquid) && store_layer(world, at, liquid).is_some() {
            queue_update(world, at, 1, BlockBroadcastEvent::COPIED);
        }
    }
    block_actors::send_pasted(world, pasted.actors);
    pasted.written
}

/// The blocks at `written` have changed: everything around looks at it.
pub(super) fn settle(world: &mut World, written: Vec<IVec3>) {
    for at in written {
        world_changed(world, at, true);
    }
}

/// A block actor turned with its block: the other half of a double chest, the
/// way a skull looks and the side a shulker box opens to.
fn turned_actor(
    mut actor: tag::Compound,
    template: &StructureTemplate,
    origin: IVec3,
    turn: Turn,
) -> tag::Compound {
    block_actors::move_pair(&mut actor, |x, z| {
        // In i64: a record can name any place.
        let at = [
            i64::from(x) - i64::from(template.origin.x),
            i64::from(z) - i64::from(template.origin.z),
        ];
        let [x, z] = at.map(|at| i32::try_from(at).ok());
        let at = IVec3::new(x?, 0, z?);
        if at.cmplt(IVec3::ZERO).any() || at.cmpge(template.size).any() {
            return None;
        }
        let to = origin.wrapping_add(turn.cell(template.size, at));
        Some((to.x, to.z))
    });
    if let Some(NBTTag::Float(yaw)) = actor.0.get("Rotation").cloned() {
        let yaw = tag::Float(turn.yaw(yaw.0));
        actor.0.insert("Rotation".into(), NBTTag::Float(yaw));
    }
    if let Some(NBTTag::Byte(facing)) = actor.0.get("facing").cloned() {
        let facing = turn.facing(i32::from(facing.0));
        actor.0.insert("facing".into(), byte(facing as u8));
    }
    actor
}

/// New actors like the saved ones, where the turned box puts them. One this
/// server cannot run is left out.
pub(super) fn place_actors(
    world: &mut World,
    template: &StructureTemplate,
    origin: IVec3,
    turn: Turn,
) {
    let floats = |record: &tag::Compound, name: &str| -> Vec<f64> {
        let Some(NBTTag::List(values)) = record.0.get(name) else {
            return Vec::new();
        };
        let values = values.0.iter().filter_map(|value| match value {
            NBTTag::Float(value) => Some(f64::from(value.0)),
            _ => None,
        });
        values.filter(|value| value.is_finite()).collect()
    };
    for record in &template.actors {
        let [x, y, z] = floats(record, "Pos")[..] else {
            continue;
        };
        let at = DVec3::new(x, y, z) - template.origin.as_dvec3();
        let feet = origin.as_dvec3() + turn.point(template.size, at);
        let block = feet.floor().as_ivec3();
        if block_at(world, (block.x, block.y, block.z)).is_none() {
            continue;
        }
        let yaw = floats(record, "Rotation")
            .first()
            .map_or(0.0, |yaw| *yaw as f32);
        if let Err(error) = spawn_copy(world, record, feet, turn.yaw(yaw)) {
            tracing::debug!(%error, "A structure's actor cannot be spawned");
        }
    }
}
