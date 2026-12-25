//! Mobs that float (`minecraft:buoyant`).
//!
//! A floating mob is lifted the more the deeper it lies in one of its
//! liquids, so that it comes to rest with [`DRAUGHT`] of its height under the
//! surface. How BDS floats them is not measured: provisional.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use crate::entity::components::{PhysicsBody, Position, Velocity};
use crate::entity::mob::components::BuoyantConfig;
use crate::entity::mob::constants::{LIQUID_GRAVITY, WATER_DRAG};
use crate::entity::mob::state::Dead;
use crate::entity::riding::Riding;
use crate::entity::systems::physics::{BlockSource, LayeredBlocks, WorldBlocks};

/// The share of a floating mob's height below the surface.
const DRAUGHT: f64 = 0.5;
/// The strongest lift, in pulls of the liquid on the body.
const MOST_LIFT: f64 = 2.0;
/// The most blocks of a body looked through for the surface.
const MOST_BLOCKS: i32 = 8;

/// How deep the feet of a mob `height` tall are in its liquids: 0 outside
/// them, its height or more when it is all under.
fn depth(blocks: &impl LayeredBlocks, config: &BuoyantConfig, feet: DVec3, height: f64) -> f64 {
    let base = feet.floor().as_ivec3();
    let top = (height.ceil() as i32).clamp(0, MOST_BLOCKS);
    let mut surface = feet.y;
    for up in 0..=top {
        let pos = base + IVec3::Y * up;
        let liquid = [blocks.block_at(pos), blocks.second_layer_at(pos)]
            .into_iter()
            .flatten()
            .find_map(|state| blocks.registry().liquid_state(state))
            .filter(|liquid| config.floats_on(liquid.kind));
        let Some(liquid) = liquid else {
            break;
        };
        surface = f64::from(pos.y) + crate::entity::mob::events::liquid_height(liquid);
    }
    (surface - feet.y).max(0.0)
}

type Floating = (Without<Dead>, Without<Riding>);

/// System (after the mobs decided where to go, before they move): lift the
/// floating mobs.
pub fn float_mobs(
    blocks: WorldBlocks,
    mut mobs: Query<(&Position, &PhysicsBody, &BuoyantConfig, &mut Velocity), Floating>,
) {
    for (position, body, config, mut velocity) in &mut mobs {
        let depth = depth(&blocks, config, position.0, body.height);
        if depth > 0.0 && body.height > 0.0 {
            let share = (depth / (body.height * DRAUGHT)).min(MOST_LIFT);
            // The move drags the lift, then takes the pull off.
            velocity.0.y += LIQUID_GRAVITY / WATER_DRAG * config.base_buoyancy * share;
        }
    }
}
