//! Maps to a structure: the treasure maps of chests and the explorer maps a
//! cartographer sells.
//!
//! A chest, or the first look at a trader's offers, makes the item and a blank map that remembers where it is
//! to lead ([`MapData::leads_to`]); it is saved like every map, so a restart
//! loses nothing. The place is looked for when a player first sees the map,
//! beside the ticks ([`crate::world::search`]), from where that player is: the
//! nearest one in a chunk nobody was in yet, as Java looks for them. When there is
//! none the map becomes a plain one of the place it was opened at.
//!
//! The map starts with an outline of the waters around the place, from the
//! biomes. Its scale and its look follow public reference (minecraft.wiki,
//! "Explorer Map"); no map of BDS was compared.

use std::collections::HashSet;
use std::sync::{Arc, LazyLock};

use bevy_ecs::prelude::{Entity, World};
use glam::DVec3;
use jolyne::valentine::types::EnumsMapDecorationType as Icon;
use unastar_data::map_colors::{self, Paint};
use unastar_data::structure_names::{self, MapIcon};

use super::around;
use super::data::{Column, Destination, MapData, Maps, SIDE, Sought, pixel};
use super::items::{self, FILLED};
use super::watch::{Markers, Watch};
use crate::entity::components::Position;
use crate::item::ItemStack;
use crate::world::search::{self, Reach, Survey};

/// Explorer maps whose place is looked for at once, so that a wall of them leaves
/// room for other searches.
const MOST_SOUGHT: usize = 8;
/// Ticks before a search that never answered is tried again.
const RETRY_TICKS: u64 = 1200;
/// A pixel is four blocks.
const SCALE: u8 = 2;

fn icon(icon: MapIcon) -> Icon {
    match icon {
        MapIcon::Monument => Icon::Monument,
        MapIcon::Mansion => Icon::Mansion,
        MapIcon::Treasure => Icon::Xwhite,
        MapIcon::VillageSnowy => Icon::Villagesnowy,
        MapIcon::VillageTaiga => Icon::Villagetaiga,
        MapIcon::VillagePlains => Icon::Villageplains,
        MapIcon::VillageSavanna => Icon::Villagesavanna,
        MapIcon::VillageDesert => Icon::Villagedesert,
        MapIcon::JungleTemple => Icon::Jungletemple,
        MapIcon::WitchHut => Icon::Witchhut,
        MapIcon::TrialChambers => Icon::Trialchambers,
        MapIcon::AbandonedCamp => Icon::Abandonedcamp,
        MapIcon::AncientCity => Icon::Buriedancientcity,
        MapIcon::Mineshaft => Icon::Buriedmineshaft,
        MapIcon::DesertPyramid => Icon::Desertpyramid,
        MapIcon::WarmOceanRuins => Icon::Warmoceanruins,
    }
}

/// Whether [`explorer_map`] can make a map to `destination` in this world.
pub(crate) fn leads_somewhere(world: &World, destination: &str) -> bool {
    structure_names::map(destination).is_some() && search::makes(world, destination)
}

/// A map to the nearest `destination` (an `exploration_map` function's), for a
/// chest or a trade; `None` in a world whose generator does not make it.
pub(crate) fn explorer_map(world: &World, destination: &str) -> Option<ItemStack> {
    let map = structure_names::map(destination)?;
    if !search::makes(world, destination) {
        return None;
    }
    let filled = crate::server::game::world_stack(world, FILLED, 1)?;
    let mut blank = around(world, DVec3::ZERO);
    blank.leads_to = Some(destination.to_owned());
    let id = world.get_resource::<Maps>()?.promise(blank);
    Some(items::explorer(&filled, map.data, id))
}

/// The item of a map to `destination` before there is a map: what a trader offers until
/// somebody looks at its offers. It costs no record.
pub(crate) fn unmade(world: &World, destination: &str) -> Option<ItemStack> {
    let map = structure_names::map(destination)?;
    let filled = crate::server::game::world_stack(world, FILLED, 1)?;
    Some(filled.with_damage(map.data))
}

/// Where `stack` is to lead, if it is an explorer map that is not made yet.
pub(crate) fn unmade_leads_to(stack: &ItemStack) -> Option<&'static str> {
    if stack.item_id() != FILLED || items::shown(stack).is_some() {
        return None;
    }
    structure_names::destination(stack.damage)
}

