//! Interaction components: `minecraft:interact` and
//! `minecraft:spawn_egg_interaction` (run by `mob::interaction`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{
    self, CopperEventType, EquipmentSlot, FilterSubject, InteractVibrationType, ParticleType,
};
use unastar_rules::filter::{BuiltinTest, Filter, Subject};

use super::common::{
    FilterError, ItemMatcher, ItemNameError, SelfEvent, UnknownLootTable, filter, insert,
    loot_table,
};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::constants;
use crate::entity::mob::gear::GearSlot;
use crate::item::ItemStack;
use crate::server::game::vibration::GameEvent;

/// Why a `minecraft:interact` body cannot be compiled.
#[derive(Debug, Error)]
pub enum InteractError {
    #[error(
        "interaction effects beyond item use/transform/wear, slots, loot, particles and events are \
         not implemented"
    )]
    UnsupportedEffect,
    #[error("interaction slot {0:?} is neither an equipment nor an inventory slot nor the body")]
    Slot(String),
    #[error("particle_on_start particle {0:?} has no measured particle id")]
    UnmeasuredParticle(ParticleType),
    #[error("negative hurt_item {0}")]
    NegativeHurtItem(i32),
    #[error("negative health_amount {0}")]
    NegativeHealthAmount(i32),
    #[error("interaction event {event} targets {target:?}; only self is supported")]
    OtherTarget {
        event: String,
        target: FilterSubject,
    },
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Item(#[from] ItemNameError),
    #[error(transparent)]
    LootTable(#[from] UnknownLootTable),
}

impl ComponentError for InteractError {}

/// A slot of the mob that a row names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowSlot {
    /// Of its equipment (`slot.weapon.mainhand`).
    Gear(GearSlot),
    /// Of its inventory, by number (a mount's saddle and armour).
    Inventory(usize),
    /// `slot.armor.body` (`mob::gear::body`).
    Body,
}

impl RowSlot {
    fn parse(name: &str) -> Result<Self, InteractError> {
        if name == BODY_ARMOUR_SLOT {
            return Ok(Self::Body);
        }
        if let Ok(slot) = name.parse() {
            return Ok(Self::Inventory(slot));
        }
        serde_json::from_value::<EquipmentSlot>(name.into())
            .ok()
            .and_then(GearSlot::from_body)
            .map(Self::Gear)
            .ok_or_else(|| InteractError::Slot(name.to_owned()))
    }
}

/// One `minecraft:interact` entry (the subset vanilla passive mobs use).
#[derive(Debug, Clone, PartialEq)]
pub struct Interaction {
    pub filter: Option<Filter>,
    pub use_item: bool,
    pub swing: bool,
    pub transform_to_item: Option<ItemMatcher>,
    /// Durability the held item loses.
    pub hurt_item: i32,
    /// The slot one of the held item goes into.
    pub equip_slot: Option<RowSlot>,
    /// The items its filter asks for in a player's hands: the body slot, which
    /// has no list of its own, takes only these.
    pub hand_items: Arc<[ItemMatcher]>,
    /// The slot emptied onto the ground, and how far above the mob's feet.
    pub drop_slot: Option<(RowSlot, f32)>,
    /// The level event of waxing, unwaxing or scraping copper.
    pub copper_event: Option<i32>,
    /// Health the mob gains (the iron golem's repair).
    pub health_amount: f32,
    /// The player gives the mob an item to hold, or takes it back
    /// (`mob::interaction::handover`).
    pub give_item: bool,
    pub take_item: bool,
    /// Loot dropped at the mob.
    pub spawn_items: Option<SpawnItems>,
    /// Loot handed to the interacting player (`add_items`): the table name
    /// as the loot registry keys it.
    pub add_items: Option<Arc<str>>,
    /// `particle_on_start`: a particle where the interaction starts.
    pub particle: Option<InteractParticle>,
    /// Fired on the mob once the interaction ran.
    pub on_interact: Option<SelfEvent>,
    /// Ticks the mob ignores rows with a cooldown after this row ran.
    pub cooldown_ticks: u32,
    pub play_sounds: Arc<[Arc<str>]>,
    pub interact_text: Arc<str>,
    /// The mob takes the used item to admire it, and trades for it when its
    /// `shareables` call the item currency.
    pub admire: bool,
    /// Only currency will do.
    pub barter: bool,
    /// The row does nothing this long after an actor hurt the mob.
    pub hurt_ticks: u64,
    /// What others hear of it.
    pub(crate) vibration: Option<GameEvent>,
}

