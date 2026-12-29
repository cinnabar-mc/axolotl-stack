//! `minecraft:grows_crop`: a mob that carries pollen (the bee) grows the
//! crops it passes over. Every tick, with `chance`, the block its feet are in
//! and the one below, if it is a crop, grows by one stage
//! (`server::game::growth::pollinate`), up to `charges` stages. BDS 1.26.71: a
//! crop two blocks below never grew, and the plant that grew last does not grow
//! again before another one has.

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
const REACH: i32 = 1;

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
        for below in 0..=REACH {
            let plant = feet - IVec3::Y * below;
            let Some(crop) = world.get::<GrowsCrop>(mob).copied() else {
                break;
            };
            if crop.charges > 0
                && crop.last != Some(plant)
                && pollinate(world, plant)
                && let Some(mut crop) = world.get_mut::<GrowsCrop>(mob)
            {
                crop.charges -= 1;
                crop.last = Some(plant);
                break;
            }
        }
    }
}
