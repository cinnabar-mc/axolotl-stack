//! Hand-written bodies of the taming components the pinned registry lists
//! only as "Dynamic value": `minecraft:tameable`, `minecraft:trusting`,
//! `minecraft:sittable`, `minecraft:healable`, the legacy
//! `minecraft:attack_damage` and the cat's `minecraft:dweller`. Conventions as in [`super::dynamic`].

use serde::Deserialize;

use super::dynamic::EventTrigger;
use super::provisional as p;
use super::{ActorComponent, ComponentBody, FilterJson};

fn tameable_probability() -> f32 {
    p::TAMEABLE_PROBABILITY
}

fn heal_amount() -> f32 {
    p::HEALABLE_HEAL_AMOUNT
}

/// An item that tames, or one that leaves another item behind when used
/// (the nautilus's fish buckets).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum TameItem {
    Item(String),
    Entry(TameItemEntry),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TameItemEntry {
    pub item: String,
    /// Item the used stack becomes (`item:aux`).
    pub result_item: Option<String>,
}

/// `minecraft:tameable`: items that may tame the actor.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tameable {
    /// Chance of each item use, 0 to 1.
    #[serde(default = "tameable_probability")]
    pub probability: f32,
    /// Fired on the actor when it is tamed.
    pub tame_event: Option<EventTrigger>,
    #[serde(
        alias = "tameItems",
        default,
        deserialize_with = "super::de::one_or_many"
    )]
    pub tame_items: Vec<TameItem>,
}

/// `minecraft:trusting`: items that may make the actor trust players.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trusting {
    /// Chance of each item use, 0 to 1.
    #[serde(default = "tameable_probability")]
    pub probability: f32,
    /// Fired on the actor when it starts to trust.
    pub trust_event: Option<EventTrigger>,
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub trust_items: Vec<String>,
}

/// `minecraft:sittable`: the owner can make the actor sit.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sittable {
    pub sit_event: Option<EventTrigger>,
    pub stand_event: Option<EventTrigger>,
}

/// `minecraft:healable`: items that heal the actor.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Healable {
    /// Conditions for feeding the actor.
    pub filters: Option<FilterJson>,
    /// The items also work at full health.
    #[serde(default)]
    pub force_use: bool,
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub items: Vec<HealItem>,
}

/// One `minecraft:healable` item.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HealItem {
    pub item: String,
    #[serde(default = "heal_amount")]
    pub heal_amount: f32,
    /// Effects the item gives the actor (the parrot's cookie).
    #[serde(default)]
    pub effects: Vec<HealEffect>,
    /// Item the used stack becomes (`item:aux`).
    pub result_item: Option<String>,
}

/// One `effects` entry of a `minecraft:healable` item.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HealEffect {
    pub name: String,
    pub amplifier: i32,
    pub chance: f32,
    pub duration: i32,
}

/// `minecraft:attack_damage`: the melee damage of the cat and the ocelot
/// (every other mob authors `minecraft:attack`, whose damage is
/// [`super::dynamic::AttackDamage`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixedAttackDamage {
    pub value: f32,
}

impl ComponentBody for FixedAttackDamage {
    const COMPONENT: ActorComponent = ActorComponent::AttackDamage;
}

/// `minecraft:dweller`: the actor lives in a village.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dweller {
    /// Vanilla: `village`.
    pub dwelling_type: String,
    /// Vanilla: `inhabitant`, `defender`, `hostile` or `passive`.
    pub dweller_role: String,
    pub can_find_poi: bool,
    pub can_migrate: bool,
    pub first_founding_reward: i32,
    pub preferred_profession: Option<String>,
    pub update_interval_base: f32,
    pub update_interval_variant: f32,
}
