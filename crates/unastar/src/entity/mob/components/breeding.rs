//! Growth and breeding components: `minecraft:ageable`,
//! `minecraft:breedable` and `minecraft:offspring` (run by `mob::life`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{
    self, BreedItem, BreedsWith, BreedsWithEntry, EventTrigger, FeedItem, InheritedProperties,
    MutationStrategy, VariantInterval,
};
use unastar_data::actor_components::provisional::BREEDABLE_MUTATION_FACTOR;
use unastar_rules::filter::Filter;

use super::common::{
    FilterError, ItemMatcher, ItemNameError, SelfEvent, SelfEventError, UnknownBlock, block_entry,
    filter, insert, insert_infallible, items, self_event,
};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::constants;
use crate::entity::mob::life::ageing::BabyAge;

/// Why an ageing or breeding body cannot be compiled.
#[derive(Debug, Error)]
pub enum BreedingError {
    #[error("ageable transform items are not implemented")]
    AgeableExtras,
    #[error(transparent)]
    Block(#[from] UnknownBlock),
    #[error(transparent)]
    Item(#[from] ItemNameError),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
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

/// One `environment_requirements` entry of `minecraft:breedable`.
#[derive(Debug, Clone, PartialEq)]
pub struct NearbyBlocks {
    /// First and last state of each block that counts.
    pub blocks: Arc<[(u32, u32)]>,
    pub count: u32,
    /// Blocks around the mob searched on every axis.
    pub radius: i32,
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
    /// The event each mate fires on the mob, where one is authored.
    pub mate_events: Arc<[(Arc<str>, SelfEvent)]>,
    /// The mob carries instead of having a baby at once (the sniffer).
    pub causes_pregnancy: bool,
    /// Blocks the mob needs around it to fall in love.
    pub surroundings: Arc<[NearbyBlocks]>,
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
    /// `mutation_factor.extra_variant`: the same for the mark variant. Without
    /// it a baby inherits no marks (the mooshroom's say what it was fed).
    pub mark_mutation: Option<f32>,
    /// `deny_parents_variant`: how often the baby of two of one variant gets
    /// another one, and the first and last there are.
    pub denied: Option<(f32, i32, i32)>,
    /// With `mutation_strategy` `random`, a mutated baby's variant and mark
    /// variant are any of these, `[first, last)`; else the baby's own birth
    /// event decides.
    pub random_variants: Option<[(i32, i32); 2]>,
    /// The baby's own stats are mixed from its parents'
    /// (`mob::mounts::stats`), those named here around their mean.
    pub blend_attributes: bool,
    pub parent_centric: Arc<[Arc<str>]>,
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
                .as_ref()
                .map_or(BREEDABLE_MUTATION_FACTOR, |factor| factor.variant),
            mark_mutation: b
                .mutation_factor
                .as_ref()
                .and_then(|factor| factor.extra_variant),
            denied: b
                .deny_parents_variant
                .as_ref()
                .map(|denied| (denied.chance, denied.min_variant, denied.max_variant)),
            random_variants: (b.mutation_strategy == MutationStrategy::Random).then(|| {
                [
                    interval(&b.random_variant_mutation_interval),
                    interval(&b.random_extra_variant_mutation_interval),
                ]
            }),
            blend_attributes: b.blend_attributes,
            parent_centric: b
                .parent_centric_attribute_blending
                .iter()
                .flatten()
                .map(|name| Arc::from(name.as_str()))
                .collect(),
            inherit_tamed: b.inherit_tamed,
            combine_parent_colors: b.combine_parent_colors,
        }
    })
}

/// `[first, last)`: vanilla writes `[0, 7]` for the seven coats 0 to 6.
fn interval(interval: &VariantInterval) -> (i32, i32) {
    match interval {
        VariantInterval::Value(value) => (*value, *value),
        VariantInterval::Range([first, last]) => (*first, *last),
    }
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

/// The largest `environment_requirements.radius` (the published bound).
const MAX_SURROUNDINGS: i32 = 16;

fn mate(entry: BreedsWithEntry) -> Option<(Arc<str>, Option<EventTrigger>)> {
    Some((Arc::from(entry.mate_type?), entry.breed_event))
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
    // Each mate with the event it fires.
    let mates: Vec<(Arc<str>, Option<EventTrigger>)> = match b.breeds_with {
        None => Vec::new(),
        Some(BreedsWith::ByMate(mates)) => mates
            .into_iter()
            .map(|(mate, event)| {
                let event = (!event.event.is_empty()).then_some(EventTrigger::Trigger(event));
                (Arc::from(mate), event)
            })
            .collect(),
        Some(BreedsWith::One(entry)) => mate(entry).into_iter().collect(),
        Some(BreedsWith::Many(entries)) => entries.into_iter().filter_map(mate).collect(),
    };
    // What the event of a mob that has its baby at once does is not measured.
    let mate_events = mates
        .iter()
        .filter(|_| b.causes_pregnancy)
        .filter_map(|(mate, event)| Some((Arc::clone(mate), event.as_ref()?)))
        .map(|(mate, event)| Ok((mate, self_event(event)?)))
        .collect::<Result<Vec<_>, BreedingError>>()?;
    let breeds_with: Vec<Arc<str>> = mates.into_iter().map(|(mate, _)| mate).collect();
    let surroundings = b
        .environment_requirements
        .iter()
        .flatten()
        .map(|needed| {
            let names = needed.blocks.iter().chain(&needed.block_types).flatten();
            let blocks = names
                .map(|name| block_entry(name).map(|e| (e.min_state_id, e.max_state_id)))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(NearbyBlocks {
                blocks: blocks.into(),
                count: needed.count.max(0).unsigned_abs(),
                radius: (needed.radius as i32).clamp(0, MAX_SURROUNDINGS),
            })
        })
        .collect::<Result<Vec<_>, BreedingError>>()?;
    Ok(BreedableConfig {
        require_tame: b.require_tame,
        require_full_health: b.require_full_health,
        allow_sitting: b.allow_sitting,
        breed_items: breed_items.into(),
        breed_results: breed_results.into(),
        breeds_with: breeds_with.into(),
        mate_events: mate_events.into(),
        causes_pregnancy: b.causes_pregnancy,
        surroundings: surroundings.into(),
        breed_cooldown: b.breed_cooldown,
        extra_baby_chance: b.extra_baby_chance,
        love_filter: b.love_filters.as_ref().map(filter).transpose()?,
    })
}
