//! Shelves: three stacks anyone sees, swapped with the hand or the hotbar.
//!
//! - A click on the front swaps the held stack, all of it, with the third of the
//!   shelf that was clicked. A creative player who puts something in an empty
//!   third keeps it.
//! - A powered shelf swaps with the hotbar instead: its three stacks with the last
//!   three hotbar slots. Up to three powered shelves beside each other that face
//!   the same way are joined, and swap with the last six slots or all nine.
//! - A comparator reads which thirds are filled: 1, 2 and 4 added up.
//!
//! BDS 1.26.51 gave the actor of a new one (`block_actor_defaults.json`). All the
//! rest follows public reference: the wiki ("Shelf"), and public servers for the
//! clickable half of the front, the empty items among `Items` and the values of
//! `powered_shelf_type`.
//!
//! Which shelves are joined is in their blocks: [`LEFT`], [`CENTER`] and [`RIGHT`]
//! as one looks at them. It changes when power comes ([`powered`]), and when power
//! or the shelf goes ([`leave`]).

use bevy_ecs::prelude::*;
use glam::{IVec3, Vec3};
use zuri_nbt::{NBTTag, tag};

use super::{
    Click, MAX_ACTOR_BYTES, actor, at, bit, centre, int, may_move_item, sound, store_actor,
};
use crate::block_entity::{item_from_nbt, item_to_nbt};
use crate::entity::components::{GameMode, HeldSlot, MainInventory};
use crate::item::ItemStack;
use crate::item::user_data::fits;
use crate::registry::block::{BlockEntry, StateValue};
use crate::server::game::block_actors;
use crate::server::game::blocks::{together, write_circuit_block};
use crate::server::game::types::{BlockRegistryResource, ItemRegistryResource};

/// The shelf BDS was asked for the actor of a new one.
pub(super) const TEMPLATE: &str = "minecraft:oak_shelf";
const SLOTS: usize = 3;
const HOTBAR: usize = 9;
/// The most shelves that join.
const JOINED: usize = 3;
/// The most user data of one item on a shelf, which everyone around is sent, so
/// that three of them still go out with every change.
const MAX_ITEM_BYTES: usize = MAX_ACTOR_BYTES / 4;

const POWERED: &str = "powered_bit";
const JOINT: &str = "powered_shelf_type";
const FACING: &str = "minecraft:cardinal_direction";
/// The values of [`JOINT`].
const ALONE: i32 = 0;
const RIGHT: i32 = 1;
const CENTER: i32 = 2;
const LEFT: i32 = 3;

const PLACE_ITEM: &str = "block.shelf.place_item";
const SINGLE_SWAP: &str = "block.shelf.single_swap";
const MULTI_SWAP: &str = "block.shelf.multi_swap";
const ACTIVATE: &str = "block.shelf.activate";
const DEACTIVATE: &str = "block.shelf.deactivate";

/// Whether `block` is a shelf of any wood.
pub(crate) fn is_shelf(block: &str) -> bool {
    block.ends_with("_shelf")
}

/// A shelf's front: the face number, and the way to the next one on the right as
/// one looks at it.
fn front(block: &BlockEntry, state: u32) -> Option<(u8, IVec3)> {
    let Some(StateValue::Str(facing)) = block.state_value(state, FACING) else {
        return None;
    };
    Some(match facing {
        "north" => (2, IVec3::NEG_X),
        "south" => (3, IVec3::X),
        "west" => (4, IVec3::Z),
        "east" => (5, IVec3::NEG_Z),
        _ => return None,
    })
}

/// The third of a front that was clicked at `point`, from the left.
pub(super) fn third(right: IVec3, point: Vec3) -> usize {
    let along = point.dot(right.as_vec3());
    let along = if right.min_element() < 0 {
        along + 1.0
    } else {
        along
    };
    // Not a number is the first.
    ((along * SLOTS as f32) as usize).min(SLOTS - 1)
}

/// The items of the list in `actor`, each at its place; `None` when some of it
/// cannot be read, which then stays where it is.
pub(super) fn read_list<const N: usize>(
    world: &World,
    actor: &tag::Compound,
) -> Option<[ItemStack; N]> {
    let mut slots = [const { ItemStack::EMPTY }; N];
    let Some(NBTTag::List(list)) = actor.0.get("Items") else {
        return Some(slots);
    };
    let items = &world.get_resource::<ItemRegistryResource>()?.0;
    let blocks = &world.get_resource::<BlockRegistryResource>()?.0;
    for (index, entry) in list.0.iter().enumerate() {
        let NBTTag::Compound(entry) = entry else {
            return None;
        };
        if matches!(entry.0.get("Count"), Some(NBTTag::Byte(count)) if count.0 == 0) {
            continue;
        }
        *slots.get_mut(index)? = item_from_nbt(entry, items, blocks)?;
    }
    Some(slots)
}

