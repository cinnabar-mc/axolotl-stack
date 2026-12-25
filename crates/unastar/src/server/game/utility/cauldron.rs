//! Cauldrons hold water, lava or powder snow in six levels.
//!
//! Captured: a water or lava bucket fills one to 6, an empty bucket takes a
//! full one, a glass bottle takes two levels of water; each change resends
//! the actor and plays its `LevelEvent` over the higher of the two levels;
//! bottles also play `bottle.fill`.
//!
//! Not captured: powder snow, which goes like the other buckets; a water
//! bottle adding two levels; and one liquid poured onto another, which
//! empties the cauldron (public reference, minecraft.wiki "Cauldron"); and a
//! dyed shulker box losing its colour to as much water as a bottle takes.
//! Cauldrons of an older world that hold a potion or dyed water are left
//! alone: potions and dyes are not here yet.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use zuri_nbt::{NBTTag, tag};

use super::{Click, actor, centre, exchange, level_event, sound, store_actor};
use crate::item::ItemStack;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;

const TEMPLATE: &str = "minecraft:cauldron";
const LEVEL: &str = "fill_level";
const LIQUID: &str = "cauldron_liquid";
const FULL: i32 = 6;
/// Levels in a bottle.
const BOTTLE: i32 = 2;
/// The colour the events carry for a cauldron without potion or dye.
const PLAIN_COLOUR: i32 = -1_087_090_343;

const BUCKET: &str = "minecraft:bucket";
const GLASS_BOTTLE: &str = "minecraft:glass_bottle";
/// With aux value 0, a water bottle.
const POTION: &str = "minecraft:potion";

const EXPLODE: i32 = 3501;
/// Mojang's published event for washing armour, for want of one for boxes.
const CLEAN: i32 = 3503;
const FILL_WATER: i32 = 3506;
const TAKE_WATER: i32 = 3507;

/// A liquid with its bucket and the events of filling and taking a bucketful.
struct Liquid {
    name: &'static str,
    bucket: &'static str,
    fill: i32,
    take: i32,
}

static LIQUIDS: [Liquid; 3] = [
    Liquid {
        name: "water",
        bucket: "minecraft:water_bucket",
        fill: FILL_WATER,
        take: TAKE_WATER,
    },
    Liquid {
        name: "lava",
        bucket: "minecraft:lava_bucket",
        fill: 3512,
        take: 3513,
    },
    Liquid {
        name: "powder_snow",
        bucket: "minecraft:powder_snow_bucket",
        fill: 3514,
        take: 3515,
    },
];

/// Whether the actor says the cauldron holds a potion or dyed water.
fn is_mixed(actor: &tag::Compound) -> bool {
    matches!(actor.0.get("PotionId"), Some(NBTTag::Short(id)) if id.0 >= 0)
        || actor.0.contains_key("CustomColor")
}

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    let held = click.held.as_ref()?;
    let level = click.int(LEVEL);
    if let Some(washed) = crate::server::game::containers::washed(world, held) {
        return wash(world, click, level, washed);
    }
    let holds = match click.block.state_value(click.state, LIQUID) {
        Some(StateValue::Str(name)) if level > 0 => {
            LIQUIDS.iter().find(|liquid| liquid.name == name)
        }
        _ => None,
    };
    let poured = LIQUIDS
        .iter()
        .find(|liquid| liquid.bucket == held.item_id());
    let water_bottle = held.item_id() == POTION && held.damage == 0;
    let takes = matches!(held.item_id(), BUCKET | GLASS_BOTTLE);
    if poured.is_none() && !water_bottle && !takes {
        return None;
    }
    if level > 0 && is_mixed(&actor(world, click.pos, TEMPLATE)?) {
        return Some(false);
    }
    let water = &LIQUIDS[0];
    let in_water = holds.is_none_or(|liquid| liquid.name == water.name);
    // What the cauldron holds next, the event, and what the player gets back.
    let (next, event, back) = if let Some(liquid) = poured {
        if holds.is_some_and(|other| other.name != liquid.name) {
            ((water, 0), EXPLODE, BUCKET)
        } else {
            ((liquid, FULL), liquid.fill, BUCKET)
        }
    } else if water_bottle {
        if !in_water {
            ((water, 0), EXPLODE, GLASS_BOTTLE)
        } else if level >= FULL {
            return Some(false);
        } else {
            let level = (level + BOTTLE).min(FULL);
            ((water, level), FILL_WATER, GLASS_BOTTLE)
        }
    } else if held.item_id() == BUCKET {
        match holds {
            Some(liquid) if level >= FULL => ((water, 0), liquid.take, liquid.bucket),
            _ => return Some(false),
        }
    } else if in_water && level >= BOTTLE {
        ((water, level - BOTTLE), TAKE_WATER, POTION)
    } else {
        return Some(false);
    };
    let back: ItemStack = crate::server::game::world_stack(world, back, 1)?;
    set_contents(world, click, next);
    let over = 0.375 + 0.125 * f64::from(level.max(next.1));
    let at = click.pos.as_dvec3() + DVec3::new(0.5, over, 0.5);
    level_event(world, at, event, PLAIN_COLOUR);
    if back.item_id() == POTION {
        sound(world, centre(click.pos), "bottle.fill", -1);
    }
    exchange(world, click.player, Some(back));
    Some(true)
}

/// Water washes the colour off a dyed shulker box; `None` without enough of it
/// (the box is then placed against the cauldron).
fn wash(world: &mut World, click: &Click, level: i32, washed: ItemStack) -> Option<bool> {
    let water = &LIQUIDS[0];
    let holds_water = matches!(
        click.block.state_value(click.state, LIQUID),
        Some(StateValue::Str(name)) if name == water.name
    );
    if !holds_water || level < BOTTLE {
        return None;
    }
    if is_mixed(&actor(world, click.pos, TEMPLATE)?) {
        return Some(false);
    }
    set_contents(world, click, (water, level - BOTTLE));
    let over = 0.375 + 0.125 * f64::from(level);
    let at = click.pos.as_dvec3() + DVec3::new(0.5, over, 0.5);
    level_event(world, at, CLEAN, PLAIN_COLOUR);
    exchange(world, click.player, Some(washed));
    Some(true)
}

fn set_contents(world: &mut World, click: &Click, (liquid, level): (&Liquid, i32)) {
    let pos: IVec3 = click.pos;
    let next = click
        .block
        .with_state_value(click.state, LEVEL, StateValue::Int(level))
        .and_then(|state| {
            click
                .block
                .with_state_value(state, LIQUID, StateValue::Str(liquid.name))
        });
    if let Some(next) = next.filter(|next| *next != click.state) {
        set_block(world, pos, next, false);
    }
    if let Some(actor) = actor(world, pos, TEMPLATE) {
        store_actor(world, pos, actor);
    }
}
