//! Everything but players in a portal (Q7).
//!
//! What touches a portal goes at once when the other side has one within reach;
//! only players make a new one be built. What came through does not go back
//! before [`COOLDOWN`] ticks have passed and it has been outside.

use std::collections::HashSet;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::contact::passage;
use super::records::PortalRecords;
use super::{is_portal, leads_to, link};
use crate::dimension::Dimension;
use crate::dimension::travel::{self, Arrival, Departing};
use crate::entity::components::{DroppedItem, FallingBlock, PhysicsBody, Player, Position};
use crate::entity::definition::components::RawCollisionBox;
use crate::entity::mob::MobKind;
use crate::entity::systems::BlockSource;
use crate::entity::xp_orb::XpOrb;

/// `PortalCooldown` in the saved record of what just came through.
pub const COOLDOWN: u32 = 300;
/// A body overlapping a cell by no more than this only touches it.
const TOUCH: f64 = 1.0e-7;
/// The widest and highest body looked at, in blocks.
const LARGEST: f64 = 16.0;

/// It came out of a portal.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct CameThrough {
    /// Ticks until it may go again.
    pub cooldown: u32,
    /// It has not been outside since.
    pub inside: bool,
}

impl CameThrough {
    pub const NOW: Self = Self {
        cooldown: COOLDOWN,
        inside: true,
    };
}

/// What portals look at, but for what just came through.
type Passer = (
    Or<(
        With<MobKind>,
        With<DroppedItem>,
        With<XpOrb>,
        With<FallingBlock>,
    )>,
    Without<Player>,
    Without<Departing>,
    Without<CameThrough>,
);

/// System (exclusive, after [`super::tick`]): counts down what came through and
/// sends on what is in a portal.
pub fn tick(
    world: &mut World,
    came: &mut QueryState<(Entity, &CameThrough)>,
    passers: &mut QueryState<(Entity, &Position), Passer>,
) {
    let came: Vec<(Entity, CameThrough)> = came
        .iter(world)
        .map(|(actor, came)| (actor, *came))
        .collect();
    for (actor, came) in came {
        let next = CameThrough {
            cooldown: came.cooldown.saturating_sub(1),
            inside: came.inside && portal_at(world, actor).is_some(),
        };
        let mut actor = world.entity_mut(actor);
        if next.cooldown == 0 && !next.inside {
            actor.remove::<CameThrough>();
        } else if next != came {
            actor.insert(next);
        }
    }
    let Some(to) = leads_to(world) else {
        return;
    };
    let columns = portal_columns(world, to);
    if columns.is_empty() {
        return;
    }
    let near: Vec<Entity> = passers
        .iter(world)
        .filter(|(_, position)| {
            let block = position.0.floor().as_ivec3();
            columns.contains(&(block.x >> 4, block.z >> 4))
        })
        .map(|(actor, _)| actor)
        .collect();
    for actor in near {
        let Some((feet, cell)) = portal_at(world, actor) else {
            continue;
        };
        if travel::may_go(world, actor)
            && let Some(passage) = passage(world, actor, feet, cell)
            && !link::builds(world, to, &passage)
        {
            travel::send_through(world, actor, to, Arrival::NetherPortal(passage));
        }
    }
}

/// The chunks here with a lit portal in or beside them; none when `to` has no
/// portal at all, as nothing goes through then.
fn portal_columns(world: &World, to: Dimension) -> HashSet<(i32, i32)> {
    let here = Dimension::of(world);
    let mut columns = HashSet::new();
    let Some(records) = world.get_resource::<PortalRecords>() else {
        return columns;
    };
    if !records.iter().any(|portal| portal.dimension == to) {
        return columns;
    }
    for portal in records.iter().filter(|portal| portal.dimension == here) {
        // A body that reaches in may stand in the next chunk.
        let first = portal.corner - IVec3::ONE;
        let last = portal.corner + portal.axis.along() * portal.width + IVec3::ONE;
        for x in first.x >> 4..=last.x >> 4 {
            columns.extend((first.z >> 4..=last.z >> 4).map(|z| (x, z)));
        }
    }
    columns
}

/// The feet of `actor`, and a portal block its box reaches into.
fn portal_at(world: &World, actor: Entity) -> Option<(DVec3, IVec3)> {
    let feet = world.get::<Position>(actor)?.0;
    let (width, height) = match world.get::<PhysicsBody>(actor) {
        Some(body) => (body.width, body.height),
        None => world
            .get::<RawCollisionBox>(actor)
            .map_or((0.0, 0.0), |b| (f64::from(b.width), f64::from(b.height))),
    };
    let half = (width.clamp(0.0, LARGEST) / 2.0 - TOUCH).max(0.0);
    let top = (height.clamp(0.0, LARGEST) - TOUCH).max(0.0);
    let min = (feet - DVec3::new(half, 0.0, half)).floor().as_ivec3();
    let max = (feet + DVec3::new(half, top, half)).floor().as_ivec3();
    for y in min.y..=max.y {
        for x in min.x..=max.x {
            for z in min.z..=max.z {
                let cell = IVec3::new(x, y, z);
                if world.block_at(cell).is_some_and(is_portal) {
                    return Some((feet, cell));
                }
            }
        }
    }
    None
}
