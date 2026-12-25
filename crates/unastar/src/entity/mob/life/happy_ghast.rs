//! What the happy ghast class does natively, besides its definition: it heals 1
//! health every [`HEAL_TICKS`] ticks, and every [`FAST_HEAL_TICKS`] while it
//! rains or snows on it or it is up among the clouds, both only under the open
//! sky.
//!
//! Provisional: the times, the heights and the conditions are the Minecraft
//! Wiki's for both editions; no capture has a hurt one.

use bevy_ecs::prelude::*;
use glam::DVec3;

use crate::ecs::resources::TickCounter;
use crate::entity::components::{Health, PhysicsBody, Position};
use crate::entity::mob::state::Dead;
use crate::entity::systems::physics::living_liquid;
use crate::registry::block::LiquidKind;
use crate::registry::collision::Aabb;
use crate::world::ecs::ChunkManager;
use crate::world::weather::sky;

const HEAL_TICKS: u64 = 600;
const FAST_HEAL_TICKS: u64 = 20;
/// The height of the feet at which it is among the clouds.
const CLOUDS: std::ops::RangeInclusive<f64> = 187.0..=196.0;

/// The mob is of the happy ghast class; it has it from its spawn on.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct HappyGhast;

/// Whether a happy ghast at `feet` heals fast.
fn soothed(world: &World, feet: DVec3, body: &PhysicsBody) -> bool {
    let top = (feet + DVec3::Y * body.height).floor().as_ivec3();
    if !sky::open_to_sky(world, top) {
        return false;
    }
    let overworld = world
        .get_resource::<ChunkManager>()
        .is_some_and(|chunks| chunks.dimension() == 0);
    if overworld && CLOUDS.contains(&feet.y) {
        return true;
    }
    let whole = Aabb::from_feet(feet, body.width, body.height);
    sky::falling_on(world, top).is_some() && living_liquid(world, whole) != Some(LiquidKind::Water)
}

/// System (exclusive, `EntityLogicSet`): hurt happy ghasts heal. Once a second
/// it visits the happy ghasts, and nobody else.
#[allow(clippy::type_complexity)]
pub fn heal_happy_ghasts(
    world: &mut World,
    ghasts: &mut QueryState<
        (Entity, &Health, &Position, &PhysicsBody),
        (With<HappyGhast>, Without<Dead>),
    >,
    mut healing: Local<Vec<Entity>>,
) {
    let now = world.resource::<TickCounter>().current;
    if !now.is_multiple_of(FAST_HEAL_TICKS) {
        return;
    }
    healing.extend(
        ghasts
            .iter(world)
            .filter(|(_, health, ..)| health.current < health.max)
            .filter(|(_, _, position, body)| {
                now.is_multiple_of(HEAL_TICKS) || soothed(world, position.0, body)
            })
            .map(|(ghast, ..)| ghast),
    );
    for ghast in healing.drain(..) {
        if let Some(mut health) = world.get_mut::<Health>(ghast) {
            health.heal(1.0);
        }
    }
}
