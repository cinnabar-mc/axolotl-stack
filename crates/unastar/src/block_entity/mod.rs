//! Container block actors (I8): which blocks own one, their live contents,
//! and the BDS 1.26.51 block-actor NBT they persist and send.
//!
//! NBT layout (as BDS 1.26.51 saves them): `id`, `x`, `y`, `z` (Int), then per kind:
//! - chest, trapped chest, barrel: `Items` (only non-empty slots, each the
//!   item NBT plus a `Slot` Byte; each half of a double chest saves only its
//!   own 27), `Findable` Byte, and when paired `pairlead` Byte with the
//!   partner's `pairx`/`pairz` Int;
//! - furnace, blast furnace, smoker: `BurnTime`, `CookTime`, `BurnDuration`
//!   (Short), `StoredXPInt` (Int, XP x 100) and `Items` (slots 0 input,
//!   1 fuel, 2 output);
//! - hopper: `Items` (5) and `TransferCooldown` Int;
//! - dispenser, dropper: `Items` (9);
//! - crafter: `Items` (9), `disabled_slots` Short (a bit per slot) and
//!   `crafting_ticks_remaining` Int;
//! - brewing stand: `CookTime` (ticks left of the running brew), `FuelAmount`
//!   and `FuelTotal` (Short) and `Items` (0 ingredient, 1..=3 bottles, 4 fuel);
//! - shulker box: `Items` (27), `Findable` Byte and `facing` Byte;
//! - copper chest of any age, waxed or not: a `Chest` actor;
//! - ender chest: the header only (contents belong to the player).
//!
//! Item NBT is `Name`, `Count` Byte, `Damage` Short, `WasPickedUp` Byte,
//! `tag` when the item carries user data and, for a block item, its `Block`
//! (`name`, `states`, `version`). It is read only where the name says nothing: unastar
//! items carry the block's default state, as `ItemRegistry::stack_with_block` does on
//! every other load path. Items of older games are read under their names of today
//! ([`item_of_today`]).
//!
//! Keys this module does not model (`CustomName`, `LootTable`,
//! `LootTableSeed`, `isMovable`, dynamic properties) are kept verbatim.

use std::collections::HashMap;

use glam::IVec3;
use jolyne::valentine::EnumsContainerEnumName as Name;
use unastar_data::recipes::SmeltingStation;
use unastar_data::{added, block_upgrade};
use zuri_nbt::{NBTTag, tag};

use crate::entity::components::Inventory;
use crate::item::ItemStack;
use crate::item::enchant::{
    block_lists, durability_damage, item_tag, with_block_lists, with_durability_damage,
    with_item_tag,
};
use crate::registry::{BlockRegistry, ItemRegistry};

/// A block whose actor is a container this server simulates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContainerKind {
    Chest,
    TrappedChest,
    EnderChest,
    Barrel,
    Furnace,
    BlastFurnace,
    Smoker,
    Hopper,
    Dispenser,
    Dropper,
    BrewingStand,
    /// A shulker box of any colour.
    ShulkerBox,
    /// A copper chest of any age, waxed or not.
    CopperChest,
    Crafter,
}

/// Furnace-family constants (cook interval per block type, recipe tag).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Smelter {
    pub station: SmeltingStation,
    /// Ticks per smelted item; fuel burn times scale with it.
    pub cook_ticks: u16,
    pub unlit: &'static str,
    pub lit: &'static str,
    /// `ContainerEnumName` of the input slot.
    pub ingredient: Name,
}

impl ContainerKind {
    pub fn from_block(identifier: &str) -> Option<Self> {
        Some(match identifier {
            "minecraft:chest" => Self::Chest,
            "minecraft:trapped_chest" => Self::TrappedChest,
            "minecraft:ender_chest" => Self::EnderChest,
            "minecraft:barrel" => Self::Barrel,
            "minecraft:furnace" | "minecraft:lit_furnace" => Self::Furnace,
            "minecraft:blast_furnace" | "minecraft:lit_blast_furnace" => Self::BlastFurnace,
            "minecraft:smoker" | "minecraft:lit_smoker" => Self::Smoker,
            "minecraft:hopper" => Self::Hopper,
            "minecraft:dispenser" => Self::Dispenser,
            "minecraft:dropper" => Self::Dropper,
            "minecraft:brewing_stand" => Self::BrewingStand,
            "minecraft:crafter" => Self::Crafter,
            _ if is_shulker_box(identifier) => Self::ShulkerBox,
            _ if identifier.starts_with("minecraft:") && identifier.ends_with("copper_chest") => {
                Self::CopperChest
            }
            _ => return None,
        })
    }

