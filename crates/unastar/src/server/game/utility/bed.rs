//! The colour of a bed: the block has none, both halves keep it in their actor
//! (`color`, as BDS 1.26.51 sends every placed bed:
//! `data/measured/block_actor_defaults.json`), and it is the damage of the item.

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::at;
use crate::item::ItemStack;
use crate::registry::block::BlockId;
use crate::server::game::block_actors;

const COLOUR: &str = "color";
/// What a bed without a colour drops as, one of `/setblock`: red (the block drop
/// sweep's beds).
const RED: i16 = 14;

/// Give the actor of a bed just placed the colour of the held stack.
pub(crate) fn dress(actor: &mut tag::Compound, held: &ItemStack) {
    let colour = held.damage.clamp(0, 15) as u8;
    actor.0.insert(COLOUR.into(), block_actors::byte(colour));
}

/// The item the bed at `pos` drops as; `None` for any other block.
pub(super) fn item(world: &World, pos: IVec3) -> Option<ItemStack> {
    let (block, _) = at(world, pos)?;
    if block.block_id() != BlockId::BED {
        return None;
    }
    let actor = block_actors::read(world, pos);
    let colour = match actor.as_ref().and_then(|actor| actor.0.get(COLOUR)) {
        Some(NBTTag::Byte(colour)) => i16::from(colour.0).clamp(0, 15),
        _ => RED,
    };
    let bed = crate::server::game::world_stack(world, &block.string_id, 1)?;
    Some(bed.with_damage(colour))
}
