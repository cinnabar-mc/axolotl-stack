//! Where a mob belongs ([`Home`], `mob::components::home`) in its saved
//! record: `HomePos`, a List of 3 Float. The name is the one the public
//! description of Bedrock's level format gives; no record of BDS with it is
//! committed to compare with.

use bevy_ecs::prelude::*;
use glam::DVec3;
use zuri_nbt::{NBTTag, tag};

use crate::entity::mob::components::Home;

pub const HOME: &str = "HomePos";

pub fn save(world: &World, mob: Entity) -> Option<(&'static str, NBTTag)> {
    let home = world.get::<Home>(mob)?.0;
    let coordinates = home
        .to_array()
        .map(|value| NBTTag::Float(tag::Float(value as f32)));
    Some((HOME, NBTTag::List(tag::List(coordinates.to_vec()))))
}

/// Give a restored `mob` its saved home; one whose definition no longer has
/// `minecraft:home` gets none.
pub fn restore(world: &mut World, mob: Entity, [x, y, z]: [f32; 3]) {
    let home = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
    if let Some(mut place) = world.get_mut::<Home>(mob).filter(|_| home.is_finite()) {
        place.0 = home;
    }
}
