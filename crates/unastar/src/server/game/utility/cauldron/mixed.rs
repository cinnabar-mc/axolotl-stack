//! Potions and dyes in a cauldron, and what is dipped into it.
//!
//! The actor says what is mixed into the water: `PotionId` and `PotionType`, both -1
//! in the one BDS 1.26.51 gives, or `CustomColor`. The rest is public reference
//! (minecraft.wiki "Cauldron"), not captured, the events' numbers the protocol's:
//!
//! - a bottle of a potion is two levels; the same potion goes on top, any other or
//!   water makes it all vanish, and a glass bottle takes the potion out again;
//! - arrows get a potion's tip: 16, 32 or a stack for one, two or three bottles;
//! - a dye colours the water, a second one mixes evenly with what is there;
//! - leather armour takes the colour of dyed water; clear water washes it off
//!   again, and the top pattern off a banner and the dye off a shulker box, each for
//!   a level.

use bevy_ecs::prelude::*;
use zuri_nbt::{NBTTag, tag};

use super::{BOTTLE, BUCKET, EXPLODE, FULL, GLASS_BOTTLE, LIQUIDS, PLAIN_COLOUR, POTION, TEMPLATE};
use crate::entity::components::{GameMode, MainInventory};
use crate::entity::projectile::potion::splash_colour;
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, try_with_item_tag};
use crate::server::game::utility::{Click, actor, centre, sound, store_actor};
use crate::server::game::{block_actors, item_use, signs, world_stack};

const WATER_BUCKET: &str = "minecraft:water_bucket";
const ARROW: &str = "minecraft:arrow";
const BANNER: &str = "minecraft:banner";
const UNDYED_BOX: &str = "minecraft:undyed_shulker_box";
/// The bottles of a potion, by `PotionType`.
const BOTTLES: [&str; 3] = [
    POTION,
    "minecraft:splash_potion",
    "minecraft:lingering_potion",
];
/// The highest data value of a potion.
const LAST_POTION: i16 = 46;
/// Arrows that one, two and three bottles tip.
const TIPPED: [u8; 3] = [16, 32, 64];
/// The colour of an item, ARGB.
const CUSTOM_COLOUR: &str = "customColor";

const DYE_ARMOUR: i32 = 3502;
const CLEAN_ARMOUR: i32 = 3503;
const FILL_POTION: i32 = 3504;
const TAKE_POTION: i32 = 3505;
const ADD_DYE: i32 = 3508;
const CLEAN_BANNER: i32 = 3509;

/// What is in the water.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mix {
    Clear,
    Potion { id: i16, kind: usize },
    Dyed(i32),
}

impl Mix {
    fn of(actor: &tag::Compound) -> Self {
        let short = |key: &str| match actor.0.get(key) {
            Some(NBTTag::Short(value)) => value.0,
            _ => -1,
        };
        if let Some(NBTTag::Int(colour)) = actor.0.get("CustomColor") {
            return Self::Dyed(colour.0);
        }
        let id = short("PotionId");
        if id < 0 {
            return Self::Clear;
        }
        let kind = usize::try_from(short("PotionType")).unwrap_or(0);
        let kind = kind.min(BOTTLES.len() - 1);
        Self::Potion {
            id: id.min(LAST_POTION),
            kind,
        }
    }

    pub(super) fn put(self, actor: &mut tag::Compound) {
        let (id, kind) = match self {
            Self::Potion { id, kind } => (id, kind as i16),
            _ => (-1, -1),
        };
        for (key, value) in [("PotionId", id), ("PotionType", kind)] {
            let value = NBTTag::Short(tag::Short(value));
            actor.0.insert(key.to_owned(), value);
        }
        match self {
            Self::Dyed(colour) => {
                let colour = block_actors::int(colour);
                actor.0.insert("CustomColor".to_owned(), colour);
            }
            _ => {
                actor.0.remove("CustomColor");
            }
        }
    }

    fn colour(self) -> i32 {
        match self {
            Self::Clear => PLAIN_COLOUR,
            Self::Potion { id, .. } => splash_colour(id),
            Self::Dyed(colour) => colour,
        }
    }
}

/// Whether the cauldron at `pos` has a potion or dye in it: rain adds nothing to that
/// here, since a level more would be water.
pub(crate) fn is_mixed(world: &World, pos: glam::IVec3) -> bool {
    block_actors::read(world, pos).is_some_and(|actor| Mix::of(&actor) != Mix::Clear)
}

