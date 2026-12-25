//! What an actor carries and wears in slots: `minecraft:inventory` and
//! `minecraft:equippable` (run by `mob::mounts::{storage, screen}`; the
//! slots themselves are `mob::gear::inventory`), and `minecraft:item_hopper`
//! (run by `server::game::containers`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use bevy_ecs::world::EntityWorldMut;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use thiserror::Error;
use unastar_data::actor_components::body;
use unastar_data::item_identity::qualify;

use super::common::{
    ItemMatcher, ItemNameError, SelfEvent, SelfEventError, insert, insert_infallible, self_event,
};
use crate::entity::components::Position;
use crate::entity::definition::flags::register_flag;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::spawn_item_drop;
use crate::entity::vehicle::container_data;
use crate::item::ItemStack;

/// Why an inventory or its equipment slots cannot be compiled.
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("inventory {0} is not implemented")]
    Inventory(&'static str),
    #[error("equippable slot {0} is no inventory slot")]
    Slot(i32),
    #[error(transparent)]
    Item(#[from] ItemNameError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
}

impl ComponentError for StorageError {}

/// The most slots a mob's inventory may have; vanilla's largest has 27.
const MAX_INVENTORY_SLOTS: i32 = 64;

/// The screen an inventory opens as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryScreen {
    /// Nobody opens it.
    None,
    /// `horse`: the mounts' screen.
    Horse,
    /// `minecart_chest`.
    MinecartChest,
    /// `minecart_hopper`.
    MinecartHopper,
    /// `chest_boat`.
    ChestBoat,
}

impl InventoryScreen {
    /// The `ContainerType` on the wire: -9 on the BDS 1.26.51 piglin summon,
    /// 10, 11 and 34 on those of the chest minecart, the hopper minecart and
    /// the chest boat, 12 for a mount's screen (Mojang's protocol docs).
    pub const fn wire_type(self) -> i8 {
        match self {
            Self::None => -9,
            Self::Horse => 12,
            Self::MinecartChest => 10,
            Self::MinecartHopper => 11,
            Self::ChestBoat => 34,
        }
    }

    /// Whether it is a plain container, all of whose slots take anything.
    pub const fn is_plain(self) -> bool {
        match self {
            Self::None | Self::Horse => false,
            Self::MinecartChest | Self::MinecartHopper | Self::ChestBoat => true,
        }
    }
}

/// `minecraft:inventory`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct InventoryConfig {
    pub screen: InventoryScreen,
    pub size: usize,
    /// Its items stay with the mob when it dies.
    pub private: bool,
    /// Only the owner opens it.
    pub restrict_to_owner: bool,
    /// Chest slots for each point of the mob's `minecraft:strength`; 0 when
    /// its strength does not matter.
    pub per_strength: usize,
    /// `can_be_siphoned_from`: hoppers take items out of it.
    pub siphoned: bool,
}

/// `minecraft:item_hopper`: it takes items from the container above it, or
/// that lie around it.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ItemHopper {
    /// Ticks until it takes the next item.
    pub cooldown: u8,
}

/// One `minecraft:equippable` slot.
#[derive(Debug, Clone, PartialEq)]
pub struct EquipSlot {
    /// The inventory slot. Equipment takes the first slots of the inventory in
    /// the order of its numbers, whatever they are: a llama's carpet, number 1
    /// and alone, is in slot 0, where its `minecraft:interact` rows put it, in
    /// front of the 15 slots of the strongest llama's chest (decision 0109).
    pub slot: usize,
    /// The authored number: which kind of slot the client shows (0 the
    /// saddle's, 1 the body's).
    pub number: i32,
    pub accepted: Arc<[ItemMatcher]>,
    /// The accepted items and the empty slot's picture under their authored
    /// names, as the client is told them.
    pub accepted_names: Arc<[Arc<str>]>,
    pub shown_name: Option<Arc<str>>,
    pub on_equip: Option<SelfEvent>,
    pub on_unequip: Option<SelfEvent>,
}

impl EquipSlot {
    pub fn takes(&self, stack: &ItemStack) -> bool {
        !stack.is_empty()
            && self
                .accepted
                .iter()
                .any(|item| item.matches(stack.item_id(), stack.damage))
    }
}

/// `minecraft:equippable`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct EquippableConfig(pub Arc<[EquipSlot]>);

impl EquippableConfig {
    /// What inventory slot `slot` is equipped with, if it is no plain one.
    pub fn slot(&self, slot: usize) -> Option<&EquipSlot> {
        self.0.iter().find(|equip| equip.slot == slot)
    }

