//! Campfires and soul campfires cook four items at once.
//!
//! - A click with an item that has a campfire recipe (the vanilla
//!   `minecraft:recipe_furnace` rows tagged `campfire` or `soul_campfire`)
//!   puts one on the first free place, with `LevelEvent` 1040 at the block's
//!   corner; the actor data with the item follows in the same tick's update,
//!   one tick of cooking in (captured).
//! - Food cooks while the campfire is lit and drops, cooked, in the middle of
//!   the block after [`COOK_TICKS`] (captured). Over a put-out campfire the
//!   time stands still (ours: not measured).
//! - Breaking the campfire drops what lies on it.
//!
//! Shovels, flint and steel and fire charges put it out and light it
//! (`item_use/on_block.rs`), and players standing in it are hurt
//! (`entity/player_life/environment.rs`).

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::*;
use glam::IVec3;
use unastar_data::recipes::SmeltingStation;
use zuri_nbt::NBTTag;

use super::{Click, Kind, actor, actor_packet, at, bit, exchange, level_event, stack_in};
use crate::block_entity::item_to_nbt;
use crate::item::ItemStack;
use crate::registry::block::{BlockEntry, BlockId};
use crate::server::game::block_actors;
use crate::server::game::types::{BlockRegistryResource, RecipeRegistryResource};
use crate::world::ecs::{ChunkData, world_to_local_coords};

const TEMPLATE: &str = "minecraft:campfire";
/// Items a campfire holds.
const PLACES: usize = 4;
/// Ticks an item cooks.
const COOK_TICKS: i32 = 600;
/// How often cooking times are written to the chunk's actor, in ticks.
const SAVE_TICKS: i32 = 20;

/// What lies on a campfire: each place's item and the ticks it has cooked.
type Food = [Option<(ItemStack, i32)>; PLACES];

/// The campfires with food on them.
#[derive(Resource, Debug, Default)]
pub(crate) struct Campfires {
    cooking: BTreeMap<[i32; 3], Food>,
    /// Those that got food since the last tick: their actor data is due.
    fed: BTreeSet<[i32; 3]>,
    /// Campfires of newly loaded chunks, their food not read yet.
    loaded: Vec<[i32; 3]>,
}

fn keys(place: usize) -> (String, String) {
    (
        format!("Item{}", place + 1),
        format!("ItemTime{}", place + 1),
    )
}

/// What `stack` cooks into on the campfire `block`.
fn cooked(world: &World, block: &BlockEntry, stack: &ItemStack) -> Option<ItemStack> {
    let station = if block.block_id() == BlockId::SOUL_CAMPFIRE {
        SmeltingStation::SoulCampfire
    } else {
        SmeltingStation::Campfire
    };
    let recipes = &world.get_resource::<RecipeRegistryResource>()?.0;
    let result = recipes.smelting_result(station, stack.item_id(), stack.damage)?;
    // 32767 is the recipes' "any aux value".
    let data = if result.data == i16::MAX {
        0
    } else {
        result.data
    };
    crate::server::game::world_stack(world, &result.name, result.count)
        .map(|stack| stack.with_damage(data))
}

/// The food in the chunk's actor.
fn stored(world: &World, pos: IVec3) -> Food {
    let Some(actor) = block_actors::read(world, pos) else {
        return Food::default();
    };
    std::array::from_fn(|place| {
        let (item, time) = keys(place);
        let time = match actor.0.get(&time) {
            Some(NBTTag::Int(time)) => time.0.clamp(0, COOK_TICKS),
            _ => 0,
        };
        Some((stack_in(world, &actor, &item)?, time))
    })
}