impl Interaction {
    /// Whether `item` may go into the row's slot by what the row says.
    pub fn equips(&self, item: &ItemStack) -> bool {
        self.equip_slot != Some(RowSlot::Body)
            || self
                .hand_items
                .iter()
                .any(|wanted| wanted.matches(item.item_id(), item.damage))
    }

    /// Whether the row is about an item changing hands.
    pub fn hands_over(&self) -> bool {
        self.give_item || self.take_item
    }
}

/// An interaction's `spawn_items`: a loot table rolled for the mob.
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnItems {
    /// The table name as the loot registry keys it.
    pub table: Arc<str>,
    /// Height above the mob's feet the items appear at.
    pub y_offset: f32,
}

/// An interaction's `particle_on_start`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractParticle {
    /// The particle id (the level event's data).
    pub particle: i32,
    /// Height above the middle of the mob's box.
    pub y_offset: f32,
    /// Moved one block towards the interacting player.
    pub towards_interactor: bool,
}

/// `minecraft:interact`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct InteractConfig {
    pub interactions: Arc<[Interaction]>,
}

/// `minecraft:spawn_egg_interaction`: using this mob's spawn egg on it
/// spawns a baby.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpawnEggInteraction;

/// Register the interaction component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, |b: body::Interact| {
        let wears_out = b
            .interactions
            .iter()
            .any(|row| row.repair_entity_item.slot.as_deref() == Some(BODY_ARMOUR_SLOT));
        let interactions = b
            .interactions
            .iter()
            .filter(|row| !(wears_out && wears_body_armour(row)))
            .map(compile_interaction)
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, InteractError>(InteractConfig {
            interactions: interactions.into(),
        })
    })?;
    builder.register(
        |_: body::SpawnEggInteraction| Ok(SpawnEggInteraction),
        |value, entity| {
            entity.insert(*value);
        },
        |entity| {
            entity.remove::<SpawnEggInteraction>();
        },
    )
}

/// A row that puts on, takes off or repairs something on the mob's body. Those
/// of the wolf, whose armour is repaired and so wears out, are left out: how
/// much damage it takes for the wolf is not measured.
fn wears_body_armour(row: &body::InteractionData) -> bool {
    [
        &row.equip_item_slot,
        &row.drop_item_slot,
        &row.repair_entity_item.slot,
    ]
    .into_iter()
    .flatten()
    .any(|slot| slot == BODY_ARMOUR_SLOT)
}

/// The slot horse, llama and wolf armour and harnesses are worn in.
const BODY_ARMOUR_SLOT: &str = "slot.armor.body";

