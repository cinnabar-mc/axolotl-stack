//! The opening lid of a shulker box pushes what lies or stands before it.
//!
//! After public references, not a capture: the lid moves half a block in
//! [`TICKS`] ticks, evenly, and takes along whatever collides with blocks, as far
//! as there is room. Players move themselves: their client has the lid too.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::{BlockContainers, container};
use crate::entity::components::{PhysicsBody, Player, Position};
use crate::entity::systems::physics::move_aabb;
use crate::registry::collision::Aabb;
use crate::server::game::placement::face_offset;

const TICKS: u8 = 10;
/// How far an open lid stands out.
const HEIGHT: f64 = 0.5;

/// The lids that are opening, by their box, and for how many ticks.
pub(super) type Opening = HashMap<IVec3, u8>;

/// What the lid of the box at `pos` fills `ticks` after it began to open to
/// `step`, beyond the box.
fn filled(pos: IVec3, step: IVec3, ticks: u8) -> Aabb {
    let out = step.as_dvec3() * HEIGHT * f64::from(ticks) / f64::from(TICKS);
    let block = Aabb::new(pos.as_dvec3(), (pos + IVec3::ONE).as_dvec3());
    // The box itself without all but its front face.
    let back = step.as_dvec3();
    Aabb::new(
        block.min + back.max(DVec3::ZERO) + out.min(DVec3::ZERO),
        block.max + back.min(DVec3::ZERO) + out.max(DVec3::ZERO),
    )
}

/// How far `body` has to go along `step` to be out of `lid`.
fn way_out(body: &Aabb, lid: &Aabb, step: DVec3) -> DVec3 {
    let forward = (lid.max - body.min).max(DVec3::ZERO) * step.max(DVec3::ZERO);
    let backward = (body.max - lid.min).max(DVec3::ZERO) * step.min(DVec3::ZERO);
    forward + backward
}

/// Open the lids a tick further.
pub(super) fn tick(world: &mut World) {
    let mut containers = world.resource_mut::<BlockContainers>();
    if containers.opening.is_empty() {
        return;
    }
    let mut lids = Vec::with_capacity(containers.opening.len());
    containers.opening.retain(|pos, ticks| {
        *ticks += 1;
        lids.push((*pos, *ticks));
        *ticks < TICKS
    });
    let lids: Vec<(Aabb, IVec3)> = lids
        .into_iter()
        .filter_map(|(pos, ticks)| {
            let step = face_offset(container(world, pos)?.facing)?;
            Some((filled(pos, step, ticks), step))
        })
        .collect();
    let mut bodies = world.query_filtered::<(Entity, &Position, &PhysicsBody), Without<Player>>();
    let pushed: Vec<(Entity, Aabb, DVec3)> = bodies
        .iter(world)
        .filter(|(_, _, body)| body.collides)
        .filter_map(|(entity, position, body)| {
            let body = Aabb::from_feet(position.0, body.width, body.height);
            let (lid, step) = lids.iter().find(|(lid, _)| lid.intersects(&body))?;
            Some((entity, body, way_out(&body, lid, step.as_dvec3())))
        })
        .collect();
    for (entity, body, way) in pushed {
        let moved = move_aabb(&*world, body, way, 0.0, false).moved;
        if let Some(mut position) = world.get_mut::<Position>(entity) {
            position.0 += moved;
        }
    }
}