    /// The block-actor class id BDS saves (`TrappedChest` is a `Chest` actor).
    pub const fn actor_id(self) -> &'static str {
        match self {
            Self::Chest | Self::TrappedChest | Self::CopperChest => "Chest",
            Self::EnderChest => "EnderChest",
            Self::Barrel => "Barrel",
            Self::Furnace => "Furnace",
            Self::BlastFurnace => "BlastFurnace",
            Self::Smoker => "Smoker",
            Self::Hopper => "Hopper",
            Self::Dispenser => "Dispenser",
            Self::Dropper => "Dropper",
            Self::BrewingStand => "BrewingStand",
            Self::ShulkerBox => "ShulkerBox",
            Self::Crafter => "Crafter",
        }
    }

    /// Slots the block actor itself stores.
    pub const fn size(self) -> usize {
        match self {
            Self::Chest
            | Self::TrappedChest
            | Self::CopperChest
            | Self::Barrel
            | Self::ShulkerBox => 27,
            Self::EnderChest => 0,
            Self::Furnace | Self::BlastFurnace | Self::Smoker => 3,
            Self::Hopper | Self::BrewingStand => 5,
            Self::Dispenser | Self::Dropper | Self::Crafter => 9,
        }
    }

    /// Signed `ContainerType` of the window it opens.
    pub const fn wire_type(self) -> i8 {
        match self {
            Self::Chest
            | Self::TrappedChest
            | Self::CopperChest
            | Self::EnderChest
            | Self::Barrel
            | Self::ShulkerBox => 0,
            Self::Furnace => 2,
            Self::BrewingStand => 4,
            Self::Dispenser => 6,
            Self::Dropper => 7,
            Self::Hopper => 8,
            Self::BlastFurnace => 27,
            Self::Smoker => 28,
            Self::Crafter => 36,
        }
    }

    pub const fn smelter(self) -> Option<Smelter> {
        Some(match self {
            Self::Furnace => Smelter {
                station: SmeltingStation::Furnace,
                cook_ticks: 200,
                unlit: "minecraft:furnace",
                lit: "minecraft:lit_furnace",
                ingredient: Name::FurnaceIngredientContainer,
            },
            Self::BlastFurnace => Smelter {
                station: SmeltingStation::BlastFurnace,
                cook_ticks: 100,
                unlit: "minecraft:blast_furnace",
                lit: "minecraft:lit_blast_furnace",
                ingredient: Name::BlastFurnaceIngredientContainer,
            },
            Self::Smoker => Smelter {
                station: SmeltingStation::Smoker,
                cook_ticks: 100,
                unlit: "minecraft:smoker",
                lit: "minecraft:lit_smoker",
                ingredient: Name::SmokerIngredientContainer,
            },
            _ => return None,
        })
    }

    /// Normal chests pair with normal chests, trapped with trapped and copper
    /// chests of any age with each other.
    pub const fn pairs(self) -> bool {
        matches!(self, Self::Chest | Self::TrappedChest | Self::CopperChest)
    }

    /// Containers that work every tick.
    pub const fn ticks(self) -> bool {
        self.smelter().is_some() || matches!(self, Self::Hopper | Self::BrewingStand)
    }

    /// Containers that turn into another block and stay the same container:
    /// a furnace lighting, a copper chest ageing, waxed or scraped.
    pub const fn changes_block(self) -> bool {
        self.smelter().is_some() || matches!(self, Self::CopperChest)
    }

    /// Chest-family blocks with a lid animation and open/close sounds;
    /// the barrel toggles its `open_bit` state instead of a lid.
    pub const fn viewer_sounds(self) -> Option<(&'static str, &'static str)> {
        match self {
            // A copper chest plays the chest's (BDS 1.26.51,
            // `item_use/testdata/bds-tool-use.jsonl`).
            Self::Chest | Self::TrappedChest | Self::CopperChest => {
                Some(("chest.open", "chest.closed"))
            }
            Self::EnderChest => Some(("enderchest.open", "enderchest.closed")),
            Self::Barrel => Some(("block.barrel.open", "block.barrel.close")),
            Self::ShulkerBox => Some(("shulkerbox.open", "shulkerbox.closed")),
            _ => None,
        }
    }

    pub const fn has_lid(self) -> bool {
        matches!(
            self,
            Self::Chest
                | Self::TrappedChest
                | Self::CopperChest
                | Self::EnderChest
                | Self::ShulkerBox
        )
    }
}

/// Whether `identifier` is a shulker box, as a block or an item.
pub fn is_shulker_box(identifier: &str) -> bool {
    identifier.starts_with("minecraft:") && identifier.ends_with("shulker_box")
}

/// Furnace progress, all in ticks (`StoredXPInt` is XP x 100).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FurnaceState {
    pub lit_time: i32,
    pub lit_duration: i32,
    pub cook_time: i32,
    pub stored_xp: i32,
}

/// Brewing stand progress: `brew_time` counts down to 0 while a brew runs;
/// `fuel_amount` of the `fuel_total` brews of the last blaze powder are left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BrewingState {
    pub brew_time: i32,
    pub fuel_amount: i32,
    pub fuel_total: i32,
}

/// The other half of a double chest; the pre-existing chest is the lead,
/// whose 27 slots come first in the 54-slot window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair {
    pub x: i32,
    pub z: i32,
    pub lead: bool,
}

