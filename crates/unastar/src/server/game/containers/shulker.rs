//! Shulker boxes: a broken box is one item that holds its contents, and
//! placing that item puts them back.
//!
//! BDS 1.26.51 (`testdata/bds-shulker-box.jsonl`, `bds-setblock-shulker-actor.jsonl`)
//! keeps the contents in the item's user data as `Items`, each entry the item
//! as a container saves it plus its `Slot` and, for a block item, its `Block`.
//! The lid's sounds come after its block event. No box goes into a box
//! (`CannotPlaceItem`), by hand, hopper, dropper or command.
//!
//! Not recorded, after public references: a box does not open while something
//! is in the half block its lid opens into, a dispenser places a box in front of
//! it, and a cauldron's water washes its colour off (`server::game::utility`).
//!
//! The server bounds what an item can hold (decision 0089): [`MAX_ITEM_BYTES`]
//! when a box breaks, [`crate::item::user_data::MAX_SHOWN_BYTES`] for a box a
//! creative client makes up, and of such a box only what a box can hold is
//! placed ([`crate::block_entity::BlockContainer::unpack`]).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use zuri_nbt::{NBTTag, tag};

use super::super::block_actors::block_tag;
use super::super::block_update::support::Face;
use super::super::blocks::set_block;
use super::super::falling::is_free;
use super::super::items::world_stack;
use super::super::placement::{face_offset, obstructed, placed_boxes};
use super::super::redstone::kinds::FACES;
use super::super::types::{BlockRegistryResource, ItemRegistryResource};
use super::{BrokenContainer, container, container_mut, placed};
use crate::block_entity::{BlockContainer, is_shulker_box, item_to_nbt};
use crate::entity::systems::{BlockSource, collides_with_blocks};
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, try_with_item_tag};
use crate::registry::BlockRegistry;
use crate::registry::collision::Aabb;
use crate::world::chunk::blocks::AIR;

/// The most NBT a dropped box carries. Whoever sees the box is sent all of it,
/// and written books make it grow far past a normal box (a few kilobytes);
/// what does not fit falls beside the box.
const MAX_ITEM_BYTES: usize = 256 * 1024;

/// Ticks from the lid's block event to its sound: 82 ms opening and 526 ms
/// closing in the capture.
pub(super) const fn lid_sound_delay(open: bool) -> u64 {
    if open { 1 } else { 10 }
}

/// What a box without a colour is.
const UNDYED: &str = "minecraft:undyed_shulker_box";

/// Whether a block stands in the half block the lid of the box at `pos` opens
/// into.
pub(super) fn lid_blocked(world: &World, pos: IVec3) -> bool {
    let Some(out) = container(world, pos).and_then(|held| face_offset(held.facing)) else {
        return false;
    };
    let half = out.as_dvec3() * 0.5;
    let corner = (pos + out).as_dvec3();
    let room = Aabb::new(
        corner + (-half).max(DVec3::ZERO),
        corner + DVec3::ONE - half.max(DVec3::ZERO),
    );
    collides_with_blocks(world, room.inflate(DVec3::splat(-1.0e-6)))
}

/// A dispenser places the box `stack` at `front`, `step` away from it. The lid
/// points up, or away from the dispenser when there is nothing below. Whether
/// there was room.
pub(super) fn dispense(world: &mut World, stack: &ItemStack, front: IVec3, step: IVec3) -> bool {
    let blocks = world.resource::<BlockRegistryResource>().0.clone();
    let Some(state) = blocks.default_state_id_by_name(stack.item_id()) else {
        return false;
    };
    if !is_free(world, front) || obstructed(world, &placed_boxes(&blocks, front, state)) {
        return false;
    }
    let hangs = world.block_at(front - IVec3::Y) == Some(*AIR);
    let up = Face::Up as u8;
    let face = FACES
        .into_iter()
        .find(|face| hangs && face.offset() == step)
        .map_or(up, |face| face as u8);
    set_block(world, front, state, true);
    placed(world, front, Some((stack, face)));
    true
}

