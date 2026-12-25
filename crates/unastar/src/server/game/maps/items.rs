//! Map items, and what a cartography table makes of them.
//!
//! A filled map names its map in `map_uuid`. BDS 1.26.51 gives the first map a
//! player starts `map_name_index` 1 besides (`stations/testdata/
//! bds-cartography.jsonl`), and `/give` only a `map_uuid`
//! (`command/exec/testdata/bds-give.json`).

use unastar_data::structure_names;
use zuri_nbt::{NBTTag, tag};

use super::data::{MAX_SCALE, MapData, Maps};
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, with_item_tag};
use crate::registry::ItemRegistry;
use crate::registry::item::ItemType;
use crate::server::game::block_actors::{byte, int, long};

const MAP_ID: &str = "map_uuid";
const NAME_INDEX: &str = "map_name_index";
/// Set on a map that shows where players are.
const SHOWS_PLAYERS: &str = "map_display_players";
/// The data value of the map items that show players, empty and filled.
const LOCATOR: i16 = 2;

/// The items of maps and of the cartography table.
#[derive(Debug, Clone)]
pub struct MapItems {
    empty: ItemType,
    filled: ItemType,
    paper: ItemType,
    pane: ItemType,
    compass: ItemType,
}

/// The map a filled map item shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    pub id: i64,
    /// Whether it marks where players are.
    pub players: bool,
}

/// What `stack` shows, if it is a filled map with an id.
pub fn shown(stack: &ItemStack) -> Option<Shown> {
    if stack.item_id() != FILLED {
        return None;
    }
    let tag = item_tag(stack)?;
    let Some(NBTTag::Long(id)) = tag.0.get(MAP_ID) else {
        return None;
    };
    let marked = matches!(tag.0.get(SHOWS_PLAYERS), Some(NBTTag::Byte(on)) if on.0 != 0);
    let explorer = structure_names::destination(stack.damage).is_some();
    Some(Shown {
        id: id.0,
        players: marked || explorer,
    })
}

/// `stack` with `value` as `key` of its user data.
fn with(stack: &ItemStack, key: &str, value: NBTTag) -> ItemStack {
    let mut tag = item_tag(stack).unwrap_or_default();
    tag.0.insert(key.to_owned(), value);
    with_item_tag(stack, tag)
}

/// `stack`, a filled map, showing the map `id`.
pub fn with_map(stack: &ItemStack, id: i64) -> ItemStack {
    with(stack, MAP_ID, long(id))
}

const EMPTY: &str = "minecraft:empty_map";
pub const FILLED: &str = "minecraft:filled_map";

/// A map a cartography table made, with its id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewMap {
    ZoomedOut { from: i64, id: i64 },
    Locked { from: i64, id: i64 },
}

impl NewMap {
    /// The map and its id, unless the one it is made from is gone.
    pub fn data(self, maps: &Maps) -> Option<(i64, MapData)> {
        Some(match self {
            Self::ZoomedOut { from, id } => (id, maps.get(from)?.zoomed_out(from)),
            Self::Locked { from, id } => (id, maps.get(from)?.locked_copy(from)),
        })
    }
}

impl MapItems {
    /// The items, or the name of the first one `items` does not have.
    pub fn resolve(items: &ItemRegistry) -> Result<Self, &'static str> {
        let item = |name| items.item_type(name).ok_or(name);
        Ok(Self {
            empty: item(EMPTY)?,
            filled: item(FILLED)?,
            paper: item("minecraft:paper")?,
            pane: item("minecraft:glass_pane")?,
            compass: item("minecraft:compass")?,
        })
    }

    pub fn is_empty_map(&self, stack: &ItemStack) -> bool {
        is(stack, &self.empty)
    }

    /// The filled map an `empty` one becomes: the `index`th since the server
    /// started.
    pub fn started(&self, empty: &ItemStack, id: i64, index: i32) -> ItemStack {
        let map = with(
            &with_map(&ItemStack::new(self.filled.clone(), 1), id),
            NAME_INDEX,
            int(index),
        );
        if empty.damage == LOCATOR {
            showing_players(&map)
        } else {
            map
        }
    }

    /// What a cartography table makes of one `map` and one `material`, and the
    /// map it starts for that:
    ///
    /// - an empty map: a second copy of the same map;
    /// - paper: the map one step further out, blank;
    /// - a glass pane: a copy that never changes;
    /// - a compass: the same map, showing its players.
    ///
    /// `None` for anything else, for a map that is not there, a locked one
    /// or one whose place is still looked for (which can only be copied), and an
    /// explorer map or one that is furthest out already with paper.
    pub fn worked(
        &self,
        map: &ItemStack,
        material: &ItemStack,
        maps: &Maps,
    ) -> Option<(ItemStack, Option<NewMap>)> {
        let Shown { id: from, players } = shown(map)?;
        let data = maps.get(from)?;
        let one = map.clone().with_count(1);
        if self.is_empty_map(material) {
            return Some((one.with_count(2), None));
        }
        if data.locked || data.leads_to.is_some() {
            return None;
        }
        if is(material, &self.compass) {
            return (!players).then(|| (showing_players(&one), None));
        }
        let id = maps.free_id();
        let made = with_map(&one, id);
        if is(material, &self.pane) {
            let locked = made.with_damage(structure_names::LOCKED_MAP_DATA);
            return Some((locked, Some(NewMap::Locked { from, id })));
        }
        // An explorer map keeps its place.
        let can_grow = data.scale < MAX_SCALE && data.destination.is_none();
        (is(material, &self.paper) && can_grow)
            .then_some((made, Some(NewMap::ZoomedOut { from, id })))
    }
}

impl MapItems {
    /// What a crafting grid makes of one filled map and one of each other item
    /// in it: a copy for each empty map, what a cartography table makes with a
    /// compass, and with paper all around the map what it makes with paper.
    pub fn worked_in_grid(
        &self,
        grid: &[&ItemStack],
        maps: &Maps,
    ) -> Option<(ItemStack, Option<NewMap>)> {
        let mut filled = grid.iter().filter(|stack| is(stack, &self.filled));
        let (map, None) = (filled.next()?, filled.next()) else {
            return None;
        };
        let others: Vec<&ItemStack> = grid
            .iter()
            .copied()
            .filter(|stack| !stack.is_empty() && !is(stack, &self.filled))
            .collect();
        let first = others.first()?;
        let copies = u8::try_from(others.len()).ok()?;
        if others.iter().all(|stack| self.is_empty_map(stack)) {
            let (copy, _) = self.worked(map, first, maps)?;
            return Some((copy.with_count(copies + 1), None));
        }
        let paper = others.iter().all(|stack| is(stack, &self.paper));
        let around = paper && copies == 8 && is(grid[4], &self.filled);
        let marked = copies == 1 && is(first, &self.compass);
        (around || marked).then(|| self.worked(map, first, maps))?
    }
}

fn is(stack: &ItemStack, item: &ItemType) -> bool {
    stack.item().is_some_and(|entry| entry.id == item.id)
}

/// `map` as the item that shows where players are.
fn showing_players(map: &ItemStack) -> ItemStack {
    with(map, SHOWS_PLAYERS, byte(1)).with_damage(LOCATOR)
}

/// `filled`, a fresh filled map, as the explorer map with data value `data` and
/// the id its map will have.
pub fn explorer(filled: &ItemStack, data: i16, id: i64) -> ItemStack {
    with(&with_map(filled, id), SHOWS_PLAYERS, byte(1)).with_damage(data)
}