/// What can be read of the `Items` of `actor`, a block that goes: an item of an
/// add-on or another version takes none of the others with it.
pub(super) fn readable(world: &World, actor: &tag::Compound) -> Vec<ItemStack> {
    let (Some(NBTTag::List(list)), Some(items), Some(blocks)) = (
        actor.0.get("Items"),
        world.get_resource::<ItemRegistryResource>(),
        world.get_resource::<BlockRegistryResource>(),
    ) else {
        return Vec::new();
    };
    let stacks = list.0.iter().filter_map(|entry| match entry {
        NBTTag::Compound(entry) => item_from_nbt(entry, &items.0, &blocks.0),
        _ => None,
    });
    stacks.filter(|stack| !stack.is_empty()).collect()
}

/// The list [`read_list`] reads: every place in its order, empty ones too.
pub(super) fn list(held: &[ItemStack]) -> NBTTag {
    let entries = held
        .iter()
        .map(|stack| NBTTag::Compound(item_to_nbt(stack)));
    NBTTag::List(tag::List(entries.collect()))
}

pub(super) fn slots(world: &World, pos: IVec3) -> Option<[ItemStack; SLOTS]> {
    read_list(world, &actor(world, pos, TEMPLATE)?)
}

/// Keep `held` on the shelf at `pos`; an empty shelf has no list, as a new one.
fn store(world: &mut World, pos: IVec3, held: &[ItemStack; SLOTS]) {
    let Some(mut actor) = actor(world, pos, TEMPLATE) else {
        return;
    };
    if held.iter().all(ItemStack::is_empty) {
        actor.0.remove("Items");
    } else {
        actor.0.insert("Items".to_owned(), list(held));
    }
    store_actor(world, pos, actor);
}

pub(super) fn signal(world: &World, pos: IVec3) -> u8 {
    let held = slots(world, pos).into_iter().flatten();
    held.enumerate()
        .filter(|(_, stack)| !stack.is_empty())
        .map(|(index, _)| 1_u8 << index)
        .sum()
}

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    let (face, right) = front(&click.block, click.state)?;
    if click.face != face {
        return None;
    }
    // Above and below is nothing to click.
    if !(0.25..=0.75).contains(&click.point.y) {
        return None;
    }
    let third = third(right, click.point);
    if !may_move_item(world, click.player) {
        return Some(false);
    }
    let name = if bit(&click.block, click.state, POWERED) {
        let joined = joined(world, click.pos);
        swap_hotbar(world, click.player, &joined).then_some(MULTI_SWAP)
    } else {
        swap_held(world, click, third)
    };
    let Some(name) = name else {
        return Some(false);
    };
    sound(world, centre(click.pos), name, -1);
    Some(true)
}

/// Whether everyone may be sent `stack`.
fn may_show(stack: &ItemStack) -> bool {
    stack.nbt().is_none_or(|data| fits(data, MAX_ITEM_BYTES))
}

/// Swap what the player holds with what is on `third`; the sound of it, if
/// anything moved.
fn swap_held(world: &mut World, click: &Click, third: usize) -> Option<&'static str> {
    let slot = usize::from(world.get::<HeldSlot>(click.player)?.0);
    let creative = world.get::<GameMode>(click.player) == Some(&GameMode::Creative);
    let mut held = slots(world, click.pos)?;
    let mut main = world.get_mut::<MainInventory>(click.player)?;
    let hand = main.0.item_mut(slot)?;
    if !may_show(hand) || hand.is_empty() && held[third].is_empty() {
        return None;
    }
    let taken = std::mem::replace(&mut held[third], hand.clone());
    let put = if taken.is_empty() {
        PLACE_ITEM
    } else {
        SINGLE_SWAP
    };
    if !(creative && taken.is_empty()) {
        *hand = taken.into_slot();
    }
    store(world, click.pos, &held);
    Some(put)
}

/// Swap the stacks on `shelves`, from the left, with the last hotbar slots.
/// Whether anything moved: all of it does, or nothing.
fn swap_hotbar(world: &mut World, player: Entity, shelves: &[IVec3]) -> bool {
    let Some(mut held) = shelves
        .iter()
        .map(|pos| slots(world, *pos))
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let Some(first) = HOTBAR.checked_sub(held.len() * SLOTS) else {
        return false;
    };
    let Some(mut main) = world.get_mut::<MainInventory>(player) else {
        return false;
    };
    let Some(hotbar) = main.0.slots_mut().get_mut(first..HOTBAR) else {
        return false;
    };
    let on_shelves = || held.iter().flatten();
    if !hotbar.iter().all(may_show) || hotbar.iter().chain(on_shelves()).all(ItemStack::is_empty) {
        return false;
    }
    for (slot, shelved) in hotbar.iter_mut().zip(held.iter_mut().flatten()) {
        std::mem::swap(slot, shelved);
        *slot = std::mem::take(slot).into_slot();
    }
    for (pos, held) in shelves.iter().zip(&held) {
        store(world, *pos, held);
    }
    true
}