/// Live state of one container block actor.
#[derive(Debug, Clone)]
pub struct BlockContainer {
    pub kind: ContainerKind,
    pub position: IVec3,
    pub items: Inventory,
    pub furnace: FurnaceState,
    pub brewing: BrewingState,
    pub pair: Option<Pair>,
    pub transfer_cooldown: i32,
    /// The face a shulker box was placed on (0 down, 1 up, 2..=5 sides).
    pub facing: u8,
    /// A crafter's slots that are off, a bit each.
    pub disabled_slots: u16,
    /// Ticks a crafter still shows that it crafted.
    pub crafting_ticks: i32,
    /// A dispenser, dropper or crafter was triggered and has not fired yet. Saved
    /// under a key of ours ([`FIRES`]): BDS keeps block ticks elsewhere.
    pub fires: bool,
    /// Entries of `Items` that name no slot here or are no item, written back
    /// verbatim.
    unread: Vec<NBTTag>,
    /// Keys not modelled here, written back verbatim.
    extra: HashMap<String, NBTTag>,
}

/// Marks a saved container that has yet to fire.
const FIRES: &str = "unastar:fires";

const MODELLED: &[&str] = &[
    FIRES,
    "id",
    "x",
    "y",
    "z",
    "Items",
    "Findable",
    "pairlead",
    "pairx",
    "pairz",
    "forceunpair",
    "BurnTime",
    "CookTime",
    "BurnDuration",
    "StoredXPInt",
    "StoredXP",
    "TransferCooldown",
    "FuelAmount",
    "FuelTotal",
    "facing",
    "disabled_slots",
    "crafting_ticks_remaining",
];

impl BlockContainer {
    pub fn new(kind: ContainerKind, position: IVec3) -> Self {
        Self {
            kind,
            position,
            items: Inventory::new(kind.size()),
            furnace: FurnaceState::default(),
            brewing: BrewingState::default(),
            pair: None,
            transfer_cooldown: 0,
            facing: 1,
            disabled_slots: 0,
            crafting_ticks: 0,
            fires: false,
            unread: Vec::new(),
            extra: HashMap::new(),
        }
    }

    /// Decode a saved or generated actor. What it holds and the registry does
    /// not know stays in it ([`ItemRegistry::saved_type`]).
    pub fn decode(
        kind: ContainerKind,
        position: IVec3,
        mut compound: tag::Compound,
        items: &ItemRegistry,
        blocks: &BlockRegistry,
    ) -> Self {
        let mut container = Self::new(kind, position);
        if let Some(NBTTag::List(list)) = compound.0.get("Items") {
            container.read_items(list, items, blocks);
        }
        let int = |name: &str| match compound.0.get(name) {
            Some(NBTTag::Int(value)) => Some(value.0),
            Some(NBTTag::Short(value)) => Some(i32::from(value.0)),
            Some(NBTTag::Byte(value)) => Some(i32::from(value.0)),
            _ => None,
        };
        // Both save their progress as `CookTime`.
        if kind == ContainerKind::BrewingStand {
            container.brewing = BrewingState {
                brew_time: int("CookTime").unwrap_or(0),
                fuel_amount: int("FuelAmount").unwrap_or(0),
                fuel_total: int("FuelTotal").unwrap_or(0),
            };
        } else {
            container.furnace = FurnaceState {
                lit_time: int("BurnTime").unwrap_or(0),
                cook_time: int("CookTime").unwrap_or(0),
                lit_duration: int("BurnDuration").unwrap_or(0),
                stored_xp: int("StoredXPInt")
                    .or_else(|| int("StoredXP").map(|xp| i32::from(xp as u16)))
                    .unwrap_or(0),
            };
        }
        container.transfer_cooldown = int("TransferCooldown").unwrap_or(0);
        container.fires = int(FIRES) == Some(1);
        if let Some(facing) = int("facing").and_then(|facing| u8::try_from(facing).ok()) {
            container.facing = facing;
        }
        if kind == ContainerKind::Crafter {
            let all = (1 << kind.size()) - 1;
            container.disabled_slots = (int("disabled_slots").unwrap_or(0) & all) as u16;
            container.crafting_ticks = int("crafting_ticks_remaining").unwrap_or(0);
        }
        if kind.pairs()
            && int("forceunpair") != Some(1)
            && let (Some(x), Some(z)) = (int("pairx"), int("pairz"))
        {
            container.pair = Some(Pair {
                x,
                z,
                lead: int("pairlead") == Some(1),
            });
        }
        compound
            .0
            .retain(|key, _| !MODELLED.contains(&key.as_str()));
        container.extra = compound.0;
        container
    }

    /// Fill the slots from an `Items` list (each entry an item plus `Slot`).
    /// An entry that is no item or has no slot of its own here is kept as it is.
    fn read_items(&mut self, list: &tag::List, items: &ItemRegistry, blocks: &BlockRegistry) {
        for tag in &list.0 {
            let read = match tag {
                NBTTag::Compound(entry) if is_no_item(&entry.0) => continue,
                NBTTag::Compound(entry) => self.read_item(entry, items, blocks),
                _ => None,
            };
            if read.is_none() {
                tracing::warn!(
                    position = ?self.position,
                    "a saved container has an item that cannot be read; it is kept"
                );
                self.unread.push(tag.clone());
            }
        }
    }

    /// Put the item of `entry` into its slot, which must be free.
    fn read_item(
        &mut self,
        entry: &tag::Compound,
        items: &ItemRegistry,
        blocks: &BlockRegistry,
    ) -> Option<()> {
        let slot = match entry.0.get("Slot") {
            Some(NBTTag::Byte(slot)) => usize::from(slot.0),
            None => 0,
            Some(_) => return None,
        };
        let free = self.items.item_mut(slot).filter(|slot| slot.is_empty())?;
        *free = item_from_nbt(entry, items, blocks)?.into_slot();
        Some(())
    }

