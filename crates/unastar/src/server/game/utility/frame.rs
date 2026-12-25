//! Item frames and glow item frames show one item.
//!
//! - A click with an item puts one in an empty frame; a click on a frame that
//!   shows one turns it by an eighth.
//! - Hitting the frame takes the item out before the frame itself breaks.
//! - A frame with a filled map has `item_frame_map_bit` set.
//! - A comparator behind the block a frame hangs on, or behind the frame,
//!   reads 0 for an empty one and 1 to 8 by how far the item is turned.
//!
//! No capture covers frames: the actor's keys (`Item`, `ItemRotation` in
//! degrees, `ItemDropChance`), the glow frame's actor id, the comparator
//! readings and where the events play follow public reference (minecraft.wiki
//! "Item Frame").

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::{
    Click, MAX_SHOWN_BYTES, actor, at, bit, exchange, holds_item, is_oversized, kept, level_event,
    may_move_item, set_state, stack_in, store_actor,
};
use crate::block_entity::item_to_nbt;
use crate::item::ItemStack;
use crate::registry::block::{BlockId, StateValue};
use crate::server::game::{block_actors, maps};

const TEMPLATE: &str = "minecraft:frame";
const GLOW_FRAME_ACTOR: &str = "GlowItemFrame";
const LEVEL_EVENT_REMOVE_ITEM: i32 = 1043;
const LEVEL_EVENT_ROTATE_ITEM: i32 = 1044;
/// Ways an item can be turned.
const TURNS: i32 = 8;
const DEGREES_PER_TURN: f32 = 45.0;
/// The block state of a frame that shows a map.
const MAP_BIT: &str = "item_frame_map_bit";

fn frame_actor(world: &World, pos: IVec3) -> Option<tag::Compound> {
    let mut actor = actor(world, pos, TEMPLATE)?;
    if at(world, pos)?.0.block_id() == BlockId::GLOW_FRAME {
        actor
            .0
            .insert("id".to_owned(), block_actors::string(GLOW_FRAME_ACTOR));
    }
    Some(actor)
}

/// How far the item is turned, in eighths.
fn turn(actor: &tag::Compound) -> i32 {
    match actor.0.get("ItemRotation") {
        Some(NBTTag::Float(degrees)) => {
            ((degrees.0 / DEGREES_PER_TURN).round() as i32).rem_euclid(TURNS)
        }
        _ => 0,
    }
}

fn with_turn(mut actor: tag::Compound, turn: i32) -> tag::Compound {
    let degrees = turn as f32 * DEGREES_PER_TURN;
    actor.0.insert(
        "ItemRotation".to_owned(),
        NBTTag::Float(tag::Float(degrees)),
    );
    actor
}

/// The item in the frame at `pos`.
pub(super) fn item(world: &World, pos: IVec3) -> Option<ItemStack> {
    stack_in(world, &block_actors::read(world, pos)?, "Item")
}

/// Whether the frame at `pos` is drawn as the whole map it holds.
fn show_as_map(world: &mut World, pos: IVec3, map: bool) {
    let is_map = at(world, pos).is_some_and(|(block, state)| bit(&block, state, MAP_BIT));
    if is_map != map {
        set_state(world, pos, MAP_BIT, StateValue::Byte(u8::from(map)));
    }
    maps::frame_changed(world, pos);
}

/// Clicks on frames that show an item since the last tick.
#[derive(Resource, Debug, Default)]
struct Turns(BTreeMap<[i32; 3], i32>);

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    let corner = click.pos.as_dvec3();
    if holds_item(world, click.pos) {
        let mut turns = world.get_resource_or_init::<Turns>();
        *turns.0.entry(click.pos.to_array()).or_default() += 1;
        level_event(world, corner, LEVEL_EVENT_ROTATE_ITEM, 0);
        return Some(false);
    }
    let shown = kept(click.held.as_ref()?, MAX_SHOWN_BYTES);
    let (Some(shown), true) = (shown, may_move_item(world, click.player)) else {
        return Some(false);
    };
    let mut actor = frame_actor(world, click.pos)?;
    actor
        .0
        .insert("Item".to_owned(), NBTTag::Compound(item_to_nbt(&shown)));
    actor
        .0
        .insert("ItemDropChance".to_owned(), NBTTag::Float(tag::Float(1.0)));
    store_actor(world, click.pos, with_turn(actor, 0));
    show_as_map(world, click.pos, maps::items::shown(&shown).is_some());
    level_event(world, corner, super::LEVEL_EVENT_ADD_ITEM, 0);
    exchange(world, click.player, None);
    Some(true)
}

/// Turn the items clicked since the last tick, each once by all its clicks.
pub(super) fn turn_items(world: &mut World) {
    let Turns(turns) = std::mem::take(&mut *world.get_resource_or_init::<Turns>());
    for (key, clicks) in turns {
        let pos = IVec3::from_array(key);
        if !holds_item(world, pos) || is_oversized(world, pos) {
            continue;
        }
        if let Some(actor) = frame_actor(world, pos) {
            let turned = (turn(&actor) + clicks) % TURNS;
            store_actor(world, pos, with_turn(actor, turned));
        }
    }
}

/// Take the item out of the frame at `pos`; it drops. Whether there was one.
pub(super) fn take_item(world: &mut World, pos: IVec3) -> bool {
    let (Some(shown), Some(mut actor)) = (item(world, pos), frame_actor(world, pos)) else {
        return false;
    };
    for key in ["Item", "ItemRotation", "ItemDropChance"] {
        actor.0.remove(key);
    }
    store_actor(world, pos, actor);
    show_as_map(world, pos, false);
    level_event(world, pos.as_dvec3(), LEVEL_EVENT_REMOVE_ITEM, 0);
    crate::server::game::block_drops::pop_resource(world, pos, shown);
    true
}

/// What a comparator reads.
pub(super) fn signal(world: &World, pos: IVec3) -> u8 {
    block_actors::read(world, pos)
        .filter(|actor| actor.0.contains_key("Item"))
        .map_or(0, |actor| 1 + turn(&actor) as u8)
}