/// Half of each colour.
fn blend(one: i32, other: i32) -> i32 {
    let (one, other) = (one.to_be_bytes(), other.to_be_bytes());
    let half = |i: usize| u8::midpoint(one[i], other[i]);
    i32::from_be_bytes([0xff, half(1), half(2), half(3)])
}

/// What a click does: the water after it, the event with its colour, and how many of
/// the held stack become `back`.
struct Deed {
    level: i32,
    mix: Mix,
    event: i32,
    colour: i32,
    used: u8,
    back: ItemStack,
}

/// A click with something that is mixed into water, or on water with something in
/// it, which stands at `level`; `None` when the plain liquids' rules go on.
pub(super) fn used(world: &mut World, click: &Click, level: i32, water: bool) -> Option<bool> {
    let held = click.held.as_ref()?;
    let mix = if level > 0 {
        Mix::of(&actor(world, click.pos, TEMPLATE)?)
    } else {
        Mix::Clear
    };
    let deed = match deed(world, held, mix, level, water)? {
        Some(deed) => deed,
        None => return Some(false),
    };
    super::set_contents(world, click, (&LIQUIDS[0], deed.level));
    if let Some(mut actor) = block_actors::default_compound(TEMPLATE, click.pos) {
        deed.mix.put(&mut actor);
        store_actor(world, click.pos, actor);
    }
    super::announce(
        world,
        click.pos,
        level.max(deed.level),
        deed.event,
        deed.colour,
    );
    if held.item_id() == GLASS_BOTTLE {
        sound(world, centre(click.pos), "bottle.fill", -1);
    }
    turn(world, click.player, deed.used, deed.back);
    Some(true)
}

/// What the held stack does; `Some(None)` when it is one of this module's and does
/// nothing now.
fn deed(
    world: &World,
    held: &ItemStack,
    mix: Mix,
    level: i32,
    water: bool,
) -> Option<Option<Deed>> {
    let item = held.item_id();
    let give = |item: &str| world_stack(world, item, 1);
    let deed = |level, mix: Mix, event, back| Deed {
        level,
        mix,
        event,
        colour: mix.colour(),
        used: 1,
        back,
    };
    let vanish = |back| deed(0, Mix::Clear, EXPLODE, back);
    if let Some(kind) = BOTTLES.iter().position(|bottle| *bottle == item)
        && !(kind == 0 && held.damage == 0)
    {
        if !(0..=LAST_POTION).contains(&held.damage) {
            return Some(None);
        }
        let poured = Mix::Potion {
            id: held.damage,
            kind,
        };
        let bottle = give(GLASS_BOTTLE)?;
        return Some(if level == 0 || (water && mix == poured) {
            let next = (level + BOTTLE).min(FULL);
            (level < FULL).then(|| deed(next, poured, FILL_POTION, bottle))
        } else {
            Some(vanish(bottle))
        });
    }
    if !water || level == 0 {
        return None;
    }
    if let Some(done) = dipped(world, held, mix) {
        let (event, back) = done?;
        let after = if level > 1 { mix } else { Mix::Clear };
        return Some(Some(Deed {
            colour: mix.colour(),
            ..deed(level - 1, after, event, back)
        }));
    }
    if let Some(dye) = dye(item) {
        let mixed = match mix {
            Mix::Clear => dye,
            Mix::Dyed(colour) => blend(colour, dye),
            Mix::Potion { .. } => return Some(None),
        };
        let nothing = ItemStack::empty();
        return Some(Some(deed(level, Mix::Dyed(mixed), ADD_DYE, nothing)));
    }
    match (item, mix) {
        (_, Mix::Clear) => None,
        (GLASS_BOTTLE, Mix::Potion { id, kind }) if level >= BOTTLE => {
            let left = level - BOTTLE;
            let after = if left > 0 { mix } else { Mix::Clear };
            Some(Some(Deed {
                colour: mix.colour(),
                ..deed(
                    left,
                    after,
                    TAKE_POTION,
                    give(BOTTLES[kind])?.with_damage(id),
                )
            }))
        }
        (ARROW, Mix::Potion { id, .. }) if held.damage == 0 && id > 0 && level >= BOTTLE => {
            let there = usize::try_from(level / BOTTLE).ok()?.min(TIPPED.len());
            let bottles = (1..=there)
                .find(|bottles| TIPPED[bottles - 1] >= held.count)
                .unwrap_or(there);
            let used = held.count.min(TIPPED[bottles - 1]);
            let left = level - bottles as i32 * BOTTLE;
            let after = if left > 0 { mix } else { Mix::Clear };
            // An arrow's data value is one more than its potion's.
            let tipped = held.clone().with_count(used).with_damage(id + 1);
            Some(Some(Deed {
                colour: mix.colour(),
                used,
                ..deed(left, after, TAKE_POTION, tipped)
            }))
        }
        (POTION | WATER_BUCKET, Mix::Potion { .. }) => {
            let empty = if item == POTION { GLASS_BOTTLE } else { BUCKET };
            Some(Some(vanish(give(empty)?)))
        }
        (POTION, Mix::Dyed(_)) => {
            let next = (level + BOTTLE).min(FULL);
            let bottle = give(GLASS_BOTTLE)?;
            Some((level < FULL).then(|| deed(next, mix, super::FILL_WATER, bottle)))
        }
        // Fresh water, lava and snow go by the plain liquids' rules.
        (GLASS_BOTTLE | BUCKET | ARROW, _) => Some(None),
        _ => None,
    }
}

