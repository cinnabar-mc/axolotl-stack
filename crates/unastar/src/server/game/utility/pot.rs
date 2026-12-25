//! Decorated pots hold one stack and are made of sherds.
//!
//! - A click with an item puts one of it into an empty pot or on the same kind
//!   there; nothing comes out by hand. Breaking the pot drops what it holds.
//! - A comparator reads how full the stack is.
//! - The four sherds go from the item into the actor and back. A tool that
//!   shatters the pot (`block_drops/decorated_pot.json`) gives them instead of
//!   the four bricks of a plain one.
//!
//! BDS 1.26.51 gave the actor of a new pot (`item`, `animation`). The rest follows
//! public reference (minecraft.wiki "Decorated Pot"), and so does the key `sherds`.

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::{
    Click, MAX_SHOWN_BYTES, actor, centre, exchange, kept, may_move_item, sound, stack_in,
    store_actor,
};
use crate::block_entity::item_to_nbt;
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, with_item_tag};
use crate::server::game::{block_actors, redstone, world_stack};

const TEMPLATE: &str = "minecraft:decorated_pot";
const HELD: &str = "item";
const SHERDS: &str = "sherds";
const SIDES: usize = 4;
/// The side without a picture.
const BRICK: &str = "minecraft:brick";
const SHERD: &str = "_pottery_sherd";

/// The stack in the pot at `pos`.
pub(super) fn held(world: &World, pos: IVec3) -> Option<ItemStack> {
    stack_in(world, &block_actors::read(world, pos)?, HELD)
}

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    let mut actor = actor(world, click.pos, TEMPLATE)?;
    let inside = stack_in(world, &actor, HELD);
    if inside.is_none() && is_filled(&actor) {
        // Something unreadable, which stays.
        return Some(false);
    }
    let added = click.held.as_ref().and_then(|hand| {
        let one = kept(hand, MAX_SHOWN_BYTES)?;
        match inside {
            None => Some(one),
            Some(inside) => (inside.comparable(&one) && inside.count < inside.max_stack_size())
                .then(|| inside.grow(1)),
        }
    });
    let Some(stack) = added.filter(|_| may_move_item(world, click.player)) else {
        sound(
            world,
            centre(click.pos),
            "block.decorated_pot.insert_fail",
            -1,
        );
        return Some(false);
    };
    actor
        .0
        .insert(HELD.to_owned(), NBTTag::Compound(item_to_nbt(&stack)));
    store_actor(world, click.pos, actor);
    sound(world, centre(click.pos), "block.decorated_pot.insert", -1);
    exchange(world, click.player, None);
    Some(true)
}

fn is_filled(actor: &tag::Compound) -> bool {
    matches!(actor.0.get(HELD), Some(NBTTag::Compound(item))
        if matches!(item.0.get("Count"), Some(NBTTag::Byte(count)) if count.0 != 0))
}

pub(super) fn signal(world: &World, pos: IVec3) -> u8 {
    let held = held(world, pos).into_iter();
    let counts = held.map(|stack| (u32::from(stack.count), u32::from(stack.max_stack_size())));
    redstone::container_reading(1, counts)
}

/// The four sherds `compound`, an item's tag or an actor, names; `None` when they
/// are not that, or all bricks, which is a plain pot. A client can make up an
/// item, so anything but a brick or a sherd is refused.
fn sherds(compound: &tag::Compound) -> Option<Vec<String>> {
    let Some(NBTTag::List(list)) = compound.0.get(SHERDS) else {
        return None;
    };
    let names = list.0.iter().map(|name| match name {
        NBTTag::String(name) if name.0 == BRICK || name.0.ends_with(SHERD) => Some(name.0.clone()),
        _ => None,
    });
    let names = names.take(SIDES + 1).collect::<Option<Vec<_>>>()?;
    (names.len() == SIDES && names.iter().any(|name| name != BRICK)).then_some(names)
}

fn sherd_list(names: &[String]) -> NBTTag {
    let names = names.iter().map(|name| block_actors::string(name));
    NBTTag::List(tag::List(names.collect()))
}

/// Give the actor of a pot just placed the sherds of the held one.
pub(crate) fn dress(actor: &mut tag::Compound, held: &ItemStack) {
    if held.item_id() == TEMPLATE
        && let Some(names) = item_tag(held).as_ref().and_then(sherds)
    {
        actor.0.insert(SHERDS.to_owned(), sherd_list(&names));
    }
}

/// The item the pot at `pos` drops as; `None` for a plain one.
pub(super) fn item(world: &World, pos: IVec3) -> Option<ItemStack> {
    let names = sherds(&block_actors::read(world, pos)?)?;
    let pot = world_stack(world, TEMPLATE, 1)?;
    let mut tag = tag::Compound::default();
    tag.0.insert(SHERDS.to_owned(), sherd_list(&names));
    Some(with_item_tag(&pot, tag))
}

/// The sherds a tool breaks the pot `own` into, where `drops` are the bricks of a
/// plain one.
pub(crate) fn shattered(
    world: &World,
    drops: &[ItemStack],
    own: &ItemStack,
) -> Option<Vec<ItemStack>> {
    if own.item_id() != TEMPLATE
        || drops.is_empty()
        || drops.iter().any(|stack| stack.item_id() != BRICK)
    {
        return None;
    }
    let names = sherds(&item_tag(own)?)?;
    names
        .iter()
        .map(|name| world_stack(world, name, 1))
        .collect()
}
