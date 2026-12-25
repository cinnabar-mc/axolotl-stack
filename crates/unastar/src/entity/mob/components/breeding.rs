//! Growth and breeding components: `minecraft:ageable`,
//! `minecraft:breedable` and `minecraft:offspring` (run by `mob::life`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{
    self, BreedItem, BreedsWith, EventTrigger, FeedItem, InheritedProperties,
};
use unastar_data::actor_components::provisional::BREEDABLE_MUTATION_FACTOR;
use unastar_rules::filter::Filter;

use super::common::{
    FilterError, ItemMatcher, ItemNameError, SelfEvent, SelfEventError, filter, insert,
    insert_infallible, items, self_event,
};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::constants;
use crate::entity::mob::life::ageing::BabyAge;

/// Why an ageing or breeding body cannot be compiled.
#[derive(Debug, Error)]
pub enum BreedingError {
    #[error("ageable transform items are not implemented")]
    AgeableExtras,
    #[error("environment requirements are not implemented")]
    BreedableExtras,
    #[error(transparent)]
    Item(#[from] ItemNameError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error(transparent)]
    Filter(#[from] FilterError),
}

impl ComponentError for BreedingError {}

/// One accepted `feed_items` entry of `minecraft:ageable`.
#[derive(Debug, Clone, PartialEq)]
pub struct FeedEntry {
    pub item: ItemMatcher,
    /// Fraction of `duration` removed from the remaining growth time.
    pub growth: f32,
    /// What feeding one leaves in the player's hand (`result_item`).
    pub result: Option<ItemMatcher>,
}

/// `minecraft:ageable`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct AgeableConfig {
    /// Seconds until the baby grows up.
    pub duration: f32,
    pub feed_items: Arc<[FeedEntry]>,
    pub pause_growth_items: Arc<[ItemMatcher]>,
    pub reset_growth_items: Arc<[ItemMatcher]>,
    pub grow_up: Option<SelfEvent>,
    /// Items a baby drops as it grows up.
    pub drop_items: Arc<[ItemMatcher]>,
    /// Must pass (the player as `other`) for the baby to take an item.
    pub interact_filter: Option<Filter>,
}

/// `minecraft:breedable`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct BreedableConfig {
    pub require_tame: bool,
    pub require_full_health: bool,
    /// A sitting mob may breed.
    pub allow_sitting: bool,
    pub breed_items: Arc<[ItemMatcher]>,
    /// The breed items that leave something in the player's hand, and what.
    pub breed_results: Arc<[(ItemMatcher, ItemMatcher)]>,
    /// Actor identifiers this mob may mate with.
    pub breeds_with: Arc<[Arc<str>]>,
    /// Mating makes the mob pregnant instead of giving a baby: the event of
    /// the mate's kind fires on it.
    pub pregnancy: Option<Arc<[(Arc<str>, SelfEvent)]>>,
    /// Cooldown after mating, seconds.
    pub breed_cooldown: f32,
    pub extra_baby_chance: f32,
    /// Must pass (the player as `other`) for the mob to fall in love.
    pub love_filter: Option<Filter>,
}

/// `minecraft:offspring`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct OffspringConfig {
    /// `(mate identifier, baby identifier)`.
    pub pairs: Arc<[(Arc<str>, Arc<str>)]>,
    /// Properties copied from a parent to the baby.
    pub property_inheritance: Arc<[Arc<str>]>,
    /// `mutation_factor.variant`: the chance that a baby draws its own
    /// variant instead of a parent's.
    pub variant_mutation: f32,
    /// The baby of a pet belongs to the pet's owner.
    pub inherit_tamed: bool,
    /// The baby's `minecraft:color` is its parents' mixed.
    pub combine_parent_colors: bool,
}

/// Register the ageing and breeding component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Ageable| Ok(compile_ageable(b)?),
        // Growth starts with the component; a re-applied composition (or a
        // restored save) keeps the running deadline. A world without the
        // server tick clock counts from tick 0.
        |value: &AgeableConfig, entity| {
            entity.insert(value.clone());
            if !entity.contains::<BabyAge>() {
                let now = entity
                    .world()
                    .get_resource::<crate::ecs::resources::TickCounter>()
                    .map_or(0, |tick| tick.current);
                entity.insert(BabyAge::new(value, now));
            }
        },
        |entity| {
            entity.remove::<(AgeableConfig, BabyAge)>();
        },
    )?;
    insert(builder, compile_breedable)?;
    insert_infallible(builder, |b: body::Offspring| {
        let pairs: Vec<(Arc<str>, Arc<str>)> = b
            .offspring_pairs
            .unwrap_or_default()
            .into_iter()
            .map(|(mate, baby)| (Arc::from(mate), Arc::from(baby)))
            .collect();
        let property_inheritance: Vec<Arc<str>> = match b.property_inheritance {
            None => Vec::new(),
            Some(InheritedProperties::Names(names)) => names.into_iter().map(Arc::from).collect(),
            Some(InheritedProperties::ByProperty(map)) => map.into_keys().map(Arc::from).collect(),
        };
        OffspringConfig {
            pairs: pairs.into(),
            property_inheritance: property_inheritance.into(),
            variant_mutation: b
                .mutation_factor
                .map_or(BREEDABLE_MUTATION_FACTOR, |factor| factor.variant),
            inherit_tamed: b.inherit_tamed,
            combine_parent_colors: b.combine_parent_colors,
        }
    })
}

