//! What a player stands on and runs into beside blocks: the actors with
//! `minecraft:is_collidable` (boats, shulkers, happy ghasts) and what a piston holds up on
//! its way. The server's copy of a player is told of them
//! (`unastar_rules::movement::Solid`), or it falls through and its client is corrected.
//!
//! BDS 1.26.51 (`tools/movement-diff/corpus-moved.json`): a boat and a shulker carry a
//! player and stop one that runs into their side, a boat no higher than a step; a happy
//! ghast carries one and stops none; a minecart does neither.
//!
//! What lives lies on boats and shulkers too and stops at their sides, but goes through
//! a happy ghast, top and sides, as items and lit TNT go through all of them
//! ([`Obstacles`]; `unastar-data/data/measured/mobs/pushed.json`).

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

/// A boat or a shulker, as what lives meets it.
pub(crate) type Obstacle = (
    Entity,
    &'static Position,
    &'static PhysicsBody,
    Option<&'static Shell>,
);
pub(crate) type ObstacleFilter = (
    With<Collidable>,
    Without<HappyGhast>,
    Without<Dead>,
    Without<PlayerState>,
);

/// A boat or a shulker in the way of what lives.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stop {
    pub aabb: collision::Aabb,
    /// Who stands in it is put beside it, as BDS 1.26.51 did with a cow half in a
    /// shulker. Who stands in a boat stays there: it is taken in, or left.
    pub expels: bool,
}

/// The actors that stop what lives, where they are before it moves, sorted along x.
#[derive(Debug, Default)]
pub struct Obstacles {
    boxes: Vec<(Entity, Stop)>,
    widest: f64,
}

impl Obstacles {
    pub(crate) fn collect(&mut self, actors: &Query<Obstacle, ObstacleFilter>) {
        self.boxes.clear();
        self.boxes
            .extend(actors.iter().map(|(actor, position, body, shell)| {
                let aabb = shell.map_or_else(
                    || collision::Aabb::from_feet(position.0, body.width, body.height),
                    |shell| {
                        let aabb = shell.solid_box(position.0);
                        let corner = |corner: [f32; 3]| glam::Vec3::from(corner).as_dvec3();
                        collision::Aabb::new(corner(aabb.min), corner(aabb.max))
                    },
                );
                let expels = shell.is_some();
                (actor, Stop { aabb, expels })
            }));
        self.boxes
            .sort_by(|a, b| a.1.aabb.min.x.total_cmp(&b.1.aabb.min.x));
        let width = |(_, stop): &(Entity, Stop)| stop.aabb.max.x - stop.aabb.min.x;
        self.widest = self.boxes.iter().map(width).fold(0.0, f64::max);
    }

    /// Those `mover` can meet within `area`.
    pub(crate) fn within(&self, mover: Entity, area: collision::Aabb, out: &mut Vec<Stop>) {
        out.clear();
        let first = area.min.x - self.widest;
        let from = self
            .boxes
            .partition_point(|(_, stop)| stop.aabb.min.x < first);
        out.extend(
            self.boxes[from..]
                .iter()
                .take_while(|(_, stop)| stop.aabb.min.x < area.max.x)
                .filter(|(actor, stop)| *actor != mover && area.intersects(&stop.aabb))
                .map(|(_, stop)| *stop),
        );
    }
}

/// The shortest way for `body` out of `filled`, to a side or up onto it. BDS 1.26.51
/// put a cow that stood half in a shulker beside it within a tick.
pub(crate) fn shortest_way_out(body: &collision::Aabb, filled: &collision::Aabb) -> DVec3 {
    [DVec3::X, DVec3::NEG_X, DVec3::Z, DVec3::NEG_Z, DVec3::Y]
        .map(|step| way_out(body, filled, step))
        .into_iter()
        .min_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
        .unwrap_or(DVec3::ZERO)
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
