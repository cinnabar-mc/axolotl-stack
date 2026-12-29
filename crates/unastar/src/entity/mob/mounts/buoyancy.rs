//! Mobs that float (`minecraft:buoyant`), and riders of a mount that is
//! under water too long
//! (`behavior.float` `time_under_water_to_dismount_passengers`).
//!
//! A floating mob is lifted the more the deeper it lies in one of its
//! liquids, so that it comes to rest with [`DRAUGHT`] of its height under the
//! surface. BDS 1.26.71's sulfur cubes do not rest: they bob, their feet 0.43 to
//! 0.90 blocks under the surface, 20 ticks a turn, a known difference
//! (`docs/research/animals-bds-1.26.71.md`). How it floats other mobs is not
//! measured: provisional.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use crate::entity::components::{PhysicsBody, Position, Velocity};
use crate::entity::mob::components::{BuoyantConfig, FloatGoal};
use crate::entity::mob::constants::{LIQUID_GRAVITY, WATER_DRAG};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::state::Dead;
use crate::entity::riding::{Riders, Riding, let_off};
use crate::entity::systems::physics::{LayeredBlocks, WorldBlocks};
use crate::entity::vehicle::Vehicle;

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

/// Boats float by their own step (`entity::vehicle::boat`).
type Floating = (Without<Dead>, Without<Riding>, Without<Vehicle>);

/// System (after the mobs decided where to go, before they move): lift the
/// floating mobs. A body with `apply_gravity` is a vehicle (only boats author
/// it), which floats by its own step.
pub fn float_mobs(
    blocks: WorldBlocks,
    mut mobs: Query<(&Position, &PhysicsBody, &BuoyantConfig, &mut Velocity), Floating>,
) {
    for (position, body, config, mut velocity) in &mut mobs {
        if config.gravity {
            continue;
        }
        let depth = depth(&blocks, config, position.0, body.height);
        if depth > 0.0 && body.height > 0.0 {
            let share = (depth / (body.height * DRAUGHT)).min(MOST_LIFT);
            // The move drags the lift, then takes the pull off.
            velocity.0.y += LIQUID_GRAVITY / WATER_DRAG * config.base_buoyancy * share;
        }
    }
}

/// Ticks a ridden mount's head has been under water.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Sunk(u32);

/// System (exclusive): the riders of a mount whose head stays under water
/// for its `time_under_water_to_dismount_passengers` get off.
pub fn dismount_sunk(
    world: &mut World,
    mounts: &mut QueryState<(Entity, &FloatGoal, Option<&Sunk>), With<Riders>>,
    mut under: Local<Vec<(Entity, u32, u32)>>,
) {
    under.extend(mounts.iter(world).filter_map(|(mount, goal, sunk)| {
        let limit = goal.dismount_ticks?;
        let facts = MobFacts {
            world,
            entity: mount,
            other: None,
        };
        let sunk = sunk.map_or(0, |sunk| sunk.0);
        let now = if facts.under_water(mount) == Some(true) {
            sunk + 1
        } else {
            0
        };
        (now != sunk).then_some((mount, now, limit))
    }));
    for (mount, ticks, limit) in under.drain(..) {
        if ticks >= limit {
            let_off(world, mount);
        }
        let mut mount = world.entity_mut(mount);
        if ticks == 0 || ticks >= limit {
            mount.remove::<Sunk>();
        } else {
            mount.insert(Sunk(ticks));
        }
    }
}
