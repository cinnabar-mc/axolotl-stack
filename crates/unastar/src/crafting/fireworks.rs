//! Firework stars and rockets in the crafting grid.
//!
//! BDS advertises a recipe row for each star of one dye and each rocket of one
//! gunpowder with at most one plain star, and one multi recipe for all others.
//! The rows are captured, results included, and say here what number and colour
//! each dye has. What the multi recipe makes is public reference (Minecraft
//! Wiki "Firework Rocket" and "Firework Star", Bedrock Edition): a gunpowder,
//! up to eight dyes and optionally a shape, glowstone dust and a diamond make a
//! star, a star and dyes the same star with fade colours, a paper, one to three
//! gunpowder and any stars three rockets.

use std::collections::HashMap;

use jolyne::valentine::CraftingDataPacket;
use unastar_data::fireworks::star_items;
use zuri_nbt::{NBTTag, tag};

use super::special::Made;
use crate::entity::projectile::firework::{
    Fireworks as Rocket, MAX_DYES, MAX_FLIGHT, MAX_STARS, Star,
};
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, try_with_item_tag};
use crate::registry::ItemRegistry;
use crate::registry::item::ItemType;

/// Rockets a craft makes, as in the captured rows.
const ROCKETS: u8 = 3;

/// A dye's number in a star and its colour (ARGB).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dye {
    number: u8,
    colour: i32,
}

/// What an item does in a firework grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Paper,
    Gunpowder,
    Star,
    Dye(Dye),
    Shape(u8),
    Flicker,
    Trail,
}

#[derive(Debug)]
pub struct Fireworks {
    star: ItemType,
    rocket: ItemType,
    /// By item network id.
    roles: HashMap<i32, Role>,
}

/// Everything in one grid.
#[derive(Default)]
struct Grid<'a> {
    paper: usize,
    gunpowder: usize,
    stars: Vec<&'a ItemStack>,
    dyes: Vec<Dye>,
    shapes: Vec<u8>,
    flicker: usize,
    trail: usize,
}

impl Fireworks {
    pub fn of(packet: &CraftingDataPacket, items: &ItemRegistry) -> Option<Self> {
        let star = items.item_type("minecraft:firework_star")?;
        let rocket = items.item_type("minecraft:firework_rocket")?;
        let id = |name: &str| items.get_by_name(name).map(|item| item.network_id());
        let gunpowder = id("minecraft:gunpowder")?;
        let mut roles = HashMap::from([
            (id("minecraft:paper")?, Role::Paper),
            (gunpowder, Role::Gunpowder),
            (star.network_id(), Role::Star),
        ]);
        // The captured rows of one gunpowder and one dye.
        for recipe in &packet.shapeless_recipes {
            let ([one, other], [result]) = (&recipe.ingredients[..], &recipe.results[..]) else {
                continue;
            };
            if result.id != star.network_id() {
                continue;
            }
            let named = [one, other].map(|ingredient| {
                let [descriptor] = &ingredient.descriptor[..] else {
                    return None;
                };
                (&*descriptor.key == "name")
                    .then(|| id(&descriptor.value))
                    .flatten()
            });
            let dye = match named {
                [Some(a), Some(b)] if a == gunpowder => b,
                [Some(a), Some(b)] if b == gunpowder => a,
                _ => continue,
            };
            let made =
                ItemStack::new(star.clone(), 1).with_raw_nbt(Some(result.user_data_buffer.clone()));
            let made = item_tag(&made)?;
            let (Some(number), Some(NBTTag::Int(colour))) = (
                Star::of(&made).and_then(|star| star.dyes.first().copied()),
                made.0.get("customColor"),
            ) else {
                continue;
            };
            let colour = colour.0;
            roles.insert(dye, Role::Dye(Dye { number, colour }));
        }
        let effects = star_items();
        roles.insert(id(&effects.flicker)?, Role::Flicker);
        roles.insert(id(&effects.trail)?, Role::Trail);
        for (shape, givers) in &effects.shapes {
            for giver in givers {
                roles.insert(id(giver)?, Role::Shape(*shape));
            }
        }
        Some(Self {
            star,
            rocket,
            roles,
        })
    }