/// Write `food` to the chunk's actor, sent to the viewers when `announce`. An
/// item of the actor that this server cannot read stays where it is.
fn store(world: &mut World, pos: IVec3, food: &Food, announce: bool) {
    let Some(mut actor) = actor(world, pos, TEMPLATE) else {
        return;
    };
    for (place, cooking) in food.iter().enumerate() {
        let (item, time) = keys(place);
        let ticks = match cooking {
            Some((stack, ticks)) => {
                actor.0.insert(item, NBTTag::Compound(item_to_nbt(stack)));
                *ticks
            }
            None if stack_in(world, &actor, &item).is_none() && actor.0.contains_key(&item) => {
                continue;
            }
            None => {
                actor.0.remove(&item);
                0
            }
        };
        actor.0.insert(time, block_actors::int(ticks));
    }
    if announce {
        super::store_actor(world, pos, actor);
    } else {
        block_actors::write(world, pos, actor);
    }
}

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    let held = click.held.as_ref()?;
    cooked(world, &click.block, held)?;
    let key = click.pos.to_array();
    let mut food = world
        .get_resource::<Campfires>()
        .and_then(|fires| fires.cooking.get(&key).cloned())
        .unwrap_or_else(|| stored(world, click.pos));
    let actor = actor(world, click.pos, TEMPLATE)?;
    let free = (0..PLACES)
        .find(|place| food[*place].is_none() && !actor.0.contains_key(&keys(*place).0))?;
    food[free] = Some((held.clone().with_count(1).with_net_id(0), 0));
    store(world, click.pos, &food, false);
    let mut fires = world.get_resource_or_init::<Campfires>();
    fires.cooking.insert(key, food);
    fires.fed.insert(key);
    level_event(world, click.pos.as_dvec3(), super::LEVEL_EVENT_ADD_ITEM, 0);
    exchange(world, click.player, None);
    Some(true)
}

/// One tick of cooking.
pub(super) fn tick(world: &mut World) {
    let Campfires {
        mut cooking,
        fed,
        loaded,
    } = std::mem::take(&mut *world.get_resource_or_init::<Campfires>());
    for key in loaded {
        let food = stored(world, IVec3::from_array(key));
        if food.iter().any(Option::is_some) {
            cooking.entry(key).or_insert(food);
        }
    }
    cooking.retain(|key, food| {
        let pos = IVec3::from_array(*key);
        let Some((block, state)) =
            at(world, pos).filter(|(block, _)| Kind::of(block) == Some(Kind::Campfire))
        else {
            return false;
        };
        let mut announce = fed.contains(key);
        let mut save = false;
        if !bit(&block, state, "extinguished") {
            for place in food.iter_mut() {
                let Some((stack, ticks)) = place else {
                    continue;
                };
                *ticks += 1;
                save |= *ticks % SAVE_TICKS == 0;
                if *ticks >= COOK_TICKS {
                    let result = cooked(world, &block, stack).unwrap_or_else(|| stack.clone());
                    crate::entity::spawn_item_drop(world, super::centre(pos), result, None);
                    *place = None;
                    announce = true;
                }
            }
        }
        if announce || save {
            store(world, pos, food, announce);
        }
        food.iter().any(Option::is_some)
    });
    world.get_resource_or_init::<Campfires>().cooking = cooking;
}

/// Take everything off the campfire at `pos`, which is about to go.
pub(super) fn take_all(world: &mut World, pos: IVec3) -> Vec<ItemStack> {
    let mut fires = world.get_resource_or_init::<Campfires>();
    fires.fed.remove(&pos.to_array());
    let food = fires.cooking.remove(&pos.to_array());
    food.unwrap_or_else(|| stored(world, pos))
        .into_iter()
        .flatten()
        .map(|(stack, _)| stack)
        .collect()
}

/// The actor data BDS sends the viewers of a campfire lit or put out: with
/// what lies on it (`tools/bds-sweep/scripts/containers-flint.txt`,
/// `tool-use.txt`).
pub(crate) fn announce(world: &World, pos: IVec3) {
    if let Some(packet) = actor_packet(world, pos, TEMPLATE) {
        block_actors::broadcast(world, pos, &packet, None);
    }
}

/// Observer: note the campfires of a chunk that loads; the next [`tick`]
/// reads their food.
pub(crate) fn watch_loaded(
    add: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    blocks: Option<Res<BlockRegistryResource>>,
    mut fires: ResMut<Campfires>,
) {
    let (Ok(chunk), Some(blocks)) = (chunks.get(add.entity), blocks) else {
        return;
    };
    for actor in chunk.inner.block_entities() {
        let [x, y, z] = actor.position();
        let (local_x, local_y, local_z) = world_to_local_coords(x, y, z);
        let is_campfire = blocks
            .0
            .get_by_runtime_id(chunk.inner.get_block(local_x, local_y, local_z))
            .is_some_and(|block| Kind::of(block) == Some(Kind::Campfire));
        if is_campfire {
            fires.loaded.push([x, y, z]);
        }
    }
}