    /// The name an anvil gave the container's item.
    pub fn custom_name(&self) -> Option<&NBTTag> {
        self.extra.get("CustomName")
    }

    /// Fill a new shulker box from the user data of the item it was placed
    /// from: its `Items` and `display.Name`. A box with contents is always the
    /// server's (no client can make one up, `may_name` in `server::game::inventory`),
    /// so a stack larger than a pack now lets the item stack to stays whole.
    /// What no box ever held is left out: more entries than slots, another
    /// shulker box, more items than any stack has.
    pub fn unpack(&mut self, user: &tag::Compound, items: &ItemRegistry, blocks: &BlockRegistry) {
        if let Some(NBTTag::List(list)) = user.0.get("Items") {
            let entries = list.0.iter().take(self.items.size()).cloned().collect();
            self.read_items(&tag::List(entries), items, blocks);
            self.unread.clear();
            for stack in self.items.slots_mut() {
                if is_shulker_box(stack.item_id()) {
                    *stack = ItemStack::empty();
                } else {
                    stack.count = stack.count.min(crate::registry::item::LARGEST_STACK);
                }
            }
        }
        if let Some(NBTTag::Compound(display)) = user.0.get("display")
            && let Some(name @ NBTTag::String(_)) = display.0.get("Name")
        {
            self.extra.insert("CustomName".into(), name.clone());
        }
    }

    /// Whether [`Self::take_loot_table`] still has something to take.
    pub fn has_loot_table(&self) -> bool {
        self.extra.contains_key("LootTable")
    }

    /// Remove a pending loot table (`LootTable` path and `LootTableSeed`,
    /// Int or Long) so it is unpacked exactly once.
    pub fn take_loot_table(&mut self) -> Option<(String, i64)> {
        let Some(NBTTag::String(path)) = self.extra.remove("LootTable") else {
            return None;
        };
        let seed = match self.extra.remove("LootTableSeed") {
            Some(NBTTag::Long(seed)) => seed.0,
            Some(NBTTag::Int(seed)) => i64::from(seed.0),
            _ => 0,
        };
        Some((path.0, seed))
    }

    /// The header and pair state BDS also sends in `BlockActorData`.
    pub fn client_state(&self) -> tag::Compound {
        let mut out: HashMap<String, NBTTag> = HashMap::new();
        out.insert("id".into(), string(self.kind.actor_id()));
        for (name, value) in [
            ("x", self.position.x),
            ("y", self.position.y),
            ("z", self.position.z),
        ] {
            out.insert(name.into(), NBTTag::Int(tag::Int(value)));
        }
        // BDS 1.26.51 writes version 0 (its BlockActorData after `/setblock chest`).
        out.insert(
            "BlockEntityVersion".into(),
            self.extra
                .get("BlockEntityVersion")
                .cloned()
                .unwrap_or(NBTTag::Int(tag::Int(0))),
        );
        if let Some(pair) = self.pair {
            out.insert("pairlead".into(), byte(u8::from(pair.lead)));
            out.insert("pairx".into(), NBTTag::Int(tag::Int(pair.x)));
            out.insert("pairz".into(), NBTTag::Int(tag::Int(pair.z)));
        }
        if let Some(name) = self.extra.get("CustomName") {
            out.insert("CustomName".into(), name.clone());
        }
        // BDS announces an empty box with these too; what a box holds is not
        // sent to everyone who sees it.
        if self.kind == ContainerKind::ShulkerBox {
            out.insert("Findable".into(), byte(0));
            out.insert("Items".into(), NBTTag::List(tag::List(Vec::new())));
            out.insert("facing".into(), byte(self.facing));
        }
        if self.kind == ContainerKind::Crafter {
            out.insert(
                "disabled_slots".into(),
                NBTTag::Short(tag::Short(self.disabled_slots as i16)),
            );
            out.insert(
                "crafting_ticks_remaining".into(),
                NBTTag::Int(tag::Int(self.crafting_ticks)),
            );
        }
        tag::Compound(out)
    }

    fn items_list(&self) -> NBTTag {
        let held = self.items.items().filter(|(_, stack)| !stack.is_empty());
        let held = held.map(|(slot, stack)| {
            let mut entry = item_to_nbt(stack);
            entry.0.insert("Slot".into(), byte(slot as u8));
            NBTTag::Compound(entry)
        });
        NBTTag::List(tag::List(held.chain(self.unread.iter().cloned()).collect()))
    }

