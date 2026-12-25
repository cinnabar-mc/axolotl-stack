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
//! - A lit campfire crackles now and then, with food on it or without: 16 times in
//!   610 ticks (captured), [`CRACKLE`] a tick here.
//!
//! Shovels, flint and steel and fire charges put it out and light it
//! (`item_use/on_block.rs`), and players standing in it are hurt
//! (`entity/player_life/environment.rs`).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use unastar_data::recipes::SmeltingStation;
use zuri_nbt::NBTTag;

use super::{
    Click, Kind, MAX_SHOWN_BYTES, actor, at, bit, exchange, kept, level_event, may_move_item,
    stack_in,
};
use crate::block_entity::item_to_nbt;
use crate::entity::EntityRandom;
use crate::item::ItemStack;
use crate::registry::block::{BlockEntry, BlockId};
use crate::server::game::block_actors;
use crate::server::game::chunk_work::{Column, column_of};
use crate::server::game::types::RecipeRegistryResource;

pub(super) const TEMPLATE: &str = "minecraft:campfire";
/// Items a campfire holds.
const PLACES: usize = 4;
/// Ticks an item cooks.
pub(in crate::server::game) const COOK_TICKS: i32 = 600;
/// How often cooking times are written to the chunk's actor, in ticks.
const SAVE_TICKS: i32 = 20;

/// The chance that a lit campfire crackles in a tick, and how high over its corner.
const CRACKLE: f64 = 16.0 / 610.0;
const CRACKLE_HEIGHT: f64 = 0.2;

/// What lies on a campfire: each place's item and the ticks it has cooked.
type Food = [Option<(ItemStack, i32)>; PLACES];

/// The campfires with food on them.
#[derive(Resource, Debug, Default)]
pub(super) struct Campfires {
    cooking: BTreeMap<[i32; 3], Food>,
    /// Those that got food since the last tick: their actor data is due.
    fed: BTreeSet<[i32; 3]>,
    /// All of them in loaded chunks, lit or not.
    standing: BTreeSet<[i32; 3]>,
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
    let raw = kept(held, MAX_SHOWN_BYTES / PLACES);
    let (Some(raw), true) = (raw, may_move_item(world, click.player)) else {
        return Some(false);
    };
    food[free] = Some((raw, 0));
    store(world, click.pos, &food, false);
    let mut fires = world.get_resource_or_init::<Campfires>();
    fires.cooking.insert(key, food);
    fires.fed.insert(key);
    level_event(world, click.pos.as_dvec3(), super::LEVEL_EVENT_ADD_ITEM, 0);
    exchange(world, click.player, None);
    Some(true)
}

/// The campfires with food on them, by chunk.
pub(in crate::server::game) fn cooking_by_chunk(world: &World) -> HashMap<Column, Vec<IVec3>> {
    let mut out: HashMap<Column, Vec<IVec3>> = HashMap::new();
    if let Some(fires) = world.get_resource::<Campfires>() {
        for pos in fires.cooking.keys() {
            let pos = IVec3::from_array(*pos);
            out.entry(column_of(pos)).or_default().push(pos);
        }
    }
    out
}

/// Lay `stack` on the campfire at `pos`, `ticks` cooked.
#[cfg(test)]
pub(in crate::server::game) fn lay(world: &mut World, pos: IVec3, stack: ItemStack, ticks: i32) {
    let mut fires = world.get_resource_or_init::<Campfires>();
    let food = [Some((stack, ticks)), None, None, None];
    fires.cooking.insert(pos.to_array(), food);
}

/// One tick of cooking on the campfire at `pos`.
pub(in crate::server::game) fn cook(world: &mut World, pos: IVec3) {
    let key = pos.to_array();
    let mut fires = world.get_resource_or_init::<Campfires>();
    let fed = fires.fed.remove(&key);
    let Some(mut food) = fires.cooking.remove(&key) else {
        return;
    };
    let Some((block, state)) =
        at(world, pos).filter(|(block, _)| Kind::of(block) == Some(Kind::Campfire))
    else {
        return;
    };
    let mut announce = fed;
    let mut save = false;
    if !bit(&block, state, "extinguished") {
        for place in &mut food {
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
        store(world, pos, &food, announce);
    }
    if food.iter().any(Option::is_some) {
        let mut fires = world.get_resource_or_init::<Campfires>();
        fires.cooking.insert(key, food);
    }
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

/// A campfire stands at `pos` now.
pub(super) fn appeared(world: &mut World, pos: IVec3) {
    let mut fires = world.get_resource_or_init::<Campfires>();
    fires.standing.insert(pos.to_array());
}

/// The lit campfires crackle, each by chance.
pub(super) fn crackle(world: &mut World) {
    let standing = std::mem::take(&mut world.get_resource_or_init::<Campfires>().standing);
    let mut random = world.get_resource_or_init::<EntityRandom>();
    let loud: Vec<[i32; 3]> = (standing.iter())
        .filter(|_| random.0.gen_bool(CRACKLE))
        .copied()
        .collect();
    world.get_resource_or_init::<Campfires>().standing = standing;
    for key in loud {
        let pos = IVec3::from_array(key);
        // Whether it still stands is looked up only here.
        match at(world, pos).filter(|(block, _)| Kind::of(block) == Some(Kind::Campfire)) {
            None => {
                let mut fires = world.get_resource_or_init::<Campfires>();
                fires.standing.remove(&key);
            }
            Some((block, state)) if !bit(&block, state, "extinguished") => {
                let middle = pos.as_dvec3() + DVec3::new(0.5, CRACKLE_HEIGHT, 0.5);
                super::sound(world, middle, "block.campfire.crackle", -1);
            }
            Some(_) => {}
        }
    }
}

/// The campfire at `pos` came with its chunk: cook what lies on it.
pub(super) fn loaded(world: &mut World, pos: IVec3) {
    appeared(world, pos);
    let food = stored(world, pos);
    if food.iter().any(Option::is_some) {
        let mut fires = world.get_resource_or_init::<Campfires>();
        fires.cooking.entry(pos.to_array()).or_insert(food);
    }
}
