//! Lecterns: a book lies on one, its page is turned and it is taken back.
//!
//! - A click with a book and quill or a written book lays it on an empty
//!   lectern. A click on a lectern with a book does nothing here: the client
//!   opens the reading screen itself from the block actor (`book`, `page`,
//!   `totalPages`).
//! - The reader's `LecternUpdate` names the page it turned to ([`turn_page`]).
//!   The page count is the book's own, whatever the client claims. Turning a
//!   page powers the lectern for [`PULSE_TICKS`]. The last page of a tick counts.
//! - Hitting the lectern takes the book ([`take_book`]).
//! - A comparator reads how far the book is open ([`signal`]).
//!
//! No capture covers lecterns: the sound, the pulse, the comparator reading
//! and where the book drops follow public reference (minecraft.wiki
//! "Lectern").

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::LecternUpdatePacket;
use zuri_nbt::{NBTTag, tag};

use super::{
    Click, Due, Kind, MAX_SHOWN_BYTES, READING_REACH, actor, at, bit, exchange, holds_item,
    is_oversized, kept, may_move_item, reaches, schedule, set_state, show, sound, stack_in,
    store_actor,
};
use crate::block_entity::item_to_nbt;
use crate::entity::components::GameMode;
use crate::entity::player_life::Dead;
use crate::item::ItemStack;
use crate::protection::{Exploit, report};
use crate::registry::block::StateValue;
use crate::server::game::block_actors;
use crate::server::game::books::{BookItems, InteractText, MAX_PAGES};
use crate::server::game::client_packets::permissions::{Ability, may};

const TEMPLATE: &str = "minecraft:lectern";
const POWERED: &str = "powered_bit";
/// Ticks a turned page powers the lectern. The circuit runs every other tick
/// and sees a change a tick late: with one tick less, every other turn would
/// give no pulse.
const PULSE_TICKS: u64 = 2;

/// The page the book in `actor` is open at and how many it has; `None` without
/// a book.
fn open_at(actor: &tag::Compound) -> Option<(i32, i32)> {
    let Some(NBTTag::Compound(book)) = actor.0.get("book") else {
        return None;
    };
    let pages = match book.0.get("tag") {
        Some(NBTTag::Compound(tag)) => tag.0.get("pages"),
        _ => None,
    };
    let count = match pages {
        Some(NBTTag::List(pages)) => pages.0.len().clamp(1, MAX_PAGES) as i32,
        _ => 1,
    };
    let page = match actor.0.get("page") {
        Some(NBTTag::Int(page)) => page.0.clamp(0, count - 1),
        _ => 0,
    };
    Some((page, count))
}

/// The book on the lectern at `pos`.
pub(super) fn book(world: &World, pos: IVec3) -> Option<ItemStack> {
    stack_in(world, &block_actors::read(world, pos)?, "book")
}

/// Open the book in `actor` at `page`.
fn open_book(actor: &mut tag::Compound, page: i32) {
    let count = open_at(actor).map_or(1, |(_, count)| count);
    actor.0.insert("page".to_owned(), block_actors::int(page));
    actor
        .0
        .insert("totalPages".to_owned(), block_actors::int(count));
}

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    if holds_item(world, click.pos) {
        return Some(false);
    }
    let held = click.held.as_ref()?;
    if world.get_resource::<BookItems>()?.interact_text(held) == InteractText::None {
        return None;
    }
    let laid = kept(held, MAX_SHOWN_BYTES);
    let (Some(laid), true) = (laid, may_move_item(world, click.player)) else {
        return Some(false);
    };
    let mut actor = actor(world, click.pos, TEMPLATE)?;
    actor.0.insert("hasBook".to_owned(), block_actors::byte(1));
    actor
        .0
        .insert("book".to_owned(), NBTTag::Compound(item_to_nbt(&laid)));
    open_book(&mut actor, 0);
    store_actor(world, click.pos, actor);
    sound(world, super::centre(click.pos), "item.book.put", -1);
    exchange(world, click.player, None);
    Some(true)
}