/// Vanilla's interaction rows use only a subset of the published fields;
/// anything that would need an unimplemented effect rejects the definition.
fn compile_interaction(row: &body::InteractionData) -> Result<Interaction, InteractError> {
    if row.barter && !row.admire
        || !row.spawn_entities.is_empty()
        || row.repair_entity_item.slot.is_some()
    {
        return Err(InteractError::UnsupportedEffect);
    }
    if row.hurt_item < 0 {
        return Err(InteractError::NegativeHurtItem(row.hurt_item));
    }
    if row.health_amount < 0 {
        return Err(InteractError::NegativeHealthAmount(row.health_amount));
    }
    let on_interact = if row.on_interact.event.is_empty() {
        None
    } else if row.on_interact.target != FilterSubject::SelfValue {
        return Err(InteractError::OtherTarget {
            event: row.on_interact.event.clone(),
            target: row.on_interact.target,
        });
    } else {
        Some(SelfEvent(Arc::from(row.on_interact.event.as_str())))
    };
    Ok(Interaction {
        filter: row.on_interact.filters.as_ref().map(filter).transpose()?,
        use_item: row.use_item,
        swing: row.swing,
        transform_to_item: (!row.transform_to_item.is_empty())
            .then(|| ItemMatcher::parse(&row.transform_to_item))
            .transpose()?,
        hurt_item: row.hurt_item,
        equip_slot: row
            .equip_item_slot
            .as_deref()
            .map(RowSlot::parse)
            .transpose()?,
        hand_items: hand_items(row)?,
        drop_slot: row
            .drop_item_slot
            .as_deref()
            .map(RowSlot::parse)
            .transpose()?
            .map(|slot| (slot, row.drop_item_y_offset)),
        copper_event: match row.particle_on_start.copper_event {
            CopperEventType::None => None,
            CopperEventType::WaxOn => Some(constants::LEVEL_EVENT_WAX_ON),
            CopperEventType::WaxOff => Some(constants::LEVEL_EVENT_WAX_OFF),
            CopperEventType::Scrape => Some(constants::LEVEL_EVENT_COPPER_SCRAPE),
        },
        health_amount: row.health_amount as f32,
        give_item: row.give_item,
        take_item: row.take_item,
        spawn_items: (!row.spawn_items.table.is_empty())
            .then(|| {
                Ok::<_, UnknownLootTable>(SpawnItems {
                    table: loot_table(&row.spawn_items.table)?,
                    y_offset: row.spawn_items.y_offset,
                })
            })
            .transpose()?,
        add_items: (!row.add_items.table.is_empty())
            .then(|| loot_table(&row.add_items.table))
            .transpose()?,
        particle: compile_particle(&row.particle_on_start)?,
        on_interact,
        cooldown_ticks: (row.cooldown.max(0.0) * constants::TICKS_PER_SECOND) as u32,
        play_sounds: row
            .play_sounds
            .iter()
            .map(|s| Arc::from(s.as_str()))
            .collect(),
        interact_text: Arc::from(row.interact_text.as_str()),
        admire: row.admire,
        barter: row.barter,
        hurt_ticks: (row.cooldown_after_being_attacked.max(0.0) * constants::TICKS_PER_SECOND)
            as u64,
        vibration: match row.vibration {
            InteractVibrationType::None => None,
            InteractVibrationType::EntityAct => Some(GameEvent::EntityAct),
            InteractVibrationType::EntityDie => Some(GameEvent::EntityDie),
            InteractVibrationType::EntityInteract => Some(GameEvent::EntityInteract),
            InteractVibrationType::Shear => Some(GameEvent::Shear),
        },
    })
}

/// The items `row`'s filter asks for in the hands of the player.
fn hand_items(row: &body::InteractionData) -> Result<Arc<[ItemMatcher]>, InteractError> {
    let Some(filter) = row.on_interact.filters.as_ref().map(filter).transpose()? else {
        return Ok(Arc::from([]));
    };
    let mut names = Vec::new();
    filter.for_each_test(&mut |test| {
        if test.builtin() == Some(BuiltinTest::HasEquipment)
            && test.subject == Subject::Other
            && test.domain_str() == Some("hand")
        {
            names.extend(test.value.as_str().map(str::to_owned));
        }
    });
    let items = names.iter().map(|name| ItemMatcher::parse(name));
    Ok(items.collect::<Result<_, _>>()?)
}

/// The known particle ids; any other particle rejects the definition.
fn compile_particle(
    data: &body::InteractParticleData,
) -> Result<Option<InteractParticle>, InteractError> {
    let particle = match data.particle_type {
        ParticleType::None => return Ok(None),
        ParticleType::Smoke => constants::SMOKE_PARTICLE,
        ParticleType::Largeexplode => constants::LARGEEXPLODE_PARTICLE,
        ParticleType::Food => constants::FOOD_PARTICLE,
        other => return Err(InteractError::UnmeasuredParticle(other)),
    };
    Ok(Some(InteractParticle {
        particle,
        y_offset: data.particle_y_offset,
        towards_interactor: data.particle_offset_towards_interactor,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::test_support::stack;

    /// The filter of the harness row passes with a harness in either hand, and
    /// what goes on is the item in the main one: it must be a harness itself.
    #[test]
    fn the_body_slot_takes_only_what_its_row_names() {
        let definition = unastar_data::actor_definitions::get("minecraft:happy_ghast").unwrap();
        let group = &definition.component_groups["minecraft:adult_unharnessed"];
        let body: body::Interact =
            serde_json::from_value(group["minecraft:interact"].clone()).unwrap();
        let row = compile_interaction(&body.interactions[0]).unwrap();
        assert_eq!(row.equip_slot, Some(RowSlot::Body));
        assert_eq!(row.hand_items.len(), 16);
        assert!(row.equips(&stack("minecraft:pink_harness", 1)));
        assert!(!row.equips(&stack("minecraft:diamond", 1)));
    }
}