    /// The full saved actor.
    pub fn encode(&self) -> tag::Compound {
        let mut out = self.extra.clone();
        out.extend(self.client_state().0);
        if self.fires {
            out.insert(FIRES.into(), byte(1));
        }
        match self.kind {
            ContainerKind::EnderChest => {}
            ContainerKind::Chest
            | ContainerKind::TrappedChest
            | ContainerKind::CopperChest
            | ContainerKind::Barrel
            | ContainerKind::ShulkerBox => {
                out.insert("Items".into(), self.items_list());
                out.insert("Findable".into(), byte(0));
            }
            ContainerKind::Furnace | ContainerKind::BlastFurnace | ContainerKind::Smoker => {
                let short = |value: i32| NBTTag::Short(tag::Short(value as i16));
                out.insert("BurnTime".into(), short(self.furnace.lit_time));
                out.insert("CookTime".into(), short(self.furnace.cook_time));
                out.insert("BurnDuration".into(), short(self.furnace.lit_duration));
                out.insert(
                    "StoredXPInt".into(),
                    NBTTag::Int(tag::Int(self.furnace.stored_xp)),
                );
                out.insert("Items".into(), self.items_list());
            }
            ContainerKind::Hopper => {
                out.insert("Items".into(), self.items_list());
                out.insert(
                    "TransferCooldown".into(),
                    NBTTag::Int(tag::Int(self.transfer_cooldown)),
                );
            }
            ContainerKind::Dispenser | ContainerKind::Dropper | ContainerKind::Crafter => {
                out.insert("Items".into(), self.items_list());
            }
            ContainerKind::BrewingStand => {
                for (name, value) in [
                    ("CookTime", self.brewing.brew_time),
                    ("FuelAmount", self.brewing.fuel_amount),
                    ("FuelTotal", self.brewing.fuel_total),
                ] {
                    out.insert(name.into(), NBTTag::Short(tag::Short(value as i16)));
                }
                out.insert("Items".into(), self.items_list());
            }
        }
        tag::Compound(out)
    }
}

/// Ticks `stack` burns in a block that cooks one item per `cook_ticks`
/// (as BDS 1.26.51 furnaces burn them): an add-on item's `minecraft:fuel` component
/// (`cook_ticks * seconds / 10`, at least 1), else the measured vanilla table
/// scaled by the cook interval. Zero means it is not fuel.
pub fn burn_ticks(stack: &ItemStack, cook_ticks: u32) -> u32 {
    if stack.is_empty() {
        return 0;
    }
    if let Some(fuel) = stack
        .item()
        .and_then(|item| item.components().fuel.as_ref())
    {
        return (cook_ticks as f32 * fuel.duration / 10.0).max(1.0) as u32;
    }
    unastar_data::fuel::burn_ticks(stack.item_id(), cook_ticks).unwrap_or(0)
}

fn string(value: &str) -> NBTTag {
    NBTTag::String(tag::String(value.to_owned()))
}

fn byte(value: u8) -> NBTTag {
    NBTTag::Byte(tag::Byte(value))
}

/// Whether the container saved as `actor` has yet to fire.
pub fn is_to_fire(actor: &tag::Compound) -> bool {
    matches!(actor.0.get(FIRES), Some(NBTTag::Byte(fires)) if fires.0 == 1)
}

/// The NBT keys BDS 1.26.51 saves for one stack (without `Slot`).
pub fn item_to_nbt(stack: &ItemStack) -> tag::Compound {
    let mut out: HashMap<String, NBTTag> = HashMap::new();
    out.insert("Name".into(), string(stack.item_id()));
    out.insert("Count".into(), byte(stack.count));
    out.insert("Damage".into(), NBTTag::Short(tag::Short(stack.damage)));
    out.insert("WasPickedUp".into(), byte(0));
    if let Some(block) = block_of(stack) {
        out.insert("Block".into(), block);
    }
    if let Some(user) = item_tag(stack) {
        out.insert("tag".into(), NBTTag::Compound(user));
    }
    let (place_on, destroy) = block_lists(stack);
    for (key, blocks) in [(CAN_PLACE_ON, place_on), (CAN_DESTROY, destroy)] {
        if !blocks.is_empty() {
            let blocks = blocks.iter().map(|block| string(block)).collect();
            out.insert(key.into(), NBTTag::List(tag::List(blocks)));
        }
    }
    tag::Compound(out)
}

/// The block a stack describes, as BDS saves it with the item.
pub(crate) fn block_of(stack: &ItemStack) -> Option<NBTTag> {
    let blocks = BlockRegistry::vanilla();
    // The number of the first block is that of none, too.
    let state = match u32::try_from(stack.runtime_id).ok()? {
        0 => crate::registry::item::item_block_state(blocks, stack.item_id())?,
        state => state,
    };
    let block = blocks.get_by_runtime_id(state)?;
    Some(crate::server::game::block_actors::block_tag(block, state))
}

/// Whether an item compound stands for an empty slot. Before 1.6 an item had a number,
/// `id`, and 0 was none.
pub(crate) fn is_no_item(fields: &HashMap<String, NBTTag>) -> bool {
    let nameless = match (fields.get("Name"), fields.get("id")) {
        (Some(NBTTag::String(name)), _) => name.0.is_empty(),
        (None, Some(NBTTag::Short(number))) => number.0 == 0,
        (name, _) => name.is_none(),
    };
    nameless || matches!(fields.get("Count"), Some(NBTTag::Byte(count)) if count.0 == 0)
}