    /// What `crafts` crafts make of `grid`; `None` for anything but a star, a
    /// star with fade colours or rockets.
    pub fn make(&self, grid: &[&ItemStack], crafts: u8) -> Option<Made> {
        let mut found = Grid::default();
        let mut used = Vec::new();
        for (cell, stack) in grid.iter().enumerate() {
            if stack.is_empty() {
                continue;
            }
            if stack.count < crafts {
                return None;
            }
            match *self.roles.get(&stack.item()?.network_id())? {
                Role::Paper => found.paper += 1,
                Role::Gunpowder => found.gunpowder += 1,
                Role::Star => found.stars.push(stack),
                Role::Dye(dye) => found.dyes.push(dye),
                Role::Shape(shape) => found.shapes.push(shape),
                Role::Flicker => found.flicker += 1,
                Role::Trail => found.trail += 1,
            }
            used.push(cell);
        }
        let output = if found.paper > 0 {
            self.rockets(&found, crafts)?
        } else if found.stars.is_empty() {
            self.new_star(&found)?.with_count(crafts)
        } else {
            faded(&found)?.with_count(crafts)
        };
        Some(Made { output, used })
    }

    fn rockets(&self, grid: &Grid<'_>, crafts: u8) -> Option<ItemStack> {
        let flight = u8::try_from(grid.gunpowder).ok()?;
        let plain =
            grid.dyes.is_empty() && grid.shapes.is_empty() && grid.flicker + grid.trail == 0;
        if grid.paper != 1
            || !(1..=MAX_FLIGHT).contains(&flight)
            || grid.stars.len() > MAX_STARS
            || !plain
        {
            return None;
        }
        let stars = grid
            .stars
            .iter()
            .map(|star| Star::of(&item_tag(star)?))
            .collect::<Option<Vec<_>>>()?;
        let count = ROCKETS.checked_mul(crafts)?;
        let rocket = ItemStack::new(self.rocket.clone(), count);
        if count > rocket.max_stack_size() {
            return None;
        }
        let NBTTag::Compound(tag) = (Rocket { flight, stars }).tag() else {
            return None;
        };
        try_with_item_tag(&rocket, &tag).ok()
    }

    fn new_star(&self, grid: &Grid<'_>) -> Option<ItemStack> {
        if grid.gunpowder != 1
            || !(1..=MAX_DYES).contains(&grid.dyes.len())
            || grid.shapes.len() > 1
            || grid.flicker > 1
            || grid.trail > 1
        {
            return None;
        }
        let star = Star {
            dyes: grid.dyes.iter().map(|dye| dye.number).collect(),
            fade: Vec::new(),
            flicker: grid.flicker == 1,
            trail: grid.trail == 1,
            shape: grid.shapes.first().copied().unwrap_or(0),
        };
        let colour = NBTTag::Int(tag::Int(mean_colour(&grid.dyes)));
        let tag = tag::Compound(
            [
                ("FireworksItem".to_owned(), star.tag()),
                ("customColor".to_owned(), colour),
            ]
            .into_iter()
            .collect(),
        );
        // A star of one dye carries its number as data value (captured).
        let item =
            ItemStack::new(self.star.clone(), 1).with_damage(i16::from(grid.dyes.first()?.number));
        try_with_item_tag(&item, &tag).ok()
    }
}

/// The star of the grid with the grid's dyes as fade colours.
fn faded(grid: &Grid<'_>) -> Option<ItemStack> {
    let [star] = grid.stars[..] else {
        return None;
    };
    let only_dyes = grid.shapes.is_empty() && grid.gunpowder + grid.flicker + grid.trail == 0;
    if !only_dyes || !(1..=MAX_DYES).contains(&grid.dyes.len()) {
        return None;
    }
    let mut tag = item_tag(star)?;
    let faded = Star {
        fade: grid.dyes.iter().map(|dye| dye.number).collect(),
        ..Star::of(&tag)?
    };
    tag.0.insert("FireworksItem".to_owned(), faded.tag());
    try_with_item_tag(star, &tag).ok()
}

/// The mean of the dyes' colours, channel by channel, opaque.
fn mean_colour(dyes: &[Dye]) -> i32 {
    let mut sums = [0u32; 3];
    for dye in dyes {
        let [_, rgb @ ..] = dye.colour.to_be_bytes();
        for (sum, channel) in sums.iter_mut().zip(rgb) {
            *sum += u32::from(channel);
        }
    }
    let count = u32::try_from(dyes.len()).unwrap_or(1).max(1);
    let [r, g, b] = sums.map(|sum| u8::try_from(sum / count).unwrap_or(u8::MAX));
    i32::from_be_bytes([u8::MAX, r, g, b])
}
