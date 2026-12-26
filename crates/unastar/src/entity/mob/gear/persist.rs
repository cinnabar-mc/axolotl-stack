//! The equipment tags of a mob's saved NBT (the table is in the
//! `mob::persistence` module docs).
//!
//! `Mainhand` and `Offhand` are lists of one item compound, `Armor` a list
//! of four (head, chest, legs, feet); an empty slot is an item compound
//! with an empty `Name` and `Count` 0. An item compound carries `Name`
//! (String), `Count` (Byte), `Damage` (Short, the data value), `WasPickedUp`
//! (Byte), the `Block` of a block item and, when the item has one, its `tag` compound
//! (enchantments, wear). `SlotDropChances` lists the slots with a recorded drop chance as
//! `{Slot: String, DropChance: Float}`; `canPickupItems` and
//! `hasSetCanPickupItems` (Bytes) keep the `pickup_based_on_chance` roll.
//!
//! A mob that wears something on its body ([`super::body`]) has it as a fifth
//! entry of `Armor`.
//!
//! `PendingEquip` (a list of one item compound) and `OwesTrade` (Byte) are our
//! own: an item the mob has taken and not put on yet, and a trade it owes for
//! currency it kept. Without them a save in between would lose the item.
//!
//! What the actor carries (`minecraft:inventory`) is the list `ChestItems`: an
//! item compound with its `Slot` (Byte) per slot, empty ones included, and
//! `InventoryVersion` (String) beside it. BDS 1.26.51 puts these two into the
//! item it gives for picking an empty chest minecart or chest boat with its
//! data (`actor_pick_items.json`), and the Minecraft Wiki gives the same form
//! for saved actors ("Entity format/Components"). Missing slots are empty.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use zuri_nbt::{NBTTag, tag};

use super::body::BodyGear;
use super::inventory::MobInventory;
use super::{
    CanPickUpLoot, GearItem, GearSlot, MobEquipment, PendingEquip, spawn::roll_loot_pickup,
};
use crate::block_entity::{block_of, is_no_item, item_of_today, with_saved_data};
use crate::entity::mob::ai::admire::OwesTrade;
use crate::entity::mob::components::{BarterConfig, PickupItemsGoal};
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, with_item_tag};
use crate::server::game::saved_stack;
use crate::server::game::types::ItemRegistryResource;

/// Why the saved equipment of a mob cannot be restored.
#[derive(Debug, thiserror::Error)]
pub enum GearDecodeError {
    #[error("equipment tag {name} is not {kind}")]
    WrongType {
        name: &'static str,
        kind: &'static str,
    },
    #[error("equipment list {name} has {len} items, not {expected}")]
    WrongLength {
        name: &'static str,
        len: usize,
        expected: usize,
    },
    #[error("SlotDropChances names unknown slot {0:?}")]
    UnknownSlot(String),
    #[error("equipped item {0} is not in the item registry")]
    UnknownItem(String),
    #[error("ChestItems slot {slot} is outside the mob's {size} slots")]
    InventorySlot { slot: u8, size: usize },
}

fn list(values: impl IntoIterator<Item = NBTTag>) -> NBTTag {
    NBTTag::List(tag::List(values.into_iter().collect()))
}

fn byte(value: bool) -> NBTTag {
    NBTTag::Byte(tag::Byte(u8::from(value)))
}

pub(in crate::entity::mob) fn item_nbt(item: &GearItem) -> NBTTag {
    let stack = &item.stack;
    if stack.is_empty() {
        return NBTTag::Compound(
            tag::Compound::builder()
                .with_string("Name", "")
                .with_byte("Count", 0u8)
                .with_short("Damage", 0i16)
                .with_byte("WasPickedUp", 0u8)
                .build(),
        );
    }
    let mut compound = tag::Compound::builder()
        .with_string("Name", stack.item_id())
        .with_byte("Count", stack.count)
        .with_short("Damage", stack.damage)
        .with_byte("WasPickedUp", u8::from(item.picked_up))
        .build();
    if let Some(block) = block_of(stack) {
        compound.0.insert("Block".to_owned(), block);
    }
    if let Some(item_tag) = item_tag(stack) {
        compound
            .0
            .insert("tag".to_owned(), NBTTag::Compound(item_tag));
    }
    NBTTag::Compound(compound)
}