/// `player` sees map `id`: when it is an explorer map nobody saw before, look for
/// the place it leads to. While too many are looked for it is tried again the next
/// time the map is seen.
pub(super) fn seek(world: &mut World, player: Entity, id: i64) {
    let Some(maps) = world.get_resource::<Maps>() else {
        return;
    };
    let Some(name) = maps.get(id).and_then(|map| map.leads_to.clone()) else {
        return;
    };
    let tick = super::now(world);
    let runs = |sought: &Sought| sought.search.strong_count() > 0;
    let lately = |sought: &Sought| tick.saturating_sub(sought.since) < RETRY_TICKS;
    let running = maps.sought.values().filter(|sought| runs(sought)).count();
    let waits = |sought| runs(sought) || lately(sought);
    if maps.sought.get(&id).is_some_and(waits) || running >= MOST_SOUGHT {
        return;
    }
    let Some(at) = world.get::<Position>(player).map(|position| position.0) else {
        return;
    };
    let mark = structure_names::map(&name).map(|map| icon(map.icon));
    // What the map is when there is no such place.
    let plain = around(world, at);
    let from = (at.x.floor() as i32, at.z.floor() as i32);
    let dimension = plain.dimension;
    let work = move |survey: &Survey| {
        let (x, z) = survey.structure(&name, from, Reach::Unexplored)?;
        let mut map = MapData::around(x, z, SCALE, dimension);
        map.destination = Some(Destination {
            icon: mark?,
            block: [x, z],
        });
        sketch(&mut map, |x, z| {
            let biome = survey.surface_biome(x, z);
            biome.is_some_and(|biome| WATERS.contains(&biome))
        });
        Some(map)
    };
    let answers = Arc::new(());
    let search = Arc::downgrade(&answers);
    let then = move |world: &mut World, found: Option<MapData>| {
        // Until here, or until this is dropped without being called.
        drop(answers);
        let tick = super::now(world);
        let mut maps = world.get_resource_or_init::<Maps>();
        maps.sought.remove(&id);
        maps.replace(id, found.unwrap_or(plain), tick);
        world.get_resource_or_init::<Watch>().changed(id);
        world.get_resource_or_init::<Markers>().stale.insert(id);
    };
    // For the map, not for the player: it must end when the player leaves.
    match search::run(world, None, Reach::Unexplored, work, then) {
        Ok(Some((found, then))) => then(world, found),
        Ok(None) => {
            let since = tick;
            let mut maps = world.get_resource_or_init::<Maps>();
            let known = |sought: &Sought| tick.saturating_sub(sought.since) < RETRY_TICKS;
            maps.sought
                .retain(|_, sought| sought.search.strong_count() > 0 || known(sought));
            maps.sought.insert(id, Sought { search, since });
        }
        Err(search::Busy) => {}
    }
}

/// The biomes a map outlines.
static WATERS: LazyLock<HashSet<u32>> = LazyLock::new(|| {
    unastar_data::biomes::iter()
        .filter(|biome| {
            let mut tags = biome.tags.iter();
            tags.any(|tag| tag == "ocean" || tag == "river")
        })
        .map(|biome| biome.id)
        .collect()
});

/// The map colour of a block that has one.
fn color_of(block: &str) -> Option<u32> {
    let state = unastar_data::blocks::get(block)?.default_state_id;
    match map_colors::of(state) {
        Paint::Color(color) => Some(pixel(color)),
        Paint::Clear | Paint::Tint(_) => None,
    }
}

/// Outline the waters on `map`: every other row of a water in orange, its shore
/// in brown, the land left blank.
fn sketch(map: &mut MapData, is_water: impl Fn(i32, i32) -> bool) {
    let side = SIDE as i32;
    let block = |at: i32, center: i32| center + (at - side / 2) * map.blocks_per_pixel();
    let [center_x, center_z] = map.center;
    let water: Vec<bool> = (0..side * side)
        .map(|at| is_water(block(at % side, center_x), block(at / side, center_z)))
        .collect();
    let wet = |x: i32, z: i32| {
        (0..side).contains(&x) && (0..side).contains(&z) && water[(z * side + x) as usize]
    };
    let (sea, shore) = (
        color_of("minecraft:orange_wool"),
        color_of("minecraft:brown_wool"),
    );
    let color = |x: i32, z: i32| {
        if wet(x, z) {
            return sea.filter(|_| z % 2 == 0);
        }
        let near = (-1..=1).any(|dx| (-1..=1).any(|dz| wet(x + dx, z + dz)));
        shore.filter(|_| near)
    };
    let columns: Vec<Column> = (0..side)
        .map(|x| std::array::from_fn(|z| color(x, z as i32)))
        .collect();
    for (x, column) in columns.iter().enumerate() {
        map.draw(x, column);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sketch_outlines_the_water() {
        let mut map = MapData::around(0, 0, SCALE, 0);
        let coast = map.center[0];
        sketch(&mut map, |x, _| x >= coast);
        let at = |x: usize, z: usize| map.pixels()[z * SIDE + x];
        let (orange, brown) = (pixel(0xd87f33), pixel(0x664c33));
        assert_eq!([at(64, 10), at(64, 11)], [orange, 0], "water in rows");
        assert_eq!([at(63, 10), at(63, 11)], [brown, brown], "its shore");
        assert_eq!(at(62, 10), 0, "land");
    }
}
