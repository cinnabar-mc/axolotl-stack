//! Hand-written body of `minecraft:buoyant`, which the pinned registry lists
//! only as "Dynamic value". Conventions as in [`super::dynamic`]; the fields
//! and defaults are Mojang's published form.

use serde::Deserialize;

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
