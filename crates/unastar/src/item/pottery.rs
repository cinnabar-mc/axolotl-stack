//! The four sides of a decorated pot: what its item and its block actor keep of
//! them, and crafting one.
//!
//! The key `sherds`, its order (back, left, right, front) and the grid (one side in
//! the middle of each edge) follow public reference; no capture shows a pot with a
//! picture.

use zuri_nbt::{NBTTag, tag};

use super::ItemStack;
use super::enchant::{item_tag, with_item_tag};
use crate::crafting::special::Made;
use crate::registry::{BlockRegistry, ItemRegistry};

pub const POT: &str = "minecraft:decorated_pot";
/// The side without a picture.
pub const BRICK: &str = "minecraft:brick";
const SHERD: &str = "_pottery_sherd";
const SHERDS: &str = "sherds";
const SIDES: usize = 4;
/// The cells of a 3 x 3 grid that hold the sides, in their order.
const CELLS: [usize; SIDES] = [1, 3, 5, 7];

fn is_side(name: &str) -> bool {
    name == BRICK || name.ends_with(SHERD)
}

/// The four sherds `compound`, an item's tag or an actor, names; `None` when they
/// are not that, or all bricks, which is a plain pot. A client can make up an
/// item, so anything but a brick or a sherd is refused.
pub fn sherds(compound: &tag::Compound) -> Option<Vec<String>> {
    let Some(NBTTag::List(list)) = compound.0.get(SHERDS) else {
        return None;
    };
    let names = list.0.iter().map(|name| match name {
        NBTTag::String(name) if is_side(&name.0) => Some(name.0.clone()),
        _ => None,
    });
    let names = names.take(SIDES + 1).collect::<Option<Vec<_>>>()?;
    (names.len() == SIDES && names.iter().any(|name| name != BRICK)).then_some(names)
}

/// The sherds of the pot `item`; `None` for a plain one and any other item.
pub fn sherds_of(item: &ItemStack) -> Option<Vec<String>> {
    (item.item_id() == POT)
        .then(|| sherds(&item_tag(item)?))
        .flatten()
}

/// Write `names` into the actor or tag `compound`.
pub fn put_sherds(compound: &mut tag::Compound, names: &[String]) {
    let names = names
        .iter()
        .map(|name| NBTTag::String(tag::String(name.clone())));
    let list = NBTTag::List(tag::List(names.collect()));
    compound.0.insert(SHERDS.to_owned(), list);
}

/// `pot` with these sherds.
pub fn with_sherds(pot: &ItemStack, names: &[String]) -> ItemStack {
    let mut tag = item_tag(pot).unwrap_or_default();
    put_sherds(&mut tag, names);
    with_item_tag(pot, tag)
}

/// The multi recipe of a pot with pictures.
#[derive(Debug)]
pub struct Pottery {
    /// One pot, with the block it names.
    pot: ItemStack,
}

impl Pottery {
    pub fn of(items: &ItemRegistry) -> Option<Self> {
        let pot = items.stack_with_block(POT, 1, BlockRegistry::vanilla())?;
        Some(Self { pot })
    }

    /// What `crafts` crafts make of `grid`; `None` when it does not hold the four
    /// sides and nothing else.
    pub fn make(&self, grid: &[&ItemStack], crafts: u8) -> Option<Made> {
        if grid.len() != 9 {
            return None;
        }
        let fits = grid.iter().enumerate().all(|(cell, stack)| {
            if CELLS.contains(&cell) {
                !stack.is_empty() && is_side(stack.item_id()) && stack.count >= crafts
            } else {
                stack.is_empty()
            }
        });
        if !fits || crafts > self.pot.max_stack_size() {
            return None;
        }
        let pot = self.pot.clone().with_count(crafts);
        let names: Vec<String> = CELLS
            .iter()
            .map(|cell| grid[*cell].item_id().to_owned())
            .collect();
        let plain = names.iter().all(|name| name == BRICK);
        Some(Made {
            output: if plain {
                pot
            } else {
                with_sherds(&pot, &names)
            },
            used: CELLS.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::test_support::{VANILLA, stack};

    #[test]
    fn four_sides_make_a_pot_that_remembers_them() {
        let pottery = Pottery::of(&VANILLA).unwrap();
        let (air, brick) = (ItemStack::empty(), stack(BRICK, 3));
        let sherd = stack("minecraft:heart_pottery_sherd", 2);
        let mut grid = [&air; 9];
        for cell in CELLS {
            grid[cell] = &brick;
        }
        let plain = pottery.make(&grid, 3).unwrap().output;
        assert!(plain.nbt().is_none());
        let block = BlockRegistry::vanilla().get_by_name(POT).unwrap();
        assert_eq!(plain.runtime_id as u32, block.default_state_id);
        grid[3] = &sherd;
        let made = pottery.make(&grid, 2).unwrap();
        assert_eq!((made.output.count, &made.used[..]), (2, &CELLS[..]));
        let names = [BRICK, "minecraft:heart_pottery_sherd", BRICK, BRICK];
        assert_eq!(sherds_of(&made.output).unwrap(), names);
        assert!(pottery.make(&grid, 3).is_none(), "there are two sherds");
        let stone = stack("minecraft:stone", 3);
        grid[0] = &stone;
        assert!(pottery.make(&grid, 1).is_none());
        grid[0] = &air;
        grid[1] = &stone;
        assert!(pottery.make(&grid, 1).is_none());
        assert!(pottery.make(&grid[..4], 1).is_none());
    }
}