/// `InventoryVersion`: the game version whose item form `ChestItems` has.
const INVENTORY_VERSION: &str = "1.26.51";
const PENDING: &str = "PendingEquip";
const OWES_TRADE: &str = "OwesTrade";

/// The tags of what `mob` carries, none for a mob without an inventory.
pub(crate) fn save_inventory(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let Some(inventory) = world.get::<MobInventory>(mob) else {
        return Vec::new();
    };
    let carried = (0u8..).zip(inventory.slots()).map(|(slot, stack)| {
        let mut item = item_nbt(&GearItem {
            stack: stack.clone(),
            picked_up: true,
        });
        if let NBTTag::Compound(item) = &mut item {
            let slot = NBTTag::Byte(tag::Byte(slot));
            item.0.insert("Slot".to_owned(), slot);
        }
        item
    });
    vec![
        ("ChestItems", list(carried)),
        ("InventoryVersion", NBTTag::String(INVENTORY_VERSION.into())),
    ]
}

/// Put the saved `ChestItems` back into `mob`'s inventory, which its
/// composition already gave it.
fn restore_inventory(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), GearDecodeError> {
    let saved = match fields.get("ChestItems") {
        None => return Ok(()),
        Some(NBTTag::List(saved)) => &saved.0,
        Some(_) => {
            return Err(GearDecodeError::WrongType {
                name: "ChestItems",
                kind: "a list",
            });
        }
    };
    let Some(mut inventory) = world.get::<MobInventory>(mob).cloned() else {
        return Ok(());
    };
    for tag in saved {
        let (stack, _) = read_item(world, tag, "ChestItems")?;
        if stack.is_empty() {
            continue;
        }
        let Some(NBTTag::Byte(slot)) = compound(tag, "ChestItems")?.get("Slot") else {
            return Err(GearDecodeError::WrongType {
                name: "ChestItems",
                kind: "a list of items with a Byte Slot",
            });
        };
        if !inventory.set(usize::from(slot.0), stack) {
            return Err(GearDecodeError::InventorySlot {
                slot: slot.0,
                size: inventory.size(),
            });
        }
    }
    world.entity_mut(mob).insert(inventory);
    Ok(())
}

/// The equipment and inventory tags of `mob`, empty for a mob without
/// either.
pub fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let mut out = save_inventory(world, mob);
    if let Some(equipment) = world.get::<MobEquipment>(mob) {
        let item = |slot| item_nbt(equipment.item(slot));
        out.push(("Mainhand", list([item(GearSlot::Mainhand)])));
        out.push(("Offhand", list([item(GearSlot::Offhand)])));
        out.push(("Armor", list(GearSlot::ARMOUR.map(item))));
        let chances: Vec<NBTTag> = GearSlot::ALL
            .into_iter()
            .filter_map(|slot| {
                let chance = equipment.drop_chance(slot)?;
                Some(NBTTag::Compound(
                    tag::Compound::builder()
                        .with_string("Slot", slot.name())
                        .with_float("DropChance", chance)
                        .build(),
                ))
            })
            .collect();
        if !chances.is_empty() {
            out.push(("SlotDropChances", list(chances)));
        }
    }
    if let Some(BodyGear(worn)) = world.get::<BodyGear>(mob) {
        let worn = item_nbt(&GearItem {
            stack: worn.clone(),
            picked_up: true,
        });
        let armour = out.iter_mut().find_map(|(name, tag)| match tag {
            NBTTag::List(armour) if *name == "Armor" => Some(armour),
            _ => None,
        });
        if let Some(armour) = armour {
            armour.0.push(worn);
        } else {
            let bare = GearSlot::ARMOUR.map(|_| item_nbt(&GearItem::default()));
            out.push(("Armor", list(bare.into_iter().chain([worn]))));
        }
    } else if let Some(armour) = out.iter_mut().find_map(|(name, tag)| match tag {
        NBTTag::List(armour) if *name == "Armor" => Some(armour),
        _ => None,
    }) {
        // BDS always lists the body as well.
        armour.0.push(item_nbt(&GearItem::default()));
    }
    if let Some(CanPickUpLoot(can)) = world.get::<CanPickUpLoot>(mob) {
        out.push(("canPickupItems", byte(*can)));
        out.push(("hasSetCanPickupItems", byte(true)));
    }
    if let Some(PendingEquip(stack)) = world.get::<PendingEquip>(mob) {
        let item = GearItem {
            stack: stack.clone(),
            picked_up: true,
        };
        out.push((PENDING, list([item_nbt(&item)])));
    }
    if world.get::<OwesTrade>(mob).is_some() {
        out.push((OWES_TRADE, byte(true)));
    }
    out
}

