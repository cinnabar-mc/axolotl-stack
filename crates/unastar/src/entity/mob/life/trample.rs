//! `minecraft:break_blocks`: a ravager breaks the leaves, crops and plants
//! beside its box, unless `mobGriefing` is off. They drop what they drop when
//! nobody breaks them by hand.
//!
//! Measured on BDS 1.26.51 (`unastar-data/data/measured/technical/trample.json`):
//! it breaks what has its outline within [`REACH`] of its sides, standing still
//! too, and nothing over its head or under its feet. BDS sets flowers and
//! grasses aside in their cells by their place; here each has its outline in
//! the middle. It looks for no way through leaves.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use unastar_data::blocks;
use unastar_data::shapes::{self, ShapeRef};

use crate::entity::components::{PhysicsBody, Position};
use crate::entity::mob::components::ravager::TramplesConfig;
use crate::entity::mob::state::Dead;
use crate::entity::systems::BlockSource;
use crate::registry::collision::Aabb;
use crate::server::game::blocks::destroy_block;
use crate::world::weather::rule_on;

/// It breaks what is less than 0.1 beside its box (rounding aside).
const REACH: f64 = 0.1 - 1.0e-6;
/// The widest and highest box that is looked at, in blocks.
const MOST: i32 = 8;

type Trampling = (
    &'static TramplesConfig,
    &'static Position,
    &'static PhysicsBody,
);

/// Whether a mob with the box `body` reaches the block `state` in `cell`.
pub(in crate::entity::mob) fn reaches(body: Aabb, cell: IVec3, state: u32) -> bool {
    let area = body.inflate(DVec3::new(REACH, 0.0, REACH));
    let touches = |low: DVec3, high: DVec3| {
        let corner = cell.as_dvec3();
        area.intersects(&Aabb::new(corner + low, corner + high))
    };
    // BDS breaks a big dripleaf as if it filled its cell.
    if blocks::by_runtime_id(state).is_some_and(|it| it.identifier == "minecraft:big_dripleaf") {
        return touches(DVec3::ZERO, DVec3::ONE);
    }
    let boxes = |shape: Option<ShapeRef<'static>>| shape.and_then(ShapeRef::boxes).unwrap_or(&[]);
    // The outlines of plants nobody bumps into are those of one place in the
    // world, set aside as they were there.
    let loose = boxes(shapes::collision(state)).is_empty();
    boxes(shapes::outline(state)).iter().any(|shape| {
        let [x0, y0, z0, x1, y1, z1] = shape.map(f64::from);
        let (low, high) = (DVec3::new(x0, y0, z0), DVec3::new(x1, y1, z1));
        let aside = if loose {
            (DVec3::splat(0.5) - (low + high) / 2.0).with_y(0.0)
        } else {
            DVec3::ZERO
        };
        touches(low + aside, high + aside)
    })
}

/// System (exclusive, `EntityLogicSet`): break what is in the way.
pub fn trample(
    world: &mut World,
    mobs: &mut QueryState<Trampling, Without<Dead>>,
    mut broken: Local<Vec<IVec3>>,
) {
    if mobs.iter(world).next().is_none() || !rule_on(world, "mobgriefing") {
        return;
    }
    for (breaks, position, body) in mobs.iter(world) {
        let feet = position.0;
        let aside = body.width / 2.0 + REACH;
        let aabb = Aabb::from_feet(feet, body.width, body.height);
        let low = (feet - DVec3::new(aside, 0.0, aside)).floor().as_ivec3();
        let high = (feet + DVec3::new(aside, body.height, aside))
            .floor()
            .as_ivec3()
            .min(low + IVec3::splat(MOST));
        for x in low.x..=high.x {
            for y in low.y..=high.y {
                for z in low.z..=high.z {
                    let at = IVec3::new(x, y, z);
                    if world
                        .block_at(at)
                        .is_some_and(|state| breaks.0.contains(state) && reaches(aabb, at, state))
                    {
                        broken.push(at);
                    }
                }
            }
        }
    }
    for at in broken.drain(..) {
        destroy_block(world, at);
    }
}
