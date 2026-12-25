//! The advertised multi recipes this server crafts. Their results depend on
//! their inputs' data, so no recipe row describes them; the UUIDs are the
//! protocol's (public reference).

use jolyne::valentine::CraftingDataPacket;
use uuid::{Uuid, uuid};

use super::copying::Copying;
use super::fireworks::Fireworks;
use crate::item::ItemStack;
use crate::item::pottery::Pottery;
use crate::registry::ItemRegistry;
use crate::server::game::Repairs;

const REPAIR: Uuid = uuid!("00000000-0000-0000-0000-000000000001");
const FIREWORKS: Uuid = uuid!("00000000-0000-0000-0000-000000000002");
const POTTERY: Uuid = uuid!("685a742a-c42e-4a4e-88ea-5eb83fc98e5b");

/// A multi recipe with what it needs to know of the items.
#[derive(Debug)]
pub enum Special {
    Copying(Copying),
    Fireworks(Fireworks),
    /// Two of an item that wears make one. How much durability it has is the
    /// anvil's rule, so the request engine works it out.
    Repair,
    Pottery(Pottery),
}

/// What a grid makes.
#[derive(Debug)]
pub struct Made {
    pub output: ItemStack,
    /// The grid cells each craft takes one item from.
    pub used: Vec<usize>,
}

impl Special {
    /// The multi recipe `uuid`; `None` for the ones not crafted here, and in a
    /// registry without its items.
    pub fn of(uuid: Uuid, packet: &CraftingDataPacket, items: &ItemRegistry) -> Option<Self> {
        match uuid {
            REPAIR => Some(Self::Repair),
            FIREWORKS => Fireworks::of(packet, items).map(Self::Fireworks),
            POTTERY => Pottery::of(items).map(Self::Pottery),
            _ => Copying::of(uuid, items).map(Self::Copying),
        }
    }

    /// What `crafts` crafts make of `grid`; `None` if it is not this recipe's.
    pub fn make(&self, grid: &[&ItemStack], crafts: u8, repairs: &Repairs) -> Option<Made> {
        match self {
            Self::Copying(copying) => copying.copies(grid, crafts),
            Self::Fireworks(fireworks) => fireworks.make(grid, crafts),
            Self::Pottery(pottery) => pottery.make(grid, crafts),
            Self::Repair => repairs.in_grid(grid, crafts),
        }
    }
}