/// The powered shelf at `pos`: its front, the way to the right of it, and how it
/// is joined.
fn joint(world: &World, pos: IVec3) -> Option<(u8, IVec3, i32)> {
    let (block, state) = at(world, pos)?;
    let (face, right) = front(&block, state)?;
    (is_shelf(&block.string_id) && bit(&block, state, POWERED))
        .then(|| (face, right, int(&block, state, JOINT)))
}

/// The powered shelves joined with the one at `pos`, itself included, from the
/// left. A joint whose other half is missing counts for nothing.
fn joined(world: &World, pos: IVec3) -> Vec<IVec3> {
    let Some((face, right, own)) = joint(world, pos) else {
        return Vec::new();
    };
    let follows = |from: IVec3, step: IVec3, wanted: [i32; 2]| {
        let next = from + step;
        joint(world, next)
            .filter(|(other, _, joint)| *other == face && wanted.contains(joint))
            .map(|(.., joint)| (next, joint))
    };
    let mut first = (pos, own);
    for _ in 1..JOINED {
        if !matches!(first.1, CENTER | RIGHT) {
            break;
        }
        match follows(first.0, -right, [LEFT, CENTER]) {
            Some(next) => first = next,
            None => break,
        }
    }
    let mut shelves = vec![first.0];
    let mut last = first;
    while shelves.len() < JOINED && matches!(last.1, LEFT | CENTER) {
        match follows(last.0, right, [CENTER, RIGHT]) {
            Some(next) => {
                shelves.push(next.0);
                last = next;
            }
            None => break,
        }
    }
    shelves
}

/// Make `shelves`, from the left, one.
fn join(world: &mut World, shelves: &[IVec3]) {
    let last = shelves.len().saturating_sub(1);
    for (index, pos) in shelves.iter().enumerate() {
        let joint = match index {
            _ if last == 0 => ALONE,
            0 => LEFT,
            index if index == last => RIGHT,
            _ => CENTER,
        };
        let Some((block, state)) = at(world, *pos) else {
            continue;
        };
        let next = block.with_state_value(state, JOINT, StateValue::Int(joint));
        if let Some(next) = next.filter(|next| *next != state) {
            write_circuit_block(world, *pos, next);
        }
    }
}

/// Power reached the shelf at `pos`, whose block says so: it joins the powered
/// ones beside it, those on both sides if they are three at most, else those on
/// the left if there is room.
pub(crate) fn powered(world: &mut World, pos: IVec3) {
    let Some((face, right, _)) = joint(world, pos) else {
        return;
    };
    let beside = |step: IVec3| {
        let next = pos + step;
        let same = joint(world, next).is_some_and(|(other, ..)| other == face);
        if same {
            joined(world, next)
        } else {
            Vec::new()
        }
    };
    let (mut before, mut after) = (beside(-right), beside(right));
    if before.len() + 1 + after.len() > JOINED {
        if before.len() < JOINED && !before.is_empty() {
            after.clear();
        } else {
            before.clear();
            if after.len() == JOINED {
                after.clear();
            }
        }
    }
    let all: Vec<IVec3> = before.into_iter().chain([pos]).chain(after).collect();
    join(world, &all);
    together::tell(world);
    sound(world, centre(pos), ACTIVATE, -1);
}

/// The shelf at `pos` loses its power, or goes: those it joined part. Its own
/// block is the caller's.
fn leave(world: &mut World, pos: IVec3) {
    let shelves = joined(world, pos);
    if shelves.len() < 2 {
        return;
    }
    for part in shelves.split(|shelf| *shelf == pos) {
        join(world, part);
    }
}

/// Power is about to leave the shelf at `pos`.
pub(crate) fn unpowered(world: &mut World, pos: IVec3) {
    leave(world, pos);
    together::tell(world);
    sound(world, centre(pos), DEACTIVATE, -1);
}

/// The shelf at `pos` is about to go; what it held.
pub(super) fn breaking(world: &mut World, pos: IVec3) -> Vec<ItemStack> {
    leave(world, pos);
    let actor = block_actors::read(world, pos);
    actor.map_or_else(Vec::new, |actor| readable(world, &actor))
}
