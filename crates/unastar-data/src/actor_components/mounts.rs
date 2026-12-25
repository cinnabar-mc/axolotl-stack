//! Hand-written bodies of the mount components the pinned registry lists
//! only as "Dynamic value": `minecraft:equippable`,
//! `minecraft:horse.jump_strength` and `minecraft:buoyant`. Conventions as in
//! [`super::dynamic`]; the fields and defaults are Mojang's published forms.

use serde::Deserialize;

use super::dynamic::{EventTrigger, ValueOrRange};
use super::provisional as p;

fn base_buoyancy() -> f32 {
    p::BUOYANT_BASE_BUOYANCY
}

fn big_wave_probability() -> f32 {
    p::BUOYANT_BIG_WAVE_PROBABILITY
}

fn big_wave_speed() -> f32 {
    p::BUOYANT_BIG_WAVE_SPEED
}

fn yes() -> bool {
    true
}

/// `minecraft:equippable`: which items go in which inventory slots.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Equippable {
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub slots: Vec<EquippableSlot>,
}

/// One slot of a [`Equippable`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EquippableSlot {
    /// The items the slot takes.
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub accepted_items: Vec<String>,
    pub interact_text: Option<String>,
    /// The item the screen draws in the empty slot.
    pub item: Option<String>,
    /// Fired on the actor when an item goes in.
    pub on_equip: Option<EventTrigger>,
    /// Fired on the actor when the item is taken out.
    pub on_unequip: Option<EventTrigger>,
    /// The inventory slot.
    #[serde(default)]
    pub slot: i32,
}

/// `minecraft:horse.jump_strength`: the speed a full jump leaves the ground
/// with.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HorseJumpStrength {
    pub value: ValueOrRange<f32>,
}

/// `minecraft:buoyant`: the actor floats on liquids.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Buoyant {
    #[serde(default = "yes")]
    pub apply_gravity: bool,
    #[serde(default = "base_buoyancy")]
    pub base_buoyancy: f32,
    #[serde(default = "big_wave_probability")]
    pub big_wave_probability: f32,
    #[serde(default = "big_wave_speed")]
    pub big_wave_speed: f32,
    #[serde(default)]
    pub can_auto_step_from_liquid: bool,
    #[serde(default)]
    pub drag_down_on_buoyancy_removed: f32,
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub liquid_blocks: Vec<String>,
    /// `waves`, `bobbing` or `none`.
    pub movement_type: Option<String>,
    #[serde(default = "yes")]
    pub simulate_waves: bool,
}