/// Take the book off the lectern at `pos`; it drops above. Whether there was
/// one.
pub(super) fn take_book(world: &mut World, pos: IVec3) -> bool {
    let (Some(book), Some(mut actor)) = (book(world, pos), block_actors::read(world, pos)) else {
        return false;
    };
    for key in ["book", "page", "totalPages"] {
        actor.0.remove(key);
    }
    actor.0.insert("hasBook".to_owned(), block_actors::byte(0));
    store_actor(world, pos, actor);
    crate::server::game::block_drops::pop_resource(world, pos + IVec3::Y, book);
    true
}

/// The page each player turned to since the last tick.
#[derive(Resource, Debug, Default)]
struct Turns(BTreeMap<Entity, (IVec3, u8)>);

/// A player turned a page (`LecternUpdate`); its last one in a tick counts
/// ([`turn_pages`]).
pub(crate) fn turn_page(world: &mut World, player: Entity, packet: &LecternUpdatePacket) {
    let at = &packet.positionof_lecterntoupdate;
    let turn = (IVec3::new(at.x, at.y, at.z), packet.newpagetoshow);
    world.get_resource_or_init::<Turns>().0.insert(player, turn);
}

/// Turn the pages players in reach asked for since the last tick, one a
/// lectern.
pub(super) fn turn_pages(world: &mut World) {
    let Turns(turns) = std::mem::take(&mut *world.get_resource_or_init::<Turns>());
    let mut pages = BTreeMap::new();
    for (player, (pos, page)) in turns {
        let spectates = world.get::<GameMode>(player) == Some(&GameMode::Spectator);
        if spectates || !may(world, player, Ability::DoorsAndSwitches) {
            continue;
        }
        if reaches(world, player, pos, READING_REACH) {
            pages.insert(pos.to_array(), i32::from(page));
        } else if world.get::<Dead>(player).is_none() {
            report(world, player, Exploit::DistantUse);
        }
    }
    for (key, page) in pages {
        turn_to(world, IVec3::from_array(key), page);
    }
}

/// Open the book at `pos` at page `wanted`. A page it does not have is answered
/// with the lectern as it is.
fn turn_to(world: &mut World, pos: IVec3, wanted: i32) {
    let Some((block, state)) =
        at(world, pos).filter(|(block, _)| Kind::of(block) == Some(Kind::Lectern))
    else {
        return;
    };
    if is_oversized(world, pos) {
        return;
    }
    let Some(mut actor) = block_actors::read(world, pos) else {
        return;
    };
    let Some((page, count)) = open_at(&actor) else {
        return;
    };
    if wanted == page {
        return;
    }
    if wanted >= count {
        show(world, pos);
        return;
    }
    open_book(&mut actor, wanted);
    store_actor(world, pos, actor);
    if !bit(&block, state, POWERED) {
        set_state(world, pos, POWERED, StateValue::Byte(1));
    }
    // Also when it still was powered: that end may have been lost with its
    // chunk.
    schedule(world, pos, PULSE_TICKS, Due::LecternOff);
}

/// The pulse of a turned page ends.
pub(super) fn end_pulse(world: &mut World, pos: IVec3) {
    let powered = at(world, pos).is_some_and(|(block, state)| {
        Kind::of(&block) == Some(Kind::Lectern) && bit(&block, state, POWERED)
    });
    if powered {
        set_state(world, pos, POWERED, StateValue::Byte(0));
    }
}

/// The lectern at `pos` came with its chunk: a pulse that was saved with it is
/// long over.
pub(super) fn loaded(world: &mut World, pos: IVec3) {
    end_pulse(world, pos);
}

/// What a comparator reads: 0 without a book, 1 at the first page to 15 at
/// the last.
pub(super) fn signal(world: &World, pos: IVec3) -> u8 {
    let actor = block_actors::read(world, pos);
    actor.as_ref().and_then(open_at).map_or(0, |(page, count)| {
        let open = match count {
            1 => 14,
            _ => 14 * page / (count - 1),
        };
        1 + open as u8
    })
}