/// The name and data value a saved item has today; `None` for no item.
///
/// As BDS 1.26.51 reads a chest of older items (`server/game/testdata/
/// bds-old-chunks.json`): the item is that of its `Block`, whatever its name and data value
/// say; without one they tell. (An item BDS does not know is gone there. It stays here.)
pub(crate) fn item_of_today(
    fields: &HashMap<String, NBTTag>,
    items: &ItemRegistry,
) -> Option<(String, i16)> {
    let name = match (fields.get("Name"), fields.get("id")) {
        (Some(NBTTag::String(name)), _) => name.0.as_str(),
        (None, Some(NBTTag::Short(number))) => block_upgrade::numbered_item(i32::from(number.0))?,
        _ => return None,
    };
    let data = match fields.get("Damage") {
        Some(NBTTag::Short(data)) => data.0,
        _ => 0,
    };
    let (name, data) = block_upgrade::item(name, i32::from(data));
    let data = i16::try_from(data).unwrap_or_default();
    let blocks = BlockRegistry::vanilla();
    let block_of = |state: u32| Some(blocks.get_by_runtime_id(state)?.string_id.as_str());
    if let Some(block) = fields.get("Block")
        && let Ok(state) = crate::server::game::block_actors::state_of(blocks, block)
        && let Some(block) = block_of(state)
        && block != added::UNKNOWN
        && items.item_type(block).is_some()
        // One that is saved with a block of another name has that name for itself.
        && crate::registry::item::item_block_state(blocks, &name).and_then(block_of) != Some(block)
    {
        // Which block it is its data value said, but not that any will do.
        let data = if data == ANY_DATA { data } else { 0 };
        return Some((block.to_owned(), data));
    }
    Some((name, data))
}

/// The data value of a wanted item that takes any.
pub(crate) const ANY_DATA: i16 = i16::MAX;

/// `stack`, read from a record with the data value `data`: of an item that wears it is the
/// wear, which BDS keeps in the item's `tag` today.
pub(crate) fn with_saved_data(stack: ItemStack, data: i16) -> ItemStack {
    let wears = |stack: &ItemStack| {
        let item = stack.item();
        item.is_some_and(|item| crate::server::game::durability::max_durability(item) > 0)
    };
    if data <= 0 || data == ANY_DATA || !wears(&stack) {
        return stack.with_damage(data);
    }
    match durability_damage(&stack) {
        0 => with_durability_damage(&stack, i32::from(data)),
        _ => stack,
    }
}

/// The blocks an adventure player may place an item on and destroy with it
/// (names from the Minecraft Wiki, "Bedrock Edition level format/Item format").
const CAN_PLACE_ON: &str = "CanPlaceOn";
const CAN_DESTROY: &str = "CanDestroy";

/// The names in the block list `key` of an item compound.
fn listed_blocks(entry: &tag::Compound, key: &str) -> Vec<String> {
    let Some(NBTTag::List(blocks)) = entry.0.get(key) else {
        return Vec::new();
    };
    let name = |block: &NBTTag| match block {
        NBTTag::String(name) => Some(name.0.clone()),
        _ => None,
    };
    blocks.0.iter().filter_map(name).collect()
}

