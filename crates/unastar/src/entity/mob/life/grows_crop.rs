//! `minecraft:grows_crop`: a mob that carries pollen (the bee) grows the
//! crops it passes over. Every tick, with `chance`, each of the two blocks
//! below its feet that is a crop grows by one stage
//! (`server::game::growth::pollinate`), up to `charges` stages. How far below
//! it reaches is provisional: Java Edition's bee.

use bevy_ecs::prelude::*;
use glam::IVec3;
use rand::Rng;

use crate::entity::EntityRandom;
use crate::entity::components::Position;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::GrowsCrop;
use crate::entity::mob::state::Dead;
use crate::server::game::pollinate;

/// Blocks below its feet that a mob pollinates.
const REACH: i32 = 2;

type Pollinators = (With<MobKind>, Without<Dead>);

/// System (exclusive, `EntityLogicSet`: edits chunks): pollinate.
pub fn grow_crops(
    world: &mut World,
    mobs: &mut QueryState<(Entity, &Position, &GrowsCrop), Pollinators>,
    mut due: Local<Vec<(Entity, IVec3, f32)>>,
) {
    due.extend(
        mobs.iter(world)
            .filter(|(_, _, crop)| crop.charges > 0)
            .map(|(mob, feet, crop)| (mob, feet.0.floor().as_ivec3(), crop.chance)),
    );
    for (mob, feet, chance) in due.drain(..) {
        if world.resource_mut::<EntityRandom>().0.r#gen::<f32>() >= chance {
            continue;
        }
        for below in 1..=REACH {
            let left = world.get::<GrowsCrop>(mob).map_or(0, |crop| crop.charges);
            if left > 0
                && pollinate(world, feet - IVec3::Y * below)
                && let Some(mut crop) = world.get_mut::<GrowsCrop>(mob)
            {
                crop.charges = left - 1;
            }
        }
    }
}
