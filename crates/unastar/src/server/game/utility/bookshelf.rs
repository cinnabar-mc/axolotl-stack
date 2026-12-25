//! Chiseled bookshelves hold six books, three above three.
//!
//! - A click on the front puts one book of the hand in the empty place that was
//!   clicked, or takes the book out of a filled one. The state `books_stored` has
//!   a bit for each filled place, which is what clients draw.
//! - A comparator reads which place was used last, 1 to 6, and 0 before any was
//!   (BDS 1.26.51 for the 0, `redstone_comparators.json`).
//!
//! No capture shows a book going in or out: the places, the order of the bits, the
//! actor's keys (`Items` with empty items among them, `LastInteractedSlot` from 0)
//! and the comparator's 1 to 6 follow public servers and the wiki; the sounds are
//! the resource pack's.

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::shelf::{list, read_list, third};
use super::{
    Click, MAX_ACTOR_BYTES, MAX_SHOWN_BYTES, actor, centre, exchange, kept, may_move_item,
    set_state, sound, store_actor,
};
use crate::item::ItemStack;
use crate::registry::block::StateValue;
use crate::server::game::block_actors;
use crate::server::game::item_use::give_or_drop;

const TEMPLATE: &str = "minecraft:chiseled_bookshelf";
const PLACES: usize = 6;
const IN_A_ROW: usize = 3;
const BOOKS: &str = "books_stored";
const DIRECTION: &str = "direction";
const LAST_USED: &str = "LastInteractedSlot";
/// What the item tags call the books it takes.
const BOOK_TAG: &str = "minecraft:bookshelf_books";
/// The most user data of all its books, which everyone around is sent.
const MAX_BYTES: usize = MAX_ACTOR_BYTES / 4 * 3;

fn books(world: &World, pos: IVec3) -> Option<[ItemStack; PLACES]> {
    read_list(world, &actor(world, pos, TEMPLATE)?)
}

/// The front: its face number, and the way to the right of it.
fn front(direction: i32) -> (u8, IVec3) {
    match direction {
        0 => (3, IVec3::X),
        1 => (4, IVec3::Z),
        2 => (2, IVec3::NEG_X),
        _ => (5, IVec3::NEG_Z),
    }
}

/// Whether `books` together are little enough to be sent with every change.
fn may_show(books: &[ItemStack]) -> bool {
    let bytes = |book: &ItemStack| book.nbt().map_or(0, |data| data.len());
    books.iter().map(bytes).sum::<usize>() <= MAX_BYTES
}

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    let (face, right) = front(click.int(DIRECTION));
    if click.face != face {
        return None;
    }
    let below = if click.point.y >= 0.5 { 0 } else { IN_A_ROW };
    let place = below + third(right, click.point);
    let mut books = books(world, click.pos)?;
    let is_book = |stack: &&ItemStack| stack.item().is_some_and(|item| item.has_tag(BOOK_TAG));
    let taken = std::mem::take(&mut books[place]);
    if taken.is_empty() {
        let book = click.held.as_ref().filter(is_book)?;
        let Some(book) = kept(book, MAX_SHOWN_BYTES) else {
            return Some(false);
        };
        books[place] = book;
        if !may_show(&books) {
            return Some(false);
        }
    }
    if !may_move_item(world, click.player) {
        return Some(false);
    }
    let shown = if taken.is_empty() {
        &books[place]
    } else {
        &taken
    };
    let enchanted = shown.item_id() == "minecraft:enchanted_book";
    let name = match (taken.is_empty(), enchanted) {
        (true, false) => "insert.chiseled_bookshelf",
        (true, true) => "insert_enchanted.chiseled_bookshelf",
        (false, false) => "pickup.chiseled_bookshelf",
        (false, true) => "pickup_enchanted.chiseled_bookshelf",
    };
    store(world, click.pos, &books, place);
    sound(world, centre(click.pos), name, -1);
    if taken.is_empty() {
        exchange(world, click.player, None);
    } else {
        give_or_drop(world, click.player, taken.into_slot());
    }
    Some(true)
}

/// Keep `books` in the bookshelf at `pos`, of which `place` was used last.
fn store(world: &mut World, pos: IVec3, books: &[ItemStack; PLACES], place: usize) {
    let filled = books.iter().enumerate();
    let filled = filled.filter(|(_, book)| !book.is_empty());
    let bits = filled.map(|(place, _)| 1_i32 << place).sum();
    set_state(world, pos, BOOKS, StateValue::Int(bits));
    let Some(mut actor) = actor(world, pos, TEMPLATE) else {
        return;
    };
    actor.0.insert("Items".to_owned(), list(books));
    actor
        .0
        .insert(LAST_USED.to_owned(), block_actors::int(place as i32));
    store_actor(world, pos, actor);
}

/// What the bookshelf at `pos` holds, for it is about to go.
pub(super) fn take_all(world: &World, pos: IVec3) -> Vec<ItemStack> {
    let actor = block_actors::read(world, pos);
    actor.map_or_else(Vec::new, |actor| super::shelf::readable(world, &actor))
}

fn last_used(actor: &tag::Compound) -> Option<u8> {
    match actor.0.get(LAST_USED) {
        Some(NBTTag::Int(place)) => u8::try_from(place.0).ok(),
        _ => None,
    }
}

pub(super) fn signal(world: &World, pos: IVec3) -> u8 {
    let last = block_actors::read(world, pos).as_ref().and_then(last_used);
    last.filter(|place| usize::from(*place) < PLACES)
        .map_or(0, |place| place + 1)
}