    /// The slot authored as number `number`.
    pub fn numbered(&self, number: i32) -> Option<&EquipSlot> {
        self.0.iter().find(|equip| equip.number == number)
    }
}

/// Register the inventory component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    register_flag::<body::IsChested, { actor_flags::CHESTED }>(builder)?;
    builder.register(
        |b: body::Inventory| Ok(compile_inventory(&b)?),
        |config: &InventoryConfig, entity| {
            if !entity.contains::<MobInventory>() {
                entity.insert(MobInventory::new(config.size, config.private));
            }
            entity.insert(*config);
            // The command block minecart shows its command block's.
            let (container_type, size) = entity
                .get::<MobKind>()
                .and_then(|kind| container_data(kind.0.actor_type?))
                .unwrap_or((config.screen.wire_type(), config.size as i32));
            show_container(entity, container_type, size);
            // On BDS 1.26.51's villager and panda summons, not on the piglin's.
            set_flag(entity, actor_flags::CONTAINER_IS_PRIVATE, config.private);
            show_slots_per_strength(entity, config.per_strength);
        },
        |entity| {
            entity.remove::<InventoryConfig>();
            show_container(entity, 0, 0);
            show_slots_per_strength(entity, 0);
            empty_out(entity);
        },
    )?;
    insert_infallible(builder, |_: body::ItemHopper| ItemHopper::default())?;
    insert(builder, compile_equippable)
}

fn show_container(entity: &mut EntityWorldMut<'_>, container_type: i8, size: i32) {
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_byte(ids::CONTAINER_TYPE, container_type);
        metadata.set_int(ids::CONTAINER_SIZE, size);
    }
}

/// The client works the size of a llama's chest out itself.
fn show_slots_per_strength(entity: &mut EntityWorldMut<'_>, slots: usize) {
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_int(ids::CONTAINER_STRENGTH_MODIFIER, slots as i32);
    }
}

/// The inventory goes: what was in it falls to the ground, so no change of
/// component groups loses items.
fn empty_out(entity: &mut EntityWorldMut<'_>) {
    let Some(inventory) = entity.take::<MobInventory>() else {
        return;
    };
    let Some(feet) = entity.get::<Position>().map(|position| position.0) else {
        return;
    };
    let left: Vec<ItemStack> = inventory.items().cloned().collect();
    if left.is_empty() {
        return;
    }
    entity.world_scope(|world| {
        for stack in left {
            spawn_item_drop(world, feet, stack, None);
        }
    });
}

fn compile_inventory(b: &body::Inventory) -> Result<InventoryConfig, StorageError> {
    let screen = match b.container_type.as_str() {
        "none" => InventoryScreen::None,
        "horse" => InventoryScreen::Horse,
        "minecart_chest" => InventoryScreen::MinecartChest,
        "minecart_hopper" => InventoryScreen::MinecartHopper,
        "chest_boat" => InventoryScreen::ChestBoat,
        _ => return Err(StorageError::Inventory("container_type")),
    };
    let per_strength = usize::try_from(b.additional_slots_per_strength)
        .map_err(|_| StorageError::Inventory("additional_slots_per_strength"))?;
    if !(0..=MAX_INVENTORY_SLOTS).contains(&b.inventory_size) {
        return Err(StorageError::Inventory("inventory_size"));
    }
    Ok(InventoryConfig {
        screen,
        size: b.inventory_size as usize,
        private: b.private,
        restrict_to_owner: b.restrict_to_owner,
        siphoned: b.can_be_siphoned_from,
        per_strength,
    })
}

pub(crate) fn compile_equippable(b: body::Equippable) -> Result<EquippableConfig, StorageError> {
    let name = |name: &String| -> Arc<str> { Arc::from(&*qualify(name)) };
    let mut authored: Vec<_> = b.slots.iter().collect();
    authored.sort_by_key(|slot| slot.slot);
    let slots = authored
        .into_iter()
        .enumerate()
        .map(|(index, slot)| {
            if !(0..MAX_INVENTORY_SLOTS).contains(&slot.slot) {
                return Err(StorageError::Slot(slot.slot));
            }
            Ok(EquipSlot {
                slot: index,
                number: slot.slot,
                accepted: super::common::items(slot.accepted_items.iter().map(String::as_str))?,
                accepted_names: slot.accepted_items.iter().map(name).collect(),
                shown_name: slot.item.as_ref().map(name),
                on_equip: slot.on_equip.as_ref().map(self_event).transpose()?,
                on_unequip: slot.on_unequip.as_ref().map(self_event).transpose()?,
            })
        })
        .collect::<Result<Vec<_>, StorageError>>()?;
    Ok(EquippableConfig(slots.into()))
}
