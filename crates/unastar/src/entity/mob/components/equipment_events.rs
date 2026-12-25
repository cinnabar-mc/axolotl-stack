//! `minecraft:on_equipment_changed`: events a mob fires when one of its
//! equipment slots fills or empties (run by `mob::life::equipment_events`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body;

use super::common::SelfEvent;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::gear::GearSlot;
use crate::entity::mob::persistence::Restoring;
use crate::item::ItemStack;

/// Why the component cannot be compiled.
#[derive(Debug, Error)]
#[error("on_equipment_changed on the body armour slot is not implemented")]
pub struct BodySlotError;

impl ComponentError for BodySlotError {}

/// What a mob fires for one slot.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotEvents {
    pub slot: GearSlot,
    pub on_equip: Option<SelfEvent>,
    pub on_unequip: Option<SelfEvent>,
}

/// `minecraft:on_equipment_changed`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct OnEquipmentChanged(pub Arc<[SlotEvents]>);

/// What was in the slots of [`OnEquipmentChanged`] when its events last fired;
/// empty for a new mob. One restored from a save has none until it is first
/// looked at: what it was saved with is no change.
#[derive(Component, Debug, Clone, Default)]
pub struct SeenGear(pub Vec<ItemStack>);

/// Register the component kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    let event = |name: String| (!name.is_empty()).then(|| SelfEvent(Arc::from(name)));
    builder.register(
        move |b: body::OnEquipmentChanged| {
            let slots = b
                .slots
                .into_iter()
                .map(|entry| {
                    Ok(SlotEvents {
                        slot: GearSlot::from_body(entry.slot).ok_or(BodySlotError)?,
                        on_equip: event(entry.on_equip),
                        on_unequip: event(entry.on_unequip),
                    })
                })
                .collect::<Result<Vec<_>, BodySlotError>>()?;
            Ok(OnEquipmentChanged(slots.into()))
        },
        |config, entity| {
            entity.insert(config.clone());
            if !entity.contains::<Restoring>() {
                entity.insert(SeenGear::default());
            }
        },
        |entity| {
            entity.remove::<(OnEquipmentChanged, SeenGear)>();
        },
    )
}