fn compile_ageable(b: body::Ageable) -> Result<AgeableConfig, BreedingError> {
    let feed_items = b
        .feed_items
        .unwrap_or_default()
        .iter()
        .map(|entry| {
            Ok(match entry {
                FeedItem::Item(name) => FeedEntry {
                    item: ItemMatcher::parse(name)?,
                    growth: constants::AGEABLE_FEED_GROWTH,
                    result: None,
                },
                FeedItem::Entry(entry) => FeedEntry {
                    item: ItemMatcher::parse(&entry.item)?,
                    growth: entry.growth.unwrap_or(constants::AGEABLE_FEED_GROWTH),
                    result: result_item(entry.result_item.as_deref())?,
                },
            })
        })
        .collect::<Result<Vec<_>, BreedingError>>()?;
    if b.transform_to_item.is_some() {
        return Err(BreedingError::AgeableExtras);
    }
    Ok(AgeableConfig {
        duration: b.duration,
        feed_items: feed_items.into(),
        pause_growth_items: items(b.pause_growth_items.iter().flatten().map(String::as_str))?,
        reset_growth_items: items(b.reset_growth_items.iter().flatten().map(String::as_str))?,
        grow_up: b.grow_up.as_ref().map(self_event).transpose()?,
        drop_items: items(b.drop_items.iter().flatten().map(String::as_str))?,
        interact_filter: b.interact_filters.as_ref().map(filter).transpose()?,
    })
}

fn result_item(name: Option<&str>) -> Result<Option<ItemMatcher>, ItemNameError> {
    name.map(ItemMatcher::parse).transpose()
}

fn compile_breedable(b: body::Breedable) -> Result<BreedableConfig, BreedingError> {
    let mut breed_items = Vec::new();
    let mut breed_results = Vec::new();
    for item in b.breed_items.unwrap_or_default() {
        let (name, result) = match &item {
            BreedItem::Item(name) => (name, None),
            BreedItem::Entry(entry) => (&entry.item, entry.result_item.as_deref()),
        };
        let item = ItemMatcher::parse(name)?;
        breed_results.extend(result_item(result)?.map(|result| (item.clone(), result)));
        breed_items.push(item);
    }
    let pregnancy = if b.causes_pregnancy {
        Some(mate_events(b.breeds_with.as_ref())?)
    } else {
        None
    };
    let breeds_with: Vec<Arc<str>> = match b.breeds_with {
        None => Vec::new(),
        Some(BreedsWith::ByMate(mates)) => mates.keys().map(|k| Arc::from(k.as_str())).collect(),
        Some(BreedsWith::One(entry)) => entry
            .mate_type
            .iter()
            .map(|m| Arc::from(m.as_str()))
            .collect(),
        Some(BreedsWith::Many(entries)) => entries
            .iter()
            .filter_map(|e| e.mate_type.as_deref())
            .map(Arc::from)
            .collect(),
    };
    if b.environment_requirements.is_some() {
        return Err(BreedingError::BreedableExtras);
    }
    Ok(BreedableConfig {
        require_tame: b.require_tame,
        require_full_health: b.require_full_health,
        allow_sitting: b.allow_sitting,
        breed_items: breed_items.into(),
        breed_results: breed_results.into(),
        breeds_with: breeds_with.into(),
        pregnancy,
        breed_cooldown: b.breed_cooldown,
        extra_baby_chance: b.extra_baby_chance,
        love_filter: b.love_filters.as_ref().map(filter).transpose()?,
    })
}

/// The event each kind of mate brings (`breeds_with`).
fn mate_events(mates: Option<&BreedsWith>) -> Result<Arc<[(Arc<str>, SelfEvent)]>, SelfEventError> {
    let trigger =
        |mate: &str, event: &EventTrigger| -> Result<(Arc<str>, SelfEvent), SelfEventError> {
            Ok((Arc::from(mate), self_event(event)?))
        };
    match mates {
        None => Ok(Arc::default()),
        Some(BreedsWith::ByMate(mates)) => mates
            .iter()
            .filter(|(_, event)| !event.event.is_empty())
            .map(|(mate, event)| trigger(mate, &EventTrigger::Trigger(event.clone())))
            .collect(),
        Some(BreedsWith::One(entry)) => mate_event_entries(std::slice::from_ref(entry), trigger),
        Some(BreedsWith::Many(entries)) => mate_event_entries(entries, trigger),
    }
}

fn mate_event_entries(
    entries: &[body::BreedsWithEntry],
    trigger: impl Fn(&str, &EventTrigger) -> Result<(Arc<str>, SelfEvent), SelfEventError>,
) -> Result<Arc<[(Arc<str>, SelfEvent)]>, SelfEventError> {
    entries
        .iter()
        .filter_map(|entry| Some((entry.mate_type.as_deref()?, entry.breed_event.as_ref()?)))
        .map(|(mate, event)| trigger(mate, event))
        .collect()
}
