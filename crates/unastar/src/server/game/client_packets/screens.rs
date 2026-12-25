//! How a player left its inventory and furnace screens: the open recipe tab,
//! "craftable only" and the layout.
//!
//! The client says so when it changes; BDS 1.26.51 keeps the choices in the
//! player's record and tells a player that comes back, never one that is new
//! (31 joins of returning players and 272 first joins recorded; one is
//! `join/testdata/bds-rejoin.json`).

use bevy_ecs::prelude::{Component, Entity, World};
use jolyne::valentine::types::{
    EnumsFurnaceLayout, EnumsFurnaceLeftTabIndex, EnumsInventoryLayout, EnumsInventoryLeftTabIndex,
    EnumsInventoryRightTabIndex, EnumsSetPlayerFurnaceOptionsPacketPayloadFurnaceType as Furnace,
    FurnaceOptions, InventoryOptions,
};
use jolyne::valentine::{
    McpePacket, SetPlayerFurnaceOptionsPacket, SetPlayerInventoryOptionsPacket,
};
use serde::{Deserialize, Serialize};

/// The furnaces with a screen, in the order BDS lists them.
const FURNACES: [Furnace; 3] = [Furnace::Furnace, Furnace::Blastfurnace, Furnace::Smoker];

/// A choice of a screen as the wire and the player's record number it.
trait Choice: Sized {
    /// `None` for one that does not exist.
    fn number(&self) -> Option<u8>;
    fn numbered(number: u8) -> Option<Self>;
}

macro_rules! choice {
    ($wire:ty: $($name:ident = $number:literal),+ $(,)?) => {
        impl Choice for $wire {
            fn number(&self) -> Option<u8> {
                match self {
                    $(Self::$name => Some($number),)+
                    Self::Unknown(_) => None,
                }
            }

            fn numbered(number: u8) -> Option<Self> {
                match number {
                    $($number => Some(Self::$name),)+
                    _ => None,
                }
            }
        }
    };
}

choice!(EnumsInventoryLeftTabIndex: None = 0, Recipeconstruction = 1, Recipeequipment = 2,
    Recipeitems = 3, Recipenature = 4, Recipesearch = 5, Survival = 6);
choice!(EnumsInventoryRightTabIndex: None = 0, Fullscreen = 1, Crafting = 2, Armor = 3);
choice!(EnumsInventoryLayout: None = 0, Inventoryonly = 1, Default = 2, Recipebookonly = 3);
choice!(EnumsFurnaceLeftTabIndex: None = 0, Recipefood = 1, Recipeitems = 2, Recipeblocks = 3,
    Recipesearch = 4, Inventory = 5);
choice!(EnumsFurnaceLayout: None = 0, Inventoryonly = 1, Default = 2);

/// The inventory and crafting screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryScreen {
    left_tab: u8,
    right_tab: u8,
    filtering: bool,
    layout: u8,
    crafting_layout: u8,
}

/// The screen of one kind of furnace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FurnaceScreen {
    left_tab: u8,
    filtering: bool,
    layout: u8,
}

/// How a player that chose something, or played before, left its screens.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenOptions {
    inventory: InventoryScreen,
    /// Of [`FURNACES`].
    furnaces: [FurnaceScreen; 3],
}

impl Default for ScreenOptions {
    /// What BDS has in the record of a player that never chose: the search
    /// tabs, and the crafting grid.
    fn default() -> Self {
        Self {
            inventory: InventoryScreen {
                left_tab: 5,
                right_tab: 2,
                filtering: false,
                layout: 0,
                crafting_layout: 0,
            },
            furnaces: [FurnaceScreen {
                left_tab: 4,
                filtering: false,
                layout: 0,
            }; 3],
        }
    }
}

impl InventoryScreen {
    /// `None` when a choice does not exist.
    fn from_wire(options: &InventoryOptions) -> Option<Self> {
        Some(Self {
            left_tab: options.left_inventory_tab.number()?,
            right_tab: options.right_inventory_tab.number()?,
            filtering: options.filtering,
            layout: options.layout_inv.number()?,
            crafting_layout: options.layout_craft.number()?,
        })
    }

