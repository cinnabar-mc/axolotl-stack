//! What the happy ghast class does natively, besides its definition: it heals 1
//! health every [`HEAL_TICKS`] ticks of its life, and every [`FAST_HEAL_TICKS`]
//! while it rains on it or it is up among the clouds, there also under a roof.
//!
//! Measured on BDS 1.26.71, grown and young, held at heights around both ends
//! of the clouds, in clear weather and in rain
//! (docs/research/mounts-bds-1.26.71.md). Provisional: that snow counts as
//! rain does.

use bevy_ecs::prelude::*;
use glam::DVec3;

use crate::entity::components::{Age, Health, PhysicsBody, Position};
use crate::entity::mob::state::Dead;
use crate::entity::systems::physics::living_liquid;
use crate::registry::block::LiquidKind;
use crate::registry::collision::Aabb;
use crate::world::ecs::ChunkManager;
use crate::world::weather::sky;

const HEAL_TICKS: u64 = 600;
const FAST_HEAL_TICKS: u64 = 20;
/// The clouds: its box is among them from its top at the lower end to its feet
/// at the upper.
const CLOUDS: std::ops::RangeInclusive<f64> = 192.0..=196.0;

/// The mob is of the happy ghast class; it has it from its spawn on.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct HappyGhast;

/// Whether a happy ghast at `feet` heals fast.
fn soothed(world: &World, feet: DVec3, body: &PhysicsBody) -> bool {
    let overworld = world
        .get_resource::<ChunkManager>()
        .is_some_and(|chunks| chunks.dimension() == 0);
    if overworld && feet.y + body.height >= *CLOUDS.start() && feet.y <= *CLOUDS.end() {
        return true;
    }
    let top = (feet + DVec3::Y * body.height).floor().as_ivec3();
    if !sky::open_to_sky(world, top) {
        return false;
    }
    let whole = Aabb::from_feet(feet, body.width, body.height);
    sky::falling_on(world, top).is_some() && living_liquid(world, whole) != Some(LiquidKind::Water)
}

/// System (exclusive, `EntityLogicSet`): hurt happy ghasts heal, each once in
/// a second of its own life.
#[allow(clippy::type_complexity)]
pub fn heal_happy_ghasts(
    world: &mut World,
    ghasts: &mut QueryState<
        (Entity, &Health, &Position, &PhysicsBody, &Age),
        (With<HappyGhast>, Without<Dead>),
    >,
    mut healing: Local<Vec<Entity>>,
) {
    healing.extend(
        ghasts
            .iter(world)
            .filter(|(_, health, ..)| health.current < health.max)
            .filter(|(_, _, position, body, age)| {
                // This tick counts, though it is added only at its end.
                let lived = age.0 + 1;
                lived.is_multiple_of(HEAL_TICKS)
                    || lived.is_multiple_of(FAST_HEAL_TICKS) && soothed(world, position.0, body)
            })
            .map(|(ghast, ..)| ghast),
    );
    for ghast in healing.drain(..) {
        if let Some(mut health) = world.get_mut::<Health>(ghast) {
            health.heal(1.0);
        }
    }
}
