//! Where a mob belongs ([`Home`], `mob::components::home`) in its saved
//! record: `HomePos`, a List of 3 Float, and `HomeDimensionId`, the Int of the
//! dimension that is in. The names are those the public description of Bedrock's
//! level format gives; no record of BDS with them is committed to compare with.
//! The dimension is written, not read: a mob's home is where the mob is.

use bevy_ecs::prelude::*;
use glam::DVec3;
use zuri_nbt::{NBTTag, tag};

use crate::entity::mob::components::Home;
use crate::world::ecs::ChunkManager;

pub const HOME: &str = "HomePos";
const DIMENSION: &str = "HomeDimensionId";

pub fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let Some(home) = world.get::<Home>(mob).map(|home| home.0) else {
        return Vec::new();
    };
    let dimension = world
        .get_resource::<ChunkManager>()
        .map_or(0, ChunkManager::dimension);
    let coordinates = home
        .to_array()
        .map(|value| NBTTag::Float(tag::Float(value as f32)));
    vec![
        (HOME, NBTTag::List(tag::List(coordinates.to_vec()))),
        (DIMENSION, NBTTag::Int(dimension.into())),
    ]
}

/// Give a restored `mob` its saved home; one whose definition no longer has
/// `minecraft:home` gets none.
pub fn restore(world: &mut World, mob: Entity, [x, y, z]: [f32; 3]) {
    let home = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
    if let Some(mut place) = world.get_mut::<Home>(mob).filter(|_| home.is_finite()) {
        place.0 = home;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_home_is_saved_with_its_dimension() {
        let mut world = World::new();
        world.insert_resource(ChunkManager::new(crate::world::WorldConfig {
            dimension: 1,
            ..crate::world::WorldConfig::void_spawn_platform(1)
        }));
        let mob = world.spawn(Home(DVec3::new(1.5, 64.0, -2.5))).id();
        let saved = save(&world, mob);
        let axes = [1.5, 64.0, -2.5].map(|axis| NBTTag::Float(tag::Float(axis)));
        assert_eq!(
            saved,
            [
                (HOME, NBTTag::List(tag::List(axes.to_vec()))),
                (DIMENSION, NBTTag::Int(1.into())),
            ]
        );
        let homeless = world.spawn_empty().id();
        assert!(save(&world, homeless).is_empty());
    }
}
