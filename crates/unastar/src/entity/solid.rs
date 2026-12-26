//! What a player stands on and runs into beside blocks: the actors with
//! `minecraft:is_collidable` (boats, shulkers, happy ghasts), the lids of open shulker
//! boxes and what a piston moves. The server's copy of a player is told of them
//! (`unastar_rules::movement::Solid`), or it falls through and its client is corrected.
//!
//! BDS 1.26.51 (`tools/movement-diff/corpus-moved.json`): a boat and a shulker carry a
//! player and stop one that runs into their side, a boat no higher than a step; a happy
//! ghast carries one and stops none; a minecart does neither.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use unastar_rules::movement::{Aabb, Among, Body, Solid, beside_blocks};

use crate::entity::components::{PhysicsBody, PlayerState, Position};
use crate::entity::mob::components::vehicle::Collidable;
use crate::entity::mob::life::happy_ghast::HappyGhast;
use crate::entity::mob::life::shulker::Shell;
use crate::entity::mob::state::Dead;
use crate::entity::player_life::authority::{MotionTable, WorldTerrain, collision_box};
use crate::entity::systems::physics::{BlockSource, fly_aabb, move_aabb_among};
use crate::registry::{BlockRegistry, collision};
use crate::server::game::containers::BlockContainers;
use crate::server::game::redstone::Redstone;
use crate::world::chunk::Borders;
use crate::world::chunk::blocks::AIR;

/// How far from a player what it can meet in its next move is.
const NEAR: f64 = 8.0;

type SolidActor = (
    &'static Position,
    &'static PhysicsBody,
    Option<&'static Shell>,
    Has<HappyGhast>,
);
type SolidFilter = (With<Collidable>, Without<Dead>, Without<PlayerState>);

/// What is solid in a world beside its blocks, as the tick began: the players' inputs of
/// one tick all meet the same, however often they are applied in it. Actors, pistons and
/// lids move after them.
#[derive(Resource, Default)]
pub(crate) struct Solids(Vec<Solid>);

impl Solids {
    pub(crate) fn all(&self) -> &[Solid] {
        &self.0
    }
}

/// System, before the first input of a tick: fills [`Solids`].
pub(crate) fn collect(
    mut solids: ResMut<Solids>,
    actors: Query<SolidActor, SolidFilter>,
    redstone: Option<Res<Redstone>>,
    containers: Option<Res<BlockContainers>>,
) {
    let all = &mut solids.0;
    all.clear();
    all.extend(actors.iter().map(solid));
    all.extend(moving(redstone.as_deref()));
    all.extend(lids(containers.as_deref()));
}

/// What is solid in `world` beside its blocks right now.
pub(crate) fn all(world: &World) -> Vec<Solid> {
    let mut all = still(world);
    all.extend(moving(world.get_resource::<Redstone>()));
    all
}

/// Those of `world` that are no piston's.
fn still(world: &World) -> Vec<Solid> {
    let actors = world.try_query_filtered::<SolidActor, SolidFilter>();
    let mut still: Vec<Solid> = actors.map_or_else(Vec::new, |mut actors| {
        actors.iter(world).map(solid).collect()
    });
    still.extend(lids(world.get_resource::<BlockContainers>()));
    still
}

/// How far something that moves an actor with box `aabb` by `by` gets it: to the blocks,
/// and to the boxes `others`; border blocks are walls to it unless it `crosses` them
/// ([`crate::entity::systems::physics::border`]). Pistons and lids move every actor through here, so what
/// else is to stop them all belongs here. The head of a piston stops them as it stops one
/// that walks, but not one that is under way: its block is at its place from the first
/// tick of the move on, and it is what pushes.
pub(crate) fn room(
    world: &World,
    aabb: collision::Aabb,
    by: DVec3,
    others: &[collision::Aabb],
    crosses: bool,
) -> DVec3 {
    let under_way = heads_under_way(world);
    let around = WithoutHeads { world, under_way };
    if crosses {
        fly_aabb(&around, aabb, by, others).moved
    } else {
        move_aabb_among(&around, aabb, by, others).moved
    }
}

/// The cells of the piston heads that are still coming out: they push, and are in nobody's
/// way.
fn heads_under_way(world: &World) -> Vec<IVec3> {
    let redstone = world.get_resource::<Redstone>();
    redstone.map(Redstone::moving_heads).unwrap_or_default()
}

/// A world without the heads of pistons that are `under_way` to these cells.
struct WithoutHeads<'a> {
    world: &'a World,
    under_way: Vec<IVec3>,
}

impl BlockSource for WithoutHeads<'_> {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        let state = self.world.block_at(pos)?;
        let hidden = collision::piston_head(state).is_some() && self.under_way.contains(&pos);
        Some(if hidden { *AIR } else { state })
    }

    fn registry(&self) -> &BlockRegistry {
        self.world.registry()
    }

    fn borders(&self, chunk: (i32, i32)) -> Option<&Borders> {
        BlockSource::borders(self.world, chunk)
    }

    fn build_range(&self) -> std::ops::Range<i32> {
        BlockSource::build_range(self.world)
    }
}

/// What stops a player with the body `body` that something moves by `by`, beside the
/// blocks' own shapes: solid actors, open lids and the heads of pistons. Not a head that
/// is under way: that is what moves it.
pub(crate) fn in_the_way(world: &World, body: &Body, by: DVec3) -> Vec<collision::Aabb> {
    let Some(table) = world.get_resource::<MotionTable>() else {
        return Vec::new();
    };
    let terrain = WorldTerrain {
        blocks: world,
        table,
    };
    let solids = still(world);
    let among = Among {
        terrain: &terrain,
        solids: &solids,
    };
    let area = body
        .aabb()
        .expand(by.as_vec3().to_array())
        .inflate([1.0e-3; 3]);
    let under_way = heads_under_way(world);
    beside_blocks(&among, body.feet[1], &area)
        .iter()
        .map(collision_box)
        .filter(|solid| {
            let cell = ((solid.min + solid.max) * 0.5).floor().as_ivec3();
            !under_way.contains(&cell)
        })
        .collect()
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

/// What is solid of the moves of pistons.
fn moving(redstone: Option<&Redstone>) -> Vec<Solid> {
    let moving = redstone.map(Redstone::moving_solids).unwrap_or_default();
    let solid = |(aabb, top_only)| boxed(aabb, top_only);
    moving.into_iter().map(solid).collect()
}

/// The lids of shulker boxes that are not shut.
fn lids(containers: Option<&BlockContainers>) -> Vec<Solid> {
    let lids = containers
        .map(BlockContainers::open_lids)
        .unwrap_or_default();
    lids.into_iter().map(|lid| boxed(lid, false)).collect()
}

fn boxed(aabb: collision::Aabb, top_only: bool) -> Solid {
    Solid {
        aabb: Aabb {
            min: aabb.min.as_vec3().to_array(),
            max: aabb.max.as_vec3().to_array(),
        },
        top_only,
    }
}
