//! Lecterns: a book lies on one, its page is turned and it is taken back.
//!
//! - A click with a book and quill or a written book lays it on an empty
//!   lectern. A click on a lectern with a book does nothing here: the client
//!   opens the reading screen itself from the block actor (`book`, `page`,
//!   `totalPages`).
//! - The reader's `LecternUpdate` names the page it turned to ([`turn_page`]).
//!   The page count is the book's own, whatever the client claims. Turning a
//!   page powers the lectern for [`PULSE_TICKS`].
//! - Hitting the lectern takes the book ([`take_book`]).
//! - A comparator reads how far the book is open ([`signal`]).
//!
//! No capture covers lecterns: the sound, the pulse, the comparator reading
//! and where the book drops follow public reference (minecraft.wiki
//! "Lectern").

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::LecternUpdatePacket;
use zuri_nbt::{NBTTag, tag};

use super::{
    Click, Due, Kind, READING_REACH, actor, actor_packet, at, bit, exchange, reaches, schedule,
    set_state, sound, stack_in, store_actor,
};
use crate::block_entity::item_to_nbt;
use crate::entity::components::GameMode;
use crate::item::ItemStack;
use crate::registry::block::StateValue;
use crate::server::game::block_actors;
use crate::server::game::books::{self, BookItems, InteractText};

const TEMPLATE: &str = "minecraft:lectern";
const POWERED: &str = "powered_bit";
/// Ticks a turned page powers the lectern.
const PULSE_TICKS: u64 = 2;

fn page_count(book: &ItemStack) -> i32 {
    books::pages(book).map_or(1, |pages| pages.len().max(1) as i32)
}

/// The book on the lectern at `pos` and the page it is open at.
pub(super) fn book(world: &World, pos: IVec3) -> Option<(ItemStack, i32)> {
    let actor = block_actors::read(world, pos)?;
    let book = stack_in(world, &actor, "book")?;
    let page = match actor.0.get("page") {
        Some(NBTTag::Int(page)) => page.0.clamp(0, page_count(&book) - 1),
        _ => 0,
    };
    Some((book, page))
}

fn store(world: &mut World, pos: IVec3, book: Option<(&ItemStack, i32)>) {
    let Some(mut actor) = actor(world, pos, TEMPLATE) else {
        return;
    };
    for key in ["book", "page", "totalPages"] {
        actor.0.remove(key);
    }
    actor.0.insert(
        "hasBook".to_owned(),
        block_actors::byte(u8::from(book.is_some())),
    );
    if let Some((stack, page)) = book {
        let entries: [(&str, NBTTag); 3] = [
            ("book", NBTTag::Compound(item_to_nbt(stack))),
            ("page", block_actors::int(page)),
            ("totalPages", block_actors::int(page_count(stack))),
        ];
        actor.0.extend(
            entries
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value)),
        );
    }
    store_actor(world, pos, actor);
}

fn holds_something(actor: &tag::Compound) -> bool {
    actor.0.contains_key("book")
}

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    if holds_something(&actor(world, click.pos, TEMPLATE)?) {
        return Some(false);
    }
    let held = click.held.as_ref()?;
    if world.get_resource::<BookItems>()?.interact_text(held) == InteractText::None {
        return None;
    }
    let laid = held.clone().with_count(1).with_net_id(0);
    store(world, click.pos, Some((&laid, 0)));
    sound(world, super::centre(click.pos), "item.book.put", -1);
    exchange(world, click.player, None);
    Some(true)
}

/// Take the book off the lectern at `pos`; it drops above. Whether there was
/// one.
pub(super) fn take_book(world: &mut World, pos: IVec3) -> bool {
    let Some((book, _)) = book(world, pos) else {
        return false;
    };
    store(world, pos, None);
    crate::server::game::block_drops::pop_resource(world, pos + IVec3::Y, book);
    true
}

/// A player turned a page (`LecternUpdate`). A page the book does not have is
/// answered with the lectern as it is.
pub(crate) fn turn_page(world: &mut World, player: Entity, packet: &LecternUpdatePacket) {
    let at_block = &packet.positionof_lecterntoupdate;
    let pos = IVec3::new(at_block.x, at_block.y, at_block.z);
    let spectates = world.get::<GameMode>(player) == Some(&GameMode::Spectator);
    if spectates || !reaches(world, player, pos, READING_REACH) {
        return;
    }
    let Some((block, state)) =
        at(world, pos).filter(|(block, _)| Kind::of(block) == Some(Kind::Lectern))
    else {
        return;
    };
    let Some((book, page)) = book(world, pos) else {
        return;
    };
    let wanted = i32::from(packet.newpagetoshow);
    if wanted == page {
        return;
    }
    if wanted >= page_count(&book) {
        if let Some(packet) = actor_packet(world, pos, TEMPLATE) {
            block_actors::send(world, player, packet);
        }
        return;
    }
    store(world, pos, Some((&book, wanted)));
    if !bit(&block, state, POWERED) {
        set_state(world, pos, POWERED, StateValue::Byte(1));
        schedule(world, pos, PULSE_TICKS + 1, Due::LecternOff);
    }
}

/// The pulse of a turned page ends.
pub(super) fn end_pulse(world: &mut World, pos: IVec3) {
    if at(world, pos).is_some_and(|(block, _)| Kind::of(&block) == Some(Kind::Lectern)) {
        set_state(world, pos, POWERED, StateValue::Byte(0));
    }
}

/// What a comparator reads: 0 without a book, 1 at the first page to 15 at
/// the last.
pub(super) fn signal(world: &World, pos: IVec3) -> u8 {
    book(world, pos).map_or(0, |(book, page)| {
        let turns = page_count(&book) - 1;
        let open = if turns == 0 { 14 } else { 14 * page / turns };
        1 + open as u8
    })
}
