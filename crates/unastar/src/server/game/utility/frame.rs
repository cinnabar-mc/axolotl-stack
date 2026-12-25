//! Item frames and glow item frames show one item.
//!
//! - A click with an item puts one in an empty frame; a click on a frame that
//!   shows one turns it by an eighth.
//! - Hitting the frame takes the item out before the frame itself breaks.
//! - A comparator behind the block a frame hangs on, or behind the frame,
//!   reads 0 for an empty one and 1 to 8 by how far the item is turned.
//!
//! No capture covers frames: the actor's keys (`Item`, `ItemRotation` in
//! degrees, `ItemDropChance`), the glow frame's actor id, the comparator
//! readings and where the events play follow public reference (minecraft.wiki
//! "Item Frame").

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::{Click, actor, at, exchange, level_event, stack_in, store_actor};
use crate::block_entity::item_to_nbt;
use crate::item::ItemStack;
use crate::registry::block::BlockId;
use crate::server::game::block_actors;

const TEMPLATE: &str = "minecraft:frame";
const GLOW_FRAME_ACTOR: &str = "GlowItemFrame";
const LEVEL_EVENT_REMOVE_ITEM: i32 = 1043;
const LEVEL_EVENT_ROTATE_ITEM: i32 = 1044;
/// Ways an item can be turned.
const TURNS: i32 = 8;
const DEGREES_PER_TURN: f32 = 45.0;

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

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    let mut actor = frame_actor(world, click.pos)?;
    let corner = click.pos.as_dvec3();
    if actor.0.contains_key("Item") {
        let next = (turn(&actor) + 1) % TURNS;
        store_actor(world, click.pos, with_turn(actor, next));
        level_event(world, corner, LEVEL_EVENT_ROTATE_ITEM, 0);
        return Some(false);
    }
    let shown = click.held.clone()?.with_count(1).with_net_id(0);
    actor
        .0
        .insert("Item".to_owned(), NBTTag::Compound(item_to_nbt(&shown)));
    actor
        .0
        .insert("ItemDropChance".to_owned(), NBTTag::Float(tag::Float(1.0)));
    store_actor(world, click.pos, with_turn(actor, 0));
    level_event(world, corner, super::LEVEL_EVENT_ADD_ITEM, 0);
    exchange(world, click.player, None);
    Some(true)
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