fn compound<'a>(
    tag: &'a NBTTag,
    name: &'static str,
) -> Result<&'a HashMap<String, NBTTag>, GearDecodeError> {
    match tag {
        NBTTag::Compound(compound) => Ok(&compound.0),
        _ => Err(GearDecodeError::WrongType {
            name,
            kind: "an item compound",
        }),
    }
}

pub(in crate::entity::mob) fn read_item(
    world: &World,
    tag: &NBTTag,
    name: &'static str,
) -> Result<(ItemStack, bool), GearDecodeError> {
    let fields = compound(tag, name)?;
    let wrong = |kind| GearDecodeError::WrongType { name, kind };
    let item_id = match fields.get("Name") {
        Some(NBTTag::String(value)) => value.0.as_str(),
        None => "",
        Some(_) => return Err(wrong("an item with a String Name")),
    };
    let count = match fields.get("Count") {
        Some(NBTTag::Byte(value)) => value.0,
        None => 0,
        Some(_) => return Err(wrong("an item with a Byte Count")),
    };
    if is_no_item(fields) || count == 0 {
        return Ok((ItemStack::empty(), false));
    }
    if !matches!(fields.get("Damage"), None | Some(NBTTag::Short(_))) {
        return Err(wrong("an item with a Short Damage"));
    }
    let today = world
        .get_resource::<ItemRegistryResource>()
        .and_then(|items| item_of_today(fields, &items.0));
    let (item_id, damage) =
        today.ok_or_else(|| GearDecodeError::UnknownItem(item_id.to_owned()))?;
    let picked_up = match fields.get("WasPickedUp") {
        Some(NBTTag::Byte(value)) => value.0 != 0,
        None => false,
        Some(_) => return Err(wrong("an item with a Byte WasPickedUp")),
    };
    let mut stack =
        saved_stack(world, &item_id, count).ok_or(GearDecodeError::UnknownItem(item_id))?;
    match fields.get("tag") {
        None => {}
        Some(NBTTag::Compound(item_tag)) => stack = with_item_tag(&stack, item_tag.clone()),
        Some(_) => return Err(wrong("an item with a compound tag")),
    }
    Ok((with_saved_data(stack, damage), picked_up))
}

fn items<'a>(
    fields: &'a HashMap<String, NBTTag>,
    name: &'static str,
    expected: usize,
) -> Result<Option<&'a [NBTTag]>, GearDecodeError> {
    match fields.get(name) {
        None => Ok(None),
        Some(NBTTag::List(list)) if list.0.len() == expected => Ok(Some(&list.0)),
        Some(NBTTag::List(list)) => Err(GearDecodeError::WrongLength {
            name,
            len: list.0.len(),
            expected,
        }),
        Some(_) => Err(GearDecodeError::WrongType {
            name,
            kind: "a list",
        }),
    }
}