    fn to_wire(self) -> Option<InventoryOptions> {
        Some(InventoryOptions {
            left_inventory_tab: Choice::numbered(self.left_tab)?,
            right_inventory_tab: Choice::numbered(self.right_tab)?,
            filtering: self.filtering,
            layout_inv: Choice::numbered(self.layout)?,
            layout_craft: Choice::numbered(self.crafting_layout)?,
        })
    }
}

impl FurnaceScreen {
    fn from_wire(options: &FurnaceOptions) -> Option<Self> {
        Some(Self {
            left_tab: options.left_furnace_tab.number()?,
            filtering: options.filtering,
            layout: options.layout.number()?,
        })
    }

    fn to_wire(self) -> Option<FurnaceOptions> {
        Some(FurnaceOptions {
            left_furnace_tab: Choice::numbered(self.left_tab)?,
            filtering: self.filtering,
            layout: Choice::numbered(self.layout)?,
        })
    }
}

impl ScreenOptions {
    /// Of the numbers BDS has in a player's record: left tab, right tab,
    /// "craftable only", the layouts of the inventory and of the crafting screen;
    /// then left tab, "craftable only" and layout of each furnace.
    pub(crate) fn from_record(
        inventory: (i32, i32, bool, i32, i32),
        furnaces: [(i32, bool, i32); 3],
    ) -> Self {
        // One that does not exist is not told to the client (`to_wire`).
        let number = |number: i32| u8::try_from(number).unwrap_or(u8::MAX);
        let (left, right, filtering, layout, crafting) = inventory;
        Self {
            inventory: InventoryScreen {
                left_tab: number(left),
                right_tab: number(right),
                filtering,
                layout: number(layout),
                crafting_layout: number(crafting),
            },
            furnaces: furnaces.map(|(left, filtering, layout)| FurnaceScreen {
                left_tab: number(left),
                filtering,
                layout: number(layout),
            }),
        }
    }

    /// What a player that comes back is told: the inventory, then each
    /// furnace. A choice of the record that does not exist is left out.
    pub(crate) fn packets(&self) -> impl Iterator<Item = McpePacket> {
        let inventory = self.inventory.to_wire().map(|inventory_options| {
            McpePacket::from(SetPlayerInventoryOptionsPacket { inventory_options })
        });
        let furnaces =
            FURNACES
                .into_iter()
                .zip(self.furnaces)
                .filter_map(|(furnace_type, screen)| {
                    let furnace_options = screen.to_wire()?;
                    Some(McpePacket::from(SetPlayerFurnaceOptionsPacket {
                        furnace_type,
                        furnace_options,
                    }))
                });
        inventory.into_iter().chain(furnaces)
    }
}

/// Changes what is kept of `player`'s screens.
fn keep(world: &mut World, player: Entity, change: impl FnOnce(&mut ScreenOptions)) {
    if let Ok(mut player) = world.get_entity_mut(player) {
        change(&mut player.entry::<ScreenOptions>().or_default().get_mut());
    }
}

/// `player` changed its inventory screen. One with a choice that does not
/// exist is ignored.
pub fn inventory_changed(
    world: &mut World,
    player: Entity,
    changed: &SetPlayerInventoryOptionsPacket,
) {
    if let Some(screen) = InventoryScreen::from_wire(&changed.inventory_options) {
        keep(world, player, |screens| screens.inventory = screen);
    }
}

/// `player` changed the screen of a kind of furnace. One that does not exist,
/// or with a choice that does not, is ignored.
pub fn furnace_changed(world: &mut World, player: Entity, changed: &SetPlayerFurnaceOptionsPacket) {
    let kind = FURNACES
        .iter()
        .position(|kind| *kind == changed.furnace_type);
    if let (Some(kind), Some(screen)) = (kind, FurnaceScreen::from_wire(&changed.furnace_options)) {
        keep(world, player, |screens| screens.furnaces[kind] = screen);
    }
}
