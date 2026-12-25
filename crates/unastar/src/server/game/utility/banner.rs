//! The banners' block actor: `Base` (the colour, a banner item's aux value),
//! `Type` and `Patterns`, taken from the item when it is placed and given back
//! to the item when the banner drops.

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use crate::item::ItemStack;
use crate::item::enchant::{item_tag, try_with_item_tag};
use crate::server::game::block_actors;

/// The longest pattern id kept, in bytes; the known ones have three.
const MAX_PATTERN_ID: usize = 32;

/// `pattern` with its colour and id alone; `None` when it is no pattern.
fn pattern(pattern: &NBTTag) -> Option<NBTTag> {
    let NBTTag::Compound(pattern) = pattern else {
        return None;
    };
    let (Some(colour @ NBTTag::Int(_)), Some(NBTTag::String(id))) =
        (pattern.0.get("Color"), pattern.0.get("Pattern"))
    else {
        return None;
    };
    (id.0.len() <= MAX_PATTERN_ID).then(|| {
        let entries = [
            ("Color".to_owned(), colour.clone()),
            ("Pattern".to_owned(), block_actors::string(&id.0)),
        ];
        NBTTag::Compound(tag::Compound(entries.into_iter().collect()))
    })
}

/// The patterns in `compound`, a banner's item tag or actor: at most as many
/// as a banner carries, anything that is no pattern left out.
fn patterns(compound: &tag::Compound) -> Vec<NBTTag> {
    let Some(NBTTag::List(patterns)) = compound.0.get("Patterns") else {
        return Vec::new();
    };
    patterns
        .0
        .iter()
        .filter_map(pattern)
        .take(unastar_data::utility_blocks::max_banner_patterns())
        .collect()
}

/// Copy `Type` and the patterns of `from` into `to`.
fn copy_design(from: &tag::Compound, to: &mut tag::Compound) {
    let kind = match from.0.get("Type") {
        Some(NBTTag::Int(kind)) => kind.0,
        _ => 0,
    };
    to.0.insert("Type".to_owned(), block_actors::int(kind));
    let patterns = patterns(from);
    if !patterns.is_empty() {
        to.0.insert("Patterns".to_owned(), NBTTag::List(tag::List(patterns)));
    }
}

/// Give the actor of a banner just placed the colour and patterns of the held
/// stack.
pub(crate) fn dress(actor: &mut tag::Compound, held: &ItemStack) {
    actor.0.insert(
        "Base".to_owned(),
        block_actors::int(i32::from(held.damage.clamp(0, 15))),
    );
    copy_design(&item_tag(held).unwrap_or_default(), actor);
}

/// The item the banner at `pos` drops as.
pub(super) fn item(world: &World, pos: IVec3) -> Option<ItemStack> {
    let actor = block_actors::read(world, pos)?;
    let colour = match actor.0.get("Base") {
        Some(NBTTag::Int(colour)) => i16::try_from(colour.0).ok()?,
        _ => 0,
    };
    let mut design = tag::Compound::default();
    copy_design(&actor, &mut design);
    let banner = crate::server::game::world_stack(world, "minecraft:banner", 1)?;
    try_with_item_tag(&banner.with_damage(colour), &design).ok()
}
