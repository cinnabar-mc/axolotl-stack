//! Decorated pots hold one stack and are made of sherds.
//!
//! - A click with an item puts one of it into an empty pot or on the same kind
//!   there; nothing comes out by hand. Breaking the pot drops what it holds.
//! - A click makes it wobble, one way when the item went in and another when not:
//!   its viewers get the actor with `animation` set ([`wobble`]). BDS writes the key
//!   in the actor of every new pot, 0; its other values are not measured.
//! - Hoppers and droppers fill it, and a hopper below empties it.
//! - A comparator reads how full the stack is.
//! - The four sherds go from the item into the actor and back. A tool that
//!   shatters the pot (`block_drops/decorated_pot.json`) gives them instead of
//!   the four bricks of a plain one.
//!
//! BDS 1.26.51 gave the actor of a new pot (`item`, `animation`). The rest follows
//! public reference (minecraft.wiki "Decorated Pot"); the sherds are in
//! [`crate::item::pottery`].

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use zuri_nbt::{NBTTag, tag};

use super::{
    Click, MAX_SHOWN_BYTES, actor, centre, exchange, kept, may_move_item, sound, stack_in,
    store_actor,
};
use crate::block_entity::item_to_nbt;
use crate::entity::mob::net::sound::level_event_generic;
use crate::item::ItemStack;
use crate::item::pottery::{BRICK, POT, put_sherds, sherds, sherds_of, with_sherds};
use crate::server::game::{block_actors, redstone, world_stack};
use crate::world::block_entity::BlockEntity;

const TEMPLATE: &str = POT;
const HELD: &str = "item";
const ANIMATION: &str = "animation";
/// The two ways a pot wobbles, as in Java Edition: an item went in, or not.
const TOOK: u8 = 1;
const REFUSED: u8 = 2;
/// `LevelEventGeneric` of the dust over a pot that takes an item.
const DUST_PLUME: i32 = 2040;

/// The stack in the pot at `pos`.
pub(super) fn held(world: &World, pos: IVec3) -> Option<ItemStack> {
    stack_in(world, &block_actors::read(world, pos)?, HELD)
}

/// The stack in the pot whose actor is `actor`, with one of `stack` more; `None`
/// when that does not fit, or what is there cannot be read and stays.
fn with_one(world: &World, actor: &tag::Compound, stack: &ItemStack) -> Option<ItemStack> {
    let one = kept(stack, MAX_SHOWN_BYTES)?;
    match stack_in(world, actor, HELD) {
        None => (!is_filled(actor)).then_some(one),
        Some(inside) => (inside.comparable(&one) && inside.count < inside.max_stack_size())
            .then(|| inside.grow(1)),
    }
}

/// Keep `held` in the pot at `pos`.
fn keep(world: &mut World, pos: IVec3, mut actor: tag::Compound, held: &ItemStack) {
    let mut item = item_to_nbt(held);
    if held.is_empty() {
        // As BDS writes a new pot's.
        item.0.insert("Name".to_owned(), block_actors::string(""));
    }
    actor.0.insert(HELD.to_owned(), NBTTag::Compound(item));
    store_actor(world, pos, actor);
}

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    let actor = actor(world, click.pos, TEMPLATE)?;
    let more = click
        .held
        .as_ref()
        .and_then(|hand| with_one(world, &actor, hand));
    let Some(more) = more.filter(|_| may_move_item(world, click.player)) else {
        sound(
            world,
            centre(click.pos),
            "block.decorated_pot.insert_fail",
            -1,
        );
        wobble(world, click.pos, REFUSED);
        return Some(false);
    };
    keep(world, click.pos, actor, &more);
    // As recorded from BDS 1.26.51: the sound at the block's corner with its pitch in
    // thousandths, higher the fuller the pot, and dust over the pot.
    let full = f64::from(more.count) / f64::from(more.max_stack_size().max(1));
    let pitch = (1000.0 * (0.7 + 0.5 * full)) as i32;
    let corner = click.pos.as_dvec3();
    sound(world, corner, "block.decorated_pot.insert", pitch);
    let dust = corner + DVec3::new(0.5, 1.25, 0.5);
    let place = |at: f64| NBTTag::Float(tag::Float(at as f32));
    let fields = [
        ("x", place(dust.x)),
        ("y", place(dust.y)),
        ("z", place(dust.z)),
    ];
    let fields = fields.map(|(name, value)| (name.to_owned(), value));
    level_event_generic(
        world,
        dust,
        DUST_PLUME,
        tag::Compound(fields.into_iter().collect()),
    );
    wobble(world, click.pos, TOOK);
    exchange(world, click.player, None);
    Some(true)
}

