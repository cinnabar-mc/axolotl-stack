//! Slot validators and screen allow-lists for player-owned containers and the
//! container block or station a window shows.

use crate::block_entity::ContainerKind;
pub use crate::entity::components::ScreenKind;
use crate::entity::components::{BlockScreen, MountScreen, StationKind};
use crate::item::{ItemStack, equipment};
use jolyne::valentine::EnumsContainerEnumName as Name;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Store {
    Main,
    Armor,
    Offhand,
    Ui,
    /// The open container block's slots (both halves of a double chest, or
    /// the player's ender chest), or the open mount's.
    Block,
    /// The bundles that were passed on while the player looked into them
    /// (`ShownBundles::leave`). No client names these slots, only what is inside.
    Left,
    /// The slots in the bundle with this stack network ID.
    Bundle(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotKind {
    Plain,
    Armor,
    Offhand,
    CreatedOutput,
    /// Furnace-family fuel slot: accepts only items that burn.
    FurnaceFuel,
    /// Grindstone slot: accepts items that wear or carry enchantments.
    Grindstone,
    /// Enchanting table item slot: one item at a time.
    EnchantingInput,
    /// Enchanting table payment slot: accepts only its material.
    EnchantingMaterial,
    /// Beacon payment slot: one ingot or gem.
    BeaconPayment,
    /// Brewing stand bottle slot: one potion.
    BrewingBottle,
    /// Brewing stand fuel slot: blaze powder.
    BrewingFuel,
    /// Shulker box slot: anything but a shulker box.
    ShulkerBox,
    /// A slot in a bundle: what it takes, the bundle decides
    /// (`item::bundle`, asked by the engine).
    Bundle,
    /// A mount's slot, of this many: what it takes, the mount decides
    /// (`mob::mounts::screen::MountSlots`, asked by the engine).
    Mount {
        slots: u8,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerRule {
    pub store: Store,
    pub first: u8,
    pub len: u8,
    pub kind: SlotKind,
}

impl ContainerRule {
    /// Offhand slot zero is addressable but has no backing storage, and so
    /// is every slot past a mount's last: BDS 1.26.51 answers an item put
    /// there like one the slot does not take.
    pub fn index(self, requested: u8) -> Option<Option<usize>> {
        if requested < self.first || requested >= self.first.saturating_add(self.len) {
            return None;
        }
        Some(match self.kind {
            SlotKind::Offhand => (requested == 1).then_some(0),
            SlotKind::Mount { slots } => (requested < slots).then_some(usize::from(requested)),
            _ => Some(usize::from(requested)),
        })
    }

    pub fn accepts(self, requested: u8, stack: &ItemStack) -> bool {
        match self.kind {
            SlotKind::Plain => true,
            SlotKind::Armor => equipment::accepts_armour(stack, usize::from(requested)),
            SlotKind::Offhand => requested == 1 && equipment::allows_offhand(stack),
            SlotKind::CreatedOutput | SlotKind::Bundle | SlotKind::Mount { .. } => false,
            // An empty bucket has no burn time; a furnace leaves it behind
            // after lava, from where it can only be taken.
            SlotKind::FurnaceFuel => crate::block_entity::burn_ticks(stack, 200) > 0,
            SlotKind::Grindstone => super::stations::grindstone::accepts(stack),
            SlotKind::EnchantingInput => true,
            SlotKind::EnchantingMaterial => {
                stack.item_id() == unastar_data::stations::enchanting().material
            }
            SlotKind::BeaconPayment => crate::server::game::power::beacon::takes(stack.item_id()),
            SlotKind::BrewingBottle => super::super::containers::is_bottle(stack),
            SlotKind::BrewingFuel => super::super::containers::is_fuel(stack),
            SlotKind::ShulkerBox => !crate::block_entity::is_shulker_box(stack.item_id()),
        }
    }

    pub fn set_count(self, stack: &ItemStack) -> u8 {
        match self.kind {
            SlotKind::Armor
            | SlotKind::EnchantingInput
            | SlotKind::BeaconPayment
            | SlotKind::BrewingBottle => 1,
            SlotKind::FurnaceFuel
                if matches!(
                    stack.item_id(),
                    "minecraft:bucket" | "minecraft:lava_bucket"
                ) =>
            {
                1
            }
            _ => stack.max_stack_size(),
        }
    }
}

const fn rule(store: Store, first: u8, len: u8, kind: SlotKind) -> ContainerRule {
    ContainerRule {
        store,
        first,
        len,
        kind,
    }
}

const VALIDATORS: &[(Name, ContainerRule)] = &[
    (
        Name::Hotbarcontainer,
        rule(Store::Main, 0, 9, SlotKind::Plain),
    ),
    (
        Name::Inventorycontainer,
        rule(Store::Main, 9, 27, SlotKind::Plain),
    ),
    (
        Name::Combinedhotbarandinventorycontainer,
        rule(Store::Main, 0, 36, SlotKind::Plain),
    ),
    (
        Name::Cursorcontainer,
        rule(Store::Ui, 0, 1, SlotKind::Plain),
    ),
    (
        Name::Armorcontainer,
        rule(Store::Armor, 0, 4, SlotKind::Armor),
    ),
    (
        Name::Offhandcontainer,
        rule(Store::Offhand, 0, 2, SlotKind::Offhand),
    ),
    (
        Name::Craftinginputcontainer,
        rule(Store::Ui, 28, 4, SlotKind::Plain),
    ),
    (
        Name::Createdoutputcontainer,
        rule(Store::Ui, 50, 1, SlotKind::CreatedOutput),
    ),
];

struct ScreenPolicy {
    screen: ScreenKind,
    allowed: &'static [Name],
    crafting_first: u8,
    crafting_len: u8,
    destroy: bool,
}

const OPEN_CONTAINERS: &[Name] = &[
    Name::Hotbarcontainer,
    Name::Inventorycontainer,
    Name::Combinedhotbarandinventorycontainer,
    Name::Cursorcontainer,
    Name::Armorcontainer,
    Name::Offhandcontainer,
    Name::Craftinginputcontainer,
    Name::Createdoutputcontainer,
];
const SCREENS: &[ScreenPolicy] = &[
    ScreenPolicy {
        screen: ScreenKind::None,
        allowed: &[Name::Hotbarcontainer],
        crafting_first: 0,
        crafting_len: 0,
        destroy: false,
    },
    ScreenPolicy {
        screen: ScreenKind::Inventory,
        allowed: OPEN_CONTAINERS,
        crafting_first: 28,
        crafting_len: 4,
        destroy: true,
    },
    ScreenPolicy {
        screen: ScreenKind::Workbench,
        allowed: OPEN_CONTAINERS,
        crafting_first: 32,
        crafting_len: 9,
        destroy: true,
    },
];

/// Player containers every block-container screen also allows (BDS "+std").
const BLOCK_SCREEN_STANDARD: &[Name] = &[
    Name::Combinedhotbarandinventorycontainer,
    Name::Hotbarcontainer,
    Name::Inventorycontainer,
    Name::Cursorcontainer,
];

/// The block's own containers on its screen: chest, ender chest, hopper,
/// dispenser and dropper windows address `LevelEntityContainer`, the crafter
/// that (as public server software reads it) or `CrafterLevelEntityContainer`,
/// the barrel `BarrelContainer`, a shulker box `ShulkerBoxContainer`, furnaces their
/// ingredient (by block), fuel and result containers and a brewing stand its
/// input, result (bottles) and fuel containers.
fn block_rule(screen: BlockScreen, name: Name) -> Option<ContainerRule> {
    let block = |first, len, kind| Some(rule(Store::Block, first, len, kind));
    match screen.kind {
        ContainerKind::Chest
        | ContainerKind::TrappedChest
        | ContainerKind::CopperChest
        | ContainerKind::EnderChest
        | ContainerKind::Hopper
        | ContainerKind::Dispenser
        | ContainerKind::Dropper => {
            (name == Name::Levelentitycontainer).then_some(())?;
            block(0, screen.size, SlotKind::Plain)
        }
        ContainerKind::Crafter => {
            matches!(
                name,
                Name::Levelentitycontainer | Name::Crafterlevelentitycontainer
            )
            .then_some(())?;
            block(0, screen.size, SlotKind::Plain)
        }
        ContainerKind::Barrel => {
            (name == Name::Barrelcontainer).then_some(())?;
            block(0, screen.size, SlotKind::Plain)
        }
        ContainerKind::ShulkerBox => {
            (name == Name::Shulkerboxcontainer).then_some(())?;
            block(0, screen.size, SlotKind::ShulkerBox)
        }
        ContainerKind::BrewingStand => match name {
            Name::Brewingstandinputcontainer => block(0, 1, SlotKind::Plain),
            Name::Brewingstandresultcontainer => block(1, 3, SlotKind::BrewingBottle),
            Name::Brewingstandfuelcontainer => block(4, 1, SlotKind::BrewingFuel),
            _ => None,
        },
        ContainerKind::Furnace | ContainerKind::BlastFurnace | ContainerKind::Smoker => {
            let smelter = screen.kind.smelter().expect("furnace kinds smelt");
            match name {
                _ if name == smelter.ingredient => block(0, 1, SlotKind::Plain),
                Name::Furnacefuelcontainer => block(1, 1, SlotKind::FurnaceFuel),
                // BDS does not forbid placing into the result slot.
                Name::Furnaceresultcontainer => block(2, 1, SlotKind::Plain),
                _ => None,
            }
        }
    }
}

/// A mount's own containers on its screen: the client names its slots
/// `HorseEquipContainer` (saddle, armour) and `LevelEntityContainer` (the
/// chest), both by the mount's numbering.
fn mount_rule(screen: MountScreen, name: Name) -> Option<ContainerRule> {
    matches!(name, Name::Horseequipcontainer | Name::Levelentitycontainer).then(|| {
        let slots = screen.slots;
        rule(Store::Block, 0, u8::MAX, SlotKind::Mount { slots })
    })
}

/// UI slots of the stations' inputs, as the BDS 1.26.51 captures address them
/// (`stations/testdata/`).
pub const ANVIL_INPUT_SLOT: u8 = 1;
pub const ANVIL_MATERIAL_SLOT: u8 = 2;
pub const STONECUTTER_INPUT_SLOT: u8 = 3;
/// The two items a trade takes: public servers' numbers (PocketMine, Geyser);
/// no capture has a trade.
pub const TRADE_FIRST_SLOT: u8 = 4;
pub const TRADE_SECOND_SLOT: u8 = 5;
pub const LOOM_BANNER_SLOT: u8 = 9;
pub const LOOM_DYE_SLOT: u8 = 10;
pub const LOOM_PATTERN_SLOT: u8 = 11;
pub const CARTOGRAPHY_INPUT_SLOT: u8 = 12;
pub const CARTOGRAPHY_ADDITIONAL_SLOT: u8 = 13;
pub const ENCHANTING_INPUT_SLOT: u8 = 14;
pub const ENCHANTING_MATERIAL_SLOT: u8 = 15;
pub const GRINDSTONE_INPUT_SLOT: u8 = 16;
pub const GRINDSTONE_ADDITIONAL_SLOT: u8 = 17;
/// Not captured: the slot other servers read the payment from.
pub const BEACON_PAYMENT_SLOT: u8 = 27;
pub const SMITHING_INPUT_SLOT: u8 = 51;
pub const SMITHING_MATERIAL_SLOT: u8 = 52;
pub const SMITHING_TEMPLATE_SLOT: u8 = 53;

/// The container each input slot of a station is addressed by, its UI slot and
/// what it takes, in window order.
const fn station_slots(kind: StationKind) -> &'static [(Name, u8, SlotKind)] {
    use SlotKind::{BeaconPayment, EnchantingInput, EnchantingMaterial, Grindstone, Plain};
    match kind {
        StationKind::Anvil => &[
            (Name::Anvilinputcontainer, ANVIL_INPUT_SLOT, Plain),
            (Name::Anvilmaterialcontainer, ANVIL_MATERIAL_SLOT, Plain),
        ],
        StationKind::Grindstone => &[
            (
                Name::Grindstoneinputcontainer,
                GRINDSTONE_INPUT_SLOT,
                Grindstone,
            ),
            (
                Name::Grindstoneadditionalcontainer,
                GRINDSTONE_ADDITIONAL_SLOT,
                Grindstone,
            ),
        ],
        StationKind::SmithingTable => &[
            (
                Name::Smithingtableinputcontainer,
                SMITHING_INPUT_SLOT,
                Plain,
            ),
            (
                Name::Smithingtablematerialcontainer,
                SMITHING_MATERIAL_SLOT,
                Plain,
            ),
            (
                Name::Smithingtabletemplatecontainer,
                SMITHING_TEMPLATE_SLOT,
                Plain,
            ),
        ],
        StationKind::EnchantingTable => &[
            (
                Name::Enchantinginputcontainer,
                ENCHANTING_INPUT_SLOT,
                EnchantingInput,
            ),
            (
                Name::Enchantingmaterialcontainer,
                ENCHANTING_MATERIAL_SLOT,
                EnchantingMaterial,
            ),
        ],
        StationKind::Stonecutter => &[(
            Name::Stonecutterinputcontainer,
            STONECUTTER_INPUT_SLOT,
            Plain,
        )],
        StationKind::CartographyTable => &[
            (
                Name::Cartographyinputcontainer,
                CARTOGRAPHY_INPUT_SLOT,
                Plain,
            ),
            (
                Name::Cartographyadditionalcontainer,
                CARTOGRAPHY_ADDITIONAL_SLOT,
                Plain,
            ),
        ],
        StationKind::Loom => &[
            (Name::Loominputcontainer, LOOM_BANNER_SLOT, Plain),
            (Name::Loomdyecontainer, LOOM_DYE_SLOT, Plain),
            (Name::Loommaterialcontainer, LOOM_PATTERN_SLOT, Plain),
        ],
        StationKind::Beacon => &[(
            Name::Beaconpaymentcontainer,
            BEACON_PAYMENT_SLOT,
            BeaconPayment,
        )],
    }
}

/// UI slots of a station's inputs, in window order.
pub fn station_inputs(kind: StationKind) -> Vec<u8> {
    station_slots(kind)
        .iter()
        .map(|(_, slot, _)| *slot)
        .collect()
}

/// A station's own containers: its input slots and the created output.
fn station_rule(kind: StationKind, name: Name) -> Option<ContainerRule> {
    if name == Name::Createdoutputcontainer {
        return player_rule(name);
    }
    station_slots(kind)
        .iter()
        .find(|(container, ..)| *container == name)
        .map(|&(_, slot, accepts)| rule(Store::Ui, slot, 1, accepts))
}

/// The trade screen's own containers: the two slots and the created output.
fn trade_rule(name: Name) -> Option<ContainerRule> {
    let slot = match name {
        Name::Createdoutputcontainer => return player_rule(name),
        Name::Trade2Ingredient1Container => TRADE_FIRST_SLOT,
        Name::Trade2Ingredient2Container => TRADE_SECOND_SLOT,
        _ => return None,
    };
    Some(rule(Store::Ui, slot, 1, SlotKind::Plain))
}

/// The rule of one of the player's own containers.
fn player_rule(name: Name) -> Option<ContainerRule> {
    VALIDATORS
        .iter()
        .find(|(kind, _)| *kind == name)
        .map(|row| row.1)
}

impl ScreenKind {
    fn policy(self) -> &'static ScreenPolicy {
        SCREENS
            .iter()
            .find(|row| row.screen == self)
            .expect("every player screen has a policy")
    }

    pub fn rule(self, name: Name) -> Option<ContainerRule> {
        if self.has_own_slots() && BLOCK_SCREEN_STANDARD.contains(&name) {
            return player_rule(name);
        }
        match self {
            ScreenKind::Block(screen) => return block_rule(screen, name),
            ScreenKind::Station(screen) => return station_rule(screen.kind, name),
            ScreenKind::Mount(screen) => return mount_rule(screen, name),
            ScreenKind::Editor(_) => return None,
            ScreenKind::Trade(_) => return trade_rule(name),
            ScreenKind::None | ScreenKind::Inventory | ScreenKind::Workbench => {}
        }
        let screen = self.policy();
        if !screen.allowed.contains(&name) {
            return None;
        }
        let mut rule = player_rule(name)?;
        if name == Name::Craftinginputcontainer {
            rule.first = screen.crafting_first;
            rule.len = screen.crafting_len;
        }
        Some(rule)
    }

    /// The screen of a block or a trader, with slots of its own.
    fn has_own_slots(self) -> bool {
        matches!(
            self,
            ScreenKind::Block(_)
                | ScreenKind::Station(_)
                | ScreenKind::Mount(_)
                | ScreenKind::Trade(_)
        )
    }

    /// Destroy is only legal on the inventory and crafting-table screens.
    pub fn allows_destroy(self) -> bool {
        !self.has_own_slots() && !matches!(self, ScreenKind::Editor(_)) && self.policy().destroy
    }
}

pub const CREATED_OUTPUT_SLOT: usize = 50;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::test_support::stack;

    #[test]
    fn hud_allows_only_hotbar_and_open_screens_reject_foreign_containers() {
        for &(name, _) in VALIDATORS {
            assert_eq!(
                ScreenKind::None.rule(name).is_some(),
                name == Name::Hotbarcontainer
            );
        }
        assert!(
            ScreenKind::Inventory
                .rule(Name::Levelentitycontainer)
                .is_none()
        );
        assert!(
            ScreenKind::Workbench
                .rule(Name::Furnacefuelcontainer)
                .is_none()
        );
    }

    #[test]
    fn container_slot_ranges_follow_screen_data() {
        let inventory = ScreenKind::Inventory
            .rule(Name::Inventorycontainer)
            .unwrap();
        assert_eq!(
            (inventory.index(8), inventory.index(9), inventory.index(36)),
            (None, Some(Some(9)), None)
        );
        let grid = ScreenKind::Inventory
            .rule(Name::Craftinginputcontainer)
            .unwrap();
        assert_eq!((grid.index(28), grid.index(32)), (Some(Some(28)), None));
        let grid = ScreenKind::Workbench
            .rule(Name::Craftinginputcontainer)
            .unwrap();
        assert_eq!(
            (grid.index(32), grid.index(40), grid.index(41)),
            (Some(Some(32)), Some(Some(40)), None)
        );
        let offhand = ScreenKind::Inventory.rule(Name::Offhandcontainer).unwrap();
        assert_eq!(
            (offhand.index(0), offhand.index(1), offhand.index(2)),
            (Some(None), Some(Some(0)), None)
        );
    }

    #[test]
    fn station_screens_address_their_own_slots_only() {
        use crate::entity::components::StationScreen;
        let screen = |kind| {
            ScreenKind::Station(StationScreen {
                kind,
                at: glam::IVec3::ZERO,
                outlives_block: false,
            })
        };
        for kind in StationKind::ALL {
            let station = screen(kind);
            for &(name, slot, _) in station_slots(kind) {
                let rule = station.rule(name).unwrap();
                assert_eq!(rule.index(slot), Some(Some(usize::from(slot))));
                assert_eq!(rule.index(slot + 1), None);
                for other in StationKind::ALL.into_iter().filter(|other| *other != kind) {
                    assert!(screen(other).rule(name).is_none(), "{other:?} {name:?}");
                }
                assert!(ScreenKind::Inventory.rule(name).is_none());
            }
            assert!(station.rule(Name::Hotbarcontainer).is_some());
            assert!(station.rule(Name::Createdoutputcontainer).is_some());
            assert!(station.rule(Name::Craftinginputcontainer).is_none());
            assert!(!station.allows_destroy());
        }
        let table = screen(StationKind::EnchantingTable);
        let input = table.rule(Name::Enchantinginputcontainer).unwrap();
        assert_eq!(input.set_count(&stack("minecraft:book", 64)), 1);
        let payment = table.rule(Name::Enchantingmaterialcontainer).unwrap();
        assert!(payment.accepts(15, &stack("minecraft:lapis_lazuli", 1)));
        assert!(!payment.accepts(15, &stack("minecraft:stick", 1)));
        let grindstone = screen(StationKind::Grindstone);
        let input = grindstone.rule(Name::Grindstoneinputcontainer).unwrap();
        assert!(input.accepts(16, &stack("minecraft:iron_sword", 1)));
        assert!(!input.accepts(16, &stack("minecraft:stick", 1)));
    }

    #[test]
    fn equipment_slots_use_compiled_permissions() {
        let shield = stack("minecraft:shield", 1);
        let helmet = stack("minecraft:iron_helmet", 1);
        let sword = stack("minecraft:diamond_sword", 1);
        let offhand = ScreenKind::Inventory.rule(Name::Offhandcontainer).unwrap();
        assert!(offhand.accepts(1, &shield));
        assert!(!offhand.accepts(0, &shield));
        assert!(!offhand.accepts(1, &sword));
        let armor = ScreenKind::Inventory.rule(Name::Armorcontainer).unwrap();
        assert!(armor.accepts(0, &helmet));
        assert!(!armor.accepts(1, &helmet));
        assert!(!armor.accepts(0, &sword));
        assert_eq!(armor.set_count(&helmet), 1);
        assert!(
            !ScreenKind::Inventory
                .rule(Name::Createdoutputcontainer)
                .unwrap()
                .accepts(50, &shield)
        );
    }
}