/// `held` is dipped into the water: the event and what comes out; `None` for an item
/// that is not, `Some(None)` for one that cannot be written.
fn dipped(world: &World, held: &ItemStack, mix: Mix) -> Option<Option<(i32, ItemStack)>> {
    let item = held.item_id();
    let one = held.clone().with_count(1).with_net_id(0);
    let is_box = item != UNDYED_BOX && crate::block_entity::is_shulker_box(item);
    if is_box && mix == Mix::Clear {
        let plain =
            world_stack(world, UNDYED_BOX, 1).map(|plain| plain.with_raw_nbt(held.nbt().cloned()));
        return Some(plain.map(|plain| (CLEAN_ARMOUR, plain)));
    }
    let mut data = item_tag(held).unwrap_or_default();
    let leather = item.starts_with("minecraft:leather_") || item == "minecraft:wolf_armor";
    let event = match mix {
        Mix::Dyed(colour) if leather => {
            let colour = block_actors::int(colour);
            data.0.insert(CUSTOM_COLOUR.to_owned(), colour);
            DYE_ARMOUR
        }
        Mix::Clear if leather => {
            data.0.remove(CUSTOM_COLOUR)?;
            CLEAN_ARMOUR
        }
        Mix::Clear if item == BANNER => {
            let Some(NBTTag::List(patterns)) = data.0.get_mut("Patterns") else {
                return None;
            };
            patterns.0.pop()?;
            if patterns.0.is_empty() {
                data.0.remove("Patterns");
            }
            CLEAN_BANNER
        }
        _ => return None,
    };
    let washed = try_with_item_tag(&one, &data).ok();
    Some(washed.map(|washed| (event, washed)))
}

/// The colour a dye gives water. Black is that of a black firework star; a sign's
/// text is darker.
fn dye(item: &str) -> Option<i32> {
    match item {
        "minecraft:black_dye" => Some(0xff1d_1d21_u32 as i32),
        _ => signs::dye_color(item),
    }
}

/// `count` of what `player` holds become `back`. In creative only a stack that
/// changes whole does, unless it is used up.
fn turn(world: &mut World, player: Entity, count: u8, back: ItemStack) {
    let Some((slot, stack)) = item_use::held(world, player) else {
        return;
    };
    let creative = world.get::<GameMode>(player) == Some(&GameMode::Creative);
    let vessel = |stack: &ItemStack| matches!(stack.item_id(), GLASS_BOTTLE | BUCKET);
    let same = !back.is_empty() && !vessel(&back) && !vessel(&stack);
    if stack.count < count || (creative && !(same && stack.count == count)) {
        return;
    }
    let rest = stack.grow(-i16::from(count));
    let (kept, given) = if rest.is_empty() {
        (back, ItemStack::empty())
    } else {
        (rest, back)
    };
    if let Some(mut inventory) = world.get_mut::<MainInventory>(player) {
        let _ = inventory.0.set_item(usize::from(slot), kept);
    }
    if !given.is_empty() {
        item_use::give_or_drop(world, player, given);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_mix_evenly_and_stay_solid() {
        let (white, black) = (-1, 0xff00_0000_u32 as i32);
        assert_eq!(blend(white, black) as u32, 0xff7f_7f7f);
        assert_eq!(blend(white, white), white);
    }

    #[test]
    fn the_actor_keeps_what_is_in_the_water() {
        let mut actor = tag::Compound::default();
        for mix in [
            Mix::Potion { id: 21, kind: 1 },
            Mix::Dyed(7),
            Mix::Potion { id: 5, kind: 2 },
            Mix::Clear,
        ] {
            mix.put(&mut actor);
            assert_eq!(Mix::of(&actor), mix);
        }
    }
}