/// Restore the saved equipment and inventory of `mob` from its actor compound
/// `fields`.
/// The composition is already re-applied, so authored drop chances are in
/// place; saved ones override them.
pub fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), GearDecodeError> {
    restore_inventory(world, mob, fields)?;
    let mut worn = ItemStack::empty();
    let mut saved = Vec::new();
    for (name, slots) in [
        ("Mainhand", &[GearSlot::Mainhand][..]),
        ("Offhand", &[GearSlot::Offhand][..]),
        ("Armor", &GearSlot::ARMOUR[..]),
    ] {
        let body = match fields.get(name) {
            Some(NBTTag::List(list)) if name == "Armor" => list.0.get(slots.len()),
            _ => None,
        };
        if let Some(body) = body {
            worn = read_item(world, body, name)?.0;
        }
        let expected = slots.len() + usize::from(body.is_some());
        if let Some(list) = items(fields, name, expected)? {
            for (slot, tag) in slots.iter().zip(list) {
                saved.push((*slot, read_item(world, tag, name)?));
            }
        }
    }
    let mut chances = Vec::new();
    match fields.get("SlotDropChances") {
        None => {}
        Some(NBTTag::List(list)) => {
            for entry in &list.0 {
                let entry = compound(entry, "SlotDropChances")?;
                let wrong = || GearDecodeError::WrongType {
                    name: "SlotDropChances",
                    kind: "a list of {Slot: String, DropChance: Float}",
                };
                let (Some(NBTTag::String(slot)), Some(NBTTag::Float(chance))) =
                    (entry.get("Slot"), entry.get("DropChance"))
                else {
                    return Err(wrong());
                };
                let slot = GearSlot::from_name(&slot.0)
                    .ok_or_else(|| GearDecodeError::UnknownSlot(slot.0.clone()))?;
                chances.push((slot, chance.0));
            }
        }
        Some(_) => {
            return Err(GearDecodeError::WrongType {
                name: "SlotDropChances",
                kind: "a list",
            });
        }
    }
    let flag = |name: &'static str| match fields.get(name) {
        None => Ok(false),
        Some(NBTTag::Byte(value)) => Ok(value.0 != 0),
        Some(_) => Err(GearDecodeError::WrongType {
            name,
            kind: "a Byte",
        }),
    };
    let can_pickup = flag("canPickupItems")?;
    let has_set = flag("hasSetCanPickupItems")?;
    let owes_trade = flag(OWES_TRADE)?;
    if let Some([tag]) = items(fields, PENDING, 1)? {
        let (stack, _) = read_item(world, tag, PENDING)?;
        if !stack.is_empty() {
            world.entity_mut(mob).insert(PendingEquip(stack));
        }
    }
    if owes_trade && world.get::<BarterConfig>(mob).is_some() {
        world.entity_mut(mob).insert(OwesTrade);
    }

    if !worn.is_empty() {
        world.entity_mut(mob).insert(BodyGear(worn));
    }
    let has_equipment = world.get::<MobEquipment>(mob).is_some();
    if has_equipment || !chances.is_empty() || saved.iter().any(|(_, (s, _))| !s.is_empty()) {
        let mut entity = world.entity_mut(mob);
        let mut equipment = entity.take::<MobEquipment>().unwrap_or_default();
        for (slot, (stack, picked_up)) in saved {
            equipment.set(slot, stack, picked_up);
        }
        for (slot, chance) in chances {
            equipment.set_drop_chance(slot, Some(chance));
        }
        entity.insert(equipment);
    }
    if has_set {
        world.entity_mut(mob).insert(CanPickUpLoot(can_pickup));
    } else if world
        .get::<PickupItemsGoal>(mob)
        .is_some_and(|goal| goal.pickup_based_on_chance)
    {
        // A record without the roll rolls it now, as a reload does.
        roll_loot_pickup(world, mob);
    }
    Ok(())
}