/// The dyed box `stack` without its colour, with all it holds; `None` for any
/// other item.
pub(in crate::server::game) fn washed(world: &World, stack: &ItemStack) -> Option<ItemStack> {
    if !is_shulker_box(stack.item_id()) || stack.item_id() == UNDYED {
        return None;
    }
    Some(dyed(world_stack(world, UNDYED, 1)?, std::iter::once(stack)))
}

/// The `Items` entry of `stack` in `slot`.
fn entry(blocks: &BlockRegistry, slot: usize, stack: &ItemStack) -> tag::Compound {
    let mut entry = item_to_nbt(stack);
    entry
        .0
        .insert("Slot".into(), NBTTag::Byte(tag::Byte(slot as u8)));
    let block = u32::try_from(stack.runtime_id).ok().filter(|id| *id != 0);
    if let Some((block, state)) =
        block.and_then(|state| Some((blocks.get_by_runtime_id(state)?, state)))
    {
        entry.0.insert("Block".into(), block_tag(block, state));
    }
    entry
}

/// What the broken box `container` (block `state`) leaves: the box holding its
/// contents, or nothing when it is empty and unnamed (the block then drops as
/// any other).
pub(super) fn pack(world: &World, container: &BlockContainer, state: u32) -> BrokenContainer {
    let blocks = &world.resource::<BlockRegistryResource>().0;
    let held = || {
        container
            .items
            .items()
            .filter(|(_, stack)| !stack.is_empty())
    };
    let mut packed = Vec::new();
    let mut spilled = Vec::new();
    let mut bytes = Vec::new();
    for (slot, stack) in held() {
        let entry = entry(blocks, slot, stack);
        let before = bytes.len();
        let written = crate::item::nbt::write_sorted(&mut bytes, &entry);
        if written.is_ok() && bytes.len() <= MAX_ITEM_BYTES {
            packed.push(NBTTag::Compound(entry));
        } else {
            bytes.truncate(before);
            spilled.push(stack.clone());
        }
    }
    let mut user = HashMap::new();
    if !packed.is_empty() {
        user.insert("Items".to_owned(), NBTTag::List(tag::List(packed)));
    }
    if let Some(name) = container.custom_name() {
        let display = HashMap::from([("Name".to_owned(), name.clone())]);
        user.insert("display".into(), NBTTag::Compound(tag::Compound(display)));
    }
    let whole = (!user.is_empty())
        .then(|| {
            let name = &blocks.get_by_runtime_id(state)?.string_id;
            try_with_item_tag(&world_stack(world, name, 1)?, &tag::Compound(user)).ok()
        })
        .flatten();
    let has_block = whole.is_some();
    BrokenContainer {
        drops: match whole {
            Some(whole) => std::iter::once(whole).chain(spilled).collect(),
            None => held().map(|(_, stack)| stack.clone()).collect(),
        },
        randomize: false,
        has_block,
    }
}

/// Put what `item` holds into the box just placed from it on the clicked
/// `face`.
pub(super) fn unpack(world: &mut World, pos: IVec3, item: &ItemStack, face: u8) {
    let items = world.resource::<ItemRegistryResource>().0.clone();
    let blocks = world.resource::<BlockRegistryResource>().0.clone();
    let user = item_tag(item);
    if let Some(mut container) = container_mut(world, pos) {
        container.facing = face;
        if let Some(user) = user {
            container.unpack(&user, &items, &blocks);
        }
    }
}

/// The crafted `output` with the contents of the shulker box it was made from,
/// so dyeing a box does not empty it.
pub(in crate::server::game) fn dyed<'a>(
    output: ItemStack,
    mut inputs: impl Iterator<Item = &'a ItemStack>,
) -> ItemStack {
    if !is_shulker_box(output.item_id()) {
        return output;
    }
    match inputs.find(|input| is_shulker_box(input.item_id())) {
        Some(from) => output.with_raw_nbt(from.nbt().cloned()),
        None => output,
    }
}