/// The stack an item compound names, `None` for an empty one or no item. One the
/// registry does not know keeps its name ([`ItemRegistry::saved_type`]).
pub fn item_from_nbt(
    entry: &tag::Compound,
    items: &ItemRegistry,
    blocks: &BlockRegistry,
) -> Option<ItemStack> {
    let count = match entry.0.get("Count") {
        Some(NBTTag::Byte(count)) => count.0,
        _ => return None,
    };
    if is_no_item(&entry.0) {
        return None;
    }
    let (name, damage) = item_of_today(&entry.0, items)?;
    let stack = items.saved_stack(&name, count, blocks)?;
    let stack = match entry.0.get("tag") {
        Some(NBTTag::Compound(user)) => with_item_tag(&stack, user.clone()),
        _ => stack,
    };
    let stack = with_saved_data(stack, damage);
    let (place_on, destroy) = (
        listed_blocks(entry, CAN_PLACE_ON),
        listed_blocks(entry, CAN_DESTROY),
    );
    if place_on.is_empty() && destroy.is_empty() {
        return Some(stack);
    }
    Some(with_block_lists(&stack, &place_on, &destroy))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::test_support::{VANILLA, stack};

    fn saved(fields: &[(&str, NBTTag)]) -> tag::Compound {
        let fields = fields.iter().cloned();
        tag::Compound(fields.map(|(key, value)| (key.to_owned(), value)).collect())
    }

    fn short(value: i16) -> NBTTag {
        NBTTag::Short(tag::Short(value))
    }

    /// 32767 is no wear and no colour: what a trader wants stays any of its kind, also for
    /// an item that wears, and a block keeps its `Block`.
    #[test]
    fn any_data_value_stays_any() {
        for (name, is_block) in [
            ("minecraft:iron_pickaxe", false),
            ("minecraft:gravel", true),
        ] {
            let wanted = stack(name, 3).with_damage(ANY_DATA);
            let written = item_to_nbt(&wanted);
            assert_eq!(written.0.contains_key("Block"), is_block, "{name}");
            let read = item_from_nbt(&written, &VANILLA, BlockRegistry::vanilla()).unwrap();
            assert_eq!((read.item_id(), read.damage), (name, ANY_DATA));
            assert_eq!(durability_damage(&read), 0, "{name}");
            assert_eq!(item_to_nbt(&read), written, "{name}");
        }
        // Told by its block alone.
        let mut old = item_to_nbt(&stack("minecraft:gravel", 1).with_damage(ANY_DATA));
        old.0.insert("Name".into(), string("minecraft:dirt"));
        let read = item_from_nbt(&old, &VANILLA, BlockRegistry::vanilla()).unwrap();
        assert_eq!(
            (read.item_id(), read.damage),
            ("minecraft:gravel", ANY_DATA)
        );
    }

    /// Items of older games: by number, by a name and a data value, and by their block.
    #[test]
    fn old_items_are_read_as_those_of_today() {
        let block = |name: &str| {
            let states = NBTTag::Compound(tag::Compound(HashMap::new()));
            let version = NBTTag::Int(tag::Int(17_879_555));
            let fields = [
                ("name", string(name)),
                ("states", states),
                ("version", version),
            ];
            NBTTag::Compound(saved(&fields))
        };
        for (fields, name, damage) in [
            (vec![("id", short(264))], "minecraft:diamond", 0),
            (
                vec![("id", short(35)), ("Damage", short(14))],
                "minecraft:red_wool",
                0,
            ),
            (
                vec![("Name", string("minecraft:planks")), ("Damage", short(2))],
                "minecraft:birch_planks",
                0,
            ),
            (
                vec![
                    ("Name", string("minecraft:iron_sword")),
                    ("Damage", short(9)),
                ],
                "minecraft:iron_sword",
                0,
            ),
            (
                vec![
                    ("Name", string("minecraft:never_was")),
                    ("Block", block("minecraft:seaLantern")),
                ],
                "minecraft:sea_lantern",
                0,
            ),
            (
                vec![("Name", string("minecraft:never_was"))],
                "minecraft:never_was",
                0,
            ),
        ] {
            let mut entry = saved(&fields);
            entry.0.insert("Count".into(), byte(3));
            let read = item_from_nbt(&entry, &VANILLA, blocks()).unwrap();
            assert_eq!((read.item_id(), read.damage, read.count), (name, damage, 3));
            // What a tool wears is in its tag.
            let wear = if name.ends_with("_sword") { 9 } else { 0 };
            assert_eq!(durability_damage(&read), wear, "{name}");
        }
        assert!(item_from_nbt(&saved(&[("Count", byte(1))]), &VANILLA, blocks()).is_none());
    }

    /// A block item is saved with its block, any other without; both are read back.
    #[test]
    fn block_items_are_saved_with_their_block() {
        // The first block of all has the number of none.
        let first = BlockRegistry::vanilla().get_by_runtime_id(0).unwrap();
        for (name, block) in [
            ("minecraft:stone", true),
            (first.string_id.as_str(), true),
            ("minecraft:diamond", false),
            ("minecraft:iron_door", false),
        ] {
            let item = VANILLA.stack_with_block(name, 2, blocks()).unwrap();
            let entry = item_to_nbt(&item);
            match entry.0.get("Block") {
                Some(NBTTag::Compound(saved)) => {
                    assert!(block, "{name}");
                    assert_eq!(saved.0.get("name"), Some(&string(name)));
                }
                other => assert!(!block && other.is_none(), "{name}: {other:?}"),
            }
            let read = item_from_nbt(&entry, &VANILLA, blocks()).unwrap();
            assert_eq!((read.item_id(), read.runtime_id), (name, item.runtime_id));
        }
    }

    fn blocks() -> &'static BlockRegistry {
        BlockRegistry::vanilla()
    }

    /// Until 2026-12-25 what a player crafted held the item's default user data as bytes.
    /// Saved like that, by a player, a container or as an item on the ground, it is one
    /// with its like again once it is read.
    #[test]
    fn default_user_data_that_was_saved_is_none_again() {
        for (item, length) in [("minecraft:oak_planks", 10), ("minecraft:shield", 18)] {
            let plain = stack(item, 4);
            let crafted = plain.clone().with_raw_nbt(Some(vec![0; length].into()));
            assert_ne!(crafted, plain);
            let kept = item_from_nbt(&item_to_nbt(&crafted), &VANILLA, blocks()).unwrap();
            assert_eq!(kept.nbt(), None, "{item} in a container");
            let stored = crate::storage::StoredItemStack::from(&crafted);
            let carried = stored.restore(&VANILLA).unwrap();
            assert_eq!(carried.nbt(), None, "{item} of a player");
            assert!(carried.same_kind(&plain) && kept.same_kind(&plain));
        }
    }

    #[test]
    fn chest_items_round_trip_with_slots_pair_and_unknown_keys() {
        let mut chest = BlockContainer::new(ContainerKind::Chest, IVec3::new(4, 70, -9));
        chest
            .items
            .set_item(0, stack("minecraft:stone", 12).into_slot())
            .unwrap();
        chest
            .items
            .set_item(
                26,
                with_durability_damage(&stack("minecraft:diamond_sword", 1), 7).into_slot(),
            )
            .unwrap();
        chest.pair = Some(Pair {
            x: 5,
            z: -9,
            lead: true,
        });
        chest.extra.insert("CustomName".into(), string("Loot"));
        let encoded = chest.encode();
        let Some(NBTTag::List(items)) = encoded.0.get("Items") else {
            panic!("items list")
        };
        assert_eq!(items.0.len(), 2, "only non-empty slots are saved");
        assert_eq!(encoded.0.get("id"), Some(&string("Chest")));
        assert_eq!(encoded.0.get("pairlead"), Some(&byte(1)));

        let decoded = BlockContainer::decode(
            ContainerKind::Chest,
            chest.position,
            encoded,
            &VANILLA,
            blocks(),
        );
        assert_eq!(decoded.pair, chest.pair);
        let sword = decoded.items.item(26).unwrap();
        assert_eq!(
            (sword.item_id(), sword.count, durability_damage(sword)),
            ("minecraft:diamond_sword", 1, 7)
        );
        assert_eq!(decoded.items.item(0).unwrap().count, 12);
        assert!(decoded.items.item(1).unwrap().is_empty());
        assert_eq!(
            decoded.client_state().0.get("CustomName"),
            Some(&string("Loot"))
        );
    }

    #[test]
    fn furnace_progress_uses_shorts_and_reads_legacy_stored_xp() {
        let mut furnace = BlockContainer::new(ContainerKind::Furnace, IVec3::ZERO);
        furnace.furnace = FurnaceState {
            lit_time: 1500,
            lit_duration: 1600,
            cook_time: 120,
            stored_xp: 70,
        };
        let encoded = furnace.encode();
        assert_eq!(
            encoded.0.get("BurnTime"),
            Some(&NBTTag::Short(tag::Short(1500)))
        );
        assert_eq!(
            encoded.0.get("StoredXPInt"),
            Some(&NBTTag::Int(tag::Int(70)))
        );
        let decoded = BlockContainer::decode(
            ContainerKind::Furnace,
            IVec3::ZERO,
            encoded,
            &VANILLA,
            blocks(),
        );
        assert_eq!(decoded.furnace, furnace.furnace);

        let mut legacy = HashMap::new();
        legacy.insert("StoredXP".to_owned(), NBTTag::Short(tag::Short(40)));
        let legacy = BlockContainer::decode(
            ContainerKind::Furnace,
            IVec3::ZERO,
            tag::Compound(legacy),
            &VANILLA,
            blocks(),
        );
        assert_eq!(legacy.furnace.stored_xp, 40);
    }

    /// A container whose pack is gone, or that somebody else wrote: what it held
    /// is written back as it was, whatever of it can be read.
    #[test]
    fn what_a_container_held_is_written_back() {
        let entry = |name: &str, count: u8, slot: u8| {
            let mut entry = item_to_nbt(&stack("minecraft:stone", count));
            entry.0.insert("Name".into(), string(name));
            if name != "minecraft:stone" {
                // The block would say that it is stone.
                entry.0.remove("Block").expect("stone is saved with it");
            }
            entry.0.insert("Slot".into(), byte(slot));
            NBTTag::Compound(entry)
        };
        let mut named = entry("addon:gone", 40, 4);
        let NBTTag::Compound(compound) = &mut named else {
            unreachable!()
        };
        let user = HashMap::from([("addon:charge".to_owned(), NBTTag::Int(tag::Int(7)))]);
        let user = NBTTag::Compound(tag::Compound(user));
        compound.0.insert("tag".into(), user);
        let entries = vec![
            entry("minecraft:stone", 1, 3),
            named,
            // More than a pack now lets it stack to.
            entry("minecraft:ender_pearl", 64, 1),
            // No slot of a hopper, a slot twice, no item.
            entry("minecraft:dirt", 1, 40),
            entry("minecraft:dirt", 2, 3),
            byte(1),
        ];
        let saved = NBTTag::List(tag::List(entries.clone()));
        let hopper = BlockContainer::decode(
            ContainerKind::Hopper,
            IVec3::ZERO,
            tag::Compound(HashMap::from([("Items".to_owned(), saved)])),
            &VANILLA,
            blocks(),
        );
        assert_eq!(hopper.items.item(3).unwrap().item_id(), "minecraft:stone");
        assert_eq!(hopper.items.item(1).unwrap().count, 64);
        let kept = hopper.items.item(4).unwrap();
        assert_eq!((kept.item_id(), kept.count), ("addon:gone", 40));
        assert!(kept.item().unwrap().is_only_kept());

        let encoded = hopper.encode();
        let Some(NBTTag::List(written)) = encoded.0.get("Items") else {
            panic!("items list")
        };
        assert_eq!(written.0.len(), entries.len());
        for entry in &entries {
            assert!(written.0.contains(entry), "{entry:?}");
        }
    }

    #[test]
    fn kinds_follow_bds_actor_ids_window_types_and_pairing() {
        assert_eq!(
            ContainerKind::from_block("minecraft:lit_smoker"),
            Some(ContainerKind::Smoker)
        );
        assert_eq!(ContainerKind::TrappedChest.actor_id(), "Chest");
        assert_eq!(
            [
                ContainerKind::Chest,
                ContainerKind::Furnace,
                ContainerKind::Hopper,
                ContainerKind::BlastFurnace,
                ContainerKind::Smoker
            ]
            .map(ContainerKind::wire_type),
            [0, 2, 8, 27, 28]
        );
        assert!(!ContainerKind::EnderChest.pairs() && !ContainerKind::Barrel.pairs());
        assert_eq!(ContainerKind::Smoker.smelter().unwrap().cook_ticks, 100);
    }
}
