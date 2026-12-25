//! Hand-written bodies of the components that change how an actor keeps its
//! speed, which the pinned registry lists only as "Dynamic value":
//! `minecraft:bounciness`, `minecraft:friction_modifier` and
//! `minecraft:air_drag_modifier`. Conventions as in [`super::dynamic`].

use serde::Deserialize;

use super::provisional as p;

fn bounciness() -> f32 {
    p::BOUNCINESS_VALUE
}

fn friction() -> f32 {
    p::FRICTION_MODIFIER_VALUE
}

fn air_drag() -> f32 {
    p::AIR_DRAG_MODIFIER_VALUE
}

/// `minecraft:bounciness`: the share of its speed a body comes off a block
/// with.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bounciness {
    #[serde(default = "bounciness")]
    pub value: f32,
}

/// `minecraft:friction_modifier`: how much the ground slows the actor; 2 is
/// twice as much as usual.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrictionModifier {
    #[serde(default = "friction")]
    pub value: f32,
}

/// `minecraft:air_drag_modifier`: how much the air slows the actor.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AirDragModifier {
    #[serde(default = "air_drag")]
    pub value: f32,
}
