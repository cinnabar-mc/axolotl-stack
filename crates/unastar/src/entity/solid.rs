//! What a player stands on and runs into beside blocks: the actors with
//! `minecraft:is_collidable` (boats, shulkers, happy ghasts) and what a piston holds up on
//! its way. The server's copy of a player is told of them
//! (`unastar_rules::movement::Solid`), or it falls through and its client is corrected.
//!
//! BDS 1.26.51 (`tools/movement-diff/corpus-moved.json`): a boat and a shulker carry a
//! player and stop one that runs into their side, a boat no higher than a step; a happy
//! ghast carries one and stops none; a minecart does neither.

use bevy_ecs::prelude::*;
use bevy_ecs::system::SystemParam;
use glam::DVec3;
use unastar_rules::movement::{Aabb, Solid};

use crate::entity::components::{PhysicsBody, PlayerState, Position};
use crate::entity::mob::components::vehicle::Collidable;
use crate::entity::mob::life::happy_ghast::HappyGhast;
use crate::entity::mob::life::shulker::Shell;
use crate::entity::mob::state::Dead;
use crate::registry::collision;
use crate::server::game::redstone::Redstone;

/// How far from a player what it can meet in its next move is.
const NEAR: f64 = 8.0;

type SolidActor = (
    &'static Position,
    &'static PhysicsBody,
    Option<&'static Shell>,
    Has<HappyGhast>,
);
type SolidFilter = (With<Collidable>, Without<Dead>, Without<PlayerState>);

/// What is solid in a world beside its blocks, for a system.
#[derive(SystemParam)]
pub(crate) struct Solids<'w, 's> {
    actors: Query<'w, 's, SolidActor, SolidFilter>,
    redstone: Option<Res<'w, Redstone>>,
}

impl Solids<'_, '_> {
    pub(crate) fn all(&self) -> Vec<Solid> {
        let mut all: Vec<Solid> = self.actors.iter().map(solid).collect();
        all.extend(held_up(self.redstone.as_deref()));
        all
    }
}

/// [`Solids::all`] of `world`.
pub(crate) fn all(world: &World) -> Vec<Solid> {
    let actors = world.try_query_filtered::<SolidActor, SolidFilter>();
    let mut all: Vec<Solid> = actors.map_or_else(Vec::new, |mut actors| {
        actors.iter(world).map(solid).collect()
    });
    all.extend(held_up(world.get_resource::<Redstone>()));
    all
}

/// Those of `all` a player with its eyes at `eye` can meet in its next move.
pub(crate) fn near(all: &[Solid], eye: DVec3) -> Vec<Solid> {
    let near = |solid: &&Solid| {
        (0..3).all(|axis| {
            let (low, high) = (solid.aabb.min[axis], solid.aabb.max[axis]);
            f64::from(low) - NEAR < eye[axis] && eye[axis] < f64::from(high) + NEAR
        })
    };
    all.iter().filter(near).copied().collect()
}

/// Whether an actor `width` wide with its feet at `feet` stands on one of `all`.
pub(crate) fn carries(all: &[Solid], feet: DVec3, width: f64) -> bool {
    let feet = feet.as_vec3();
    let half = width as f32 / 2.0;
    all.iter().any(|Solid { aabb, .. }| {
        let beside =
            |axis: usize| feet[axis] + half > aabb.min[axis] && feet[axis] - half < aabb.max[axis];
        (feet.y - aabb.max[1]).abs() < 0.01 && beside(0) && beside(2)
    })
}

/// How far `body` has to go along `step` to be out of `filled`.
pub(crate) fn way_out(body: &collision::Aabb, filled: &collision::Aabb, step: DVec3) -> DVec3 {
    let forward = (filled.max - body.min).max(DVec3::ZERO) * step.max(DVec3::ZERO);
    let backward = (body.max - filled.min).max(DVec3::ZERO) * step.min(DVec3::ZERO);
    forward + backward
}

fn solid((position, body, shell, ghast): (&Position, &PhysicsBody, Option<&Shell>, bool)) -> Solid {
    let aabb = shell.map_or_else(
        || {
            let feet = position.0.as_vec3().to_array();
            Aabb::from_feet(feet, body.width as f32, body.height as f32)
        },
        |shell| shell.solid_box(position.0),
    );
    Solid {
        aabb,
        top_only: ghast,
    }
}

/// The boxes of the moves of pistons that carry what stands on them.
fn held_up(redstone: Option<&Redstone>) -> impl Iterator<Item = Solid> {
    let tops = redstone.map(Redstone::tops).unwrap_or_default();
    tops.into_iter().map(|top| Solid {
        aabb: Aabb {
            min: top.min.as_vec3().to_array(),
            max: top.max.as_vec3().to_array(),
        },
        top_only: true,
    })
}