/// The pots that wobble in this tick, and how.
#[derive(Resource, Debug, Default)]
struct Wobbles(HashMap<IVec3, u8>);

/// The pot at `pos` wobbles: once a tick, whatever is clicked how often, and sent with
/// the tick's other changes.
fn wobble(world: &mut World, pos: IVec3, how: u8) {
    world.get_resource_or_init::<Wobbles>().0.insert(pos, how);
    super::show(world, pos);
}

/// Send the pot at `pos` to its viewers, wobbling if it was clicked; the size of its
/// actor, `None` when it stands still. What is stored stands still too, so nobody who
/// comes later sees it move.
pub(super) fn show_wobble(world: &mut World, pos: IVec3) -> Option<usize> {
    let how = world.get_resource_mut::<Wobbles>()?.0.remove(&pos)?;
    let mut actor = actor(world, pos, TEMPLATE)?;
    actor
        .0
        .insert(ANIMATION.to_owned(), NBTTag::Byte(tag::Byte(how)));
    let actor = BlockEntity::from_bedrock_compound(actor).ok()?;
    let size = actor.network_nbt().0.len();
    if size > super::MAX_ACTOR_BYTES {
        return Some(0);
    }
    block_actors::broadcast(world, pos, &block_actors::data_packet(pos, &actor), None);
    Some(size)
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

/// Put one of `stack`, which a hopper or dropper has, into the pot at `pos`:
/// whether it took it.
pub(super) fn insert(world: &mut World, pos: IVec3, stack: &ItemStack) -> bool {
    let Some(actor) = actor(world, pos, TEMPLATE) else {
        return false;
    };
    let Some(more) = with_one(world, &actor, stack) else {
        return false;
    };
    keep(world, pos, actor, &more);
    true
}

/// Take one item out of the pot at `pos`, if `wanted` takes it.
pub(super) fn extract(
    world: &mut World,
    pos: IVec3,
    wanted: impl FnOnce(&ItemStack) -> bool,
) -> bool {
    let (Some(held), Some(actor)) = (held(world, pos), block_actors::read(world, pos)) else {
        return false;
    };
    if !wanted(&held) {
        return false;
    }
    keep(world, pos, actor, &held.grow(-1));
    true
}

/// Give the actor of a pot just placed the sherds of the held one.
pub(crate) fn dress(actor: &mut tag::Compound, held: &ItemStack) {
    if let Some(names) = sherds_of(held) {
        put_sherds(actor, &names);
    }
}

/// The item the pot at `pos` drops as; `None` for a plain one.
pub(super) fn item(world: &World, pos: IVec3) -> Option<ItemStack> {
    let names = sherds(&block_actors::read(world, pos)?)?;
    Some(with_sherds(&world_stack(world, POT, 1)?, &names))
}

/// The sherds a tool breaks the pot `own` into, where `drops` are the bricks of a
/// plain one.
pub(crate) fn shattered(
    world: &World,
    drops: &[ItemStack],
    own: &ItemStack,
) -> Option<Vec<ItemStack>> {
    if drops.is_empty() || drops.iter().any(|stack| stack.item_id() != BRICK) {
        return None;
    }
    sherds_of(own)?
        .iter()
        .map(|name| world_stack(world, name, 1))
        .collect()
}
