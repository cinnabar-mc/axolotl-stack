//! A bed's colour: the `color` byte of its block actor, the data value of its
//! item (`testdata/bds-placements.json` has a white one, 0; the `pick` run
//! names a `/setblock` bed, whose actor nobody gave a colour, red).

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::at;
use crate::item::ItemStack;
use crate::registry::block::BlockId;
use crate::server::game::block_actors;

const BED: &str = "minecraft:bed";
const COLOUR: &str = "color";
/// The colour of a bed whose actor names none (BDS 1.26.51: 400 drops, and the
/// picks).
const RED: i16 = 14;

/// Give the actor of a bed just placed the colour of the held one.
pub(crate) fn dress(actor: &mut tag::Compound, held: &ItemStack) {
    let colour = held.damage.clamp(0, 15) as u8;
    actor
        .0
        .insert(COLOUR.to_owned(), block_actors::byte(colour));
}

/// The colour of the bed at `pos`; `None` when no bed is there.
pub(crate) fn colour(world: &World, pos: IVec3) -> Option<i16> {
    let (block, _) = at(world, pos)?;
    if block.block_id() != BlockId::BED {
        return None;
    }
    let actor = block_actors::read(world, pos);
    Some(match actor.and_then(|mut actor| actor.0.remove(COLOUR)) {
        Some(NBTTag::Byte(colour)) => i16::from(colour.0).clamp(0, 15),
        _ => RED,
    })
}

/// The item the bed at `pos` drops as.
pub(super) fn item(world: &World, pos: IVec3) -> Option<ItemStack> {
    let bed = crate::server::game::world_stack(world, BED, 1)?;
    Some(bed.with_damage(colour(world, pos)?))
}

/// The translation key of a bed item (`item.bed.red.name`). The colours have
/// the words of the wool with the same data value.
pub(crate) fn name(item: &ItemStack) -> Option<String> {
    if item.item_id() != BED {
        return None;
    }
    let wools = unastar_data::legacy_names::vanilla();
    let (wool, _) = wools.item("wool", i32::from(item.damage))?;
    let word = unastar_data::block_names::name_key(&unastar_data::item_identity::qualify(wool))?
        .strip_prefix("tile.wool.")?
        .strip_suffix(".name")?;
    let key = format!("item.bed.{word}.name");
    unastar_data::lang::en_us().get(&key).map(|_| key)
}
