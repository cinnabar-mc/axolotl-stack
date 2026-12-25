//! What a village counts now and then: its beds, and whether it may have
//! another iron golem.
//!
//! One census a village every [`CENSUS_TICKS`], at most [`CENSUSES_PER_TICK`]
//! a tick for the whole server. The beds are the ones in its bounds that have
//! room above them, claimed or not; they limit how many villagers are born
//! (`super::love`). Where villages overlap a bed counts for one of them.
//!
//! A village wants a golem when it has 20 beds and 10 villagers, every villager
//! has a bed, three in four of those that can work did so in the last day, and
//! it has fewer golems than one for every ten villagers, unloaded ones
//! included. Then one tick in 700 tries one random column near its middle: the
//! golem stands on the highest block there if that is a whole one with room
//! above it. The next one waits for the next census.
//!
//! These are the Minecraft Wiki's numbers for Bedrock; none is measured.
//! Provisional too: a villager's work is forgotten when its chunk unloads, and
//! `doMobSpawning` keeps golems from appearing.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use tracing::warn;

use super::poi::{self, Claims, Poi, PointsOfInterest};
use super::settlement::{Member, Role, VillageId, Villages, enrol};
use super::{NITWIT, is_child};
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::mob::events::is_family;
use crate::entity::mob::{ActorReference, SpawnCause, spawn_mob_as};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::registry::collision::{Aabb, block_collision_boxes};
use crate::world::rules::GameRules;

const CENSUS_TICKS: u64 = 100;
const CENSUSES_PER_TICK: usize = 2;
/// Ticks until a census that found columns unread is repeated.
const COUNT_AGAIN_TICKS: u64 = 5;
const GOLEM_BEDS: usize = 20;
/// Villagers a village needs for each of its golems.
const VILLAGERS_PER_GOLEM: usize = 10;
/// A villager worked lately if it did within this many ticks: a day.
const WORK_MEMORY_TICKS: u64 = 24_000;
/// One tick in this many tries to place a wanted golem.
const GOLEM_CHANCE: u32 = 700;
/// How far from the middle of the village it tries (sideways, up and down).
const GOLEM_REACH: (i32, i32) = (8, 6);
/// The free room a golem needs.
const GOLEM_ROOM: DVec3 = DVec3::new(2.0, 3.0, 2.0);
const GOLEM: (&str, &str) = ("minecraft:iron_golem", "minecraft:from_village");

/// The last count of a village.
#[derive(Debug, Clone, Copy, Default)]
pub struct Census {
    /// Beds with room above them; `None` before the first census.
    pub beds: Option<usize>,
    pub wants_golem: bool,
    /// The tick of the next one.
    next: u64,
}

/// The tick a villager last arrived at its job site.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct LastWorked(pub u64);

/// System (exclusive, `EntityLogicSet`): villages without places end, a few
/// others are counted, and golems appear where they are wanted.
pub fn tick_villages(
    world: &mut World,
    mut due: Local<Vec<VillageId>>,
    mut wanting: Local<Vec<VillageId>>,
) {
    let now = world.resource::<TickCounter>().current;
    let mut villages = world.resource_mut::<Villages>();
    villages.forget_empty();
    for (id, village) in villages.iter_mut() {
        village.aggressors.retain(|aggressor| aggressor.until > now);
        if village.census.next <= now && due.len() < CENSUSES_PER_TICK {
            due.push(id);
        }
        if village.census.wants_golem {
            wanting.push(id);
        }
    }
    for id in due.drain(..) {
        count(world, id, now);
    }
    let spawns = world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.do_mob_spawning);
    for id in wanting.drain(..) {
        let tries = world
            .resource_mut::<EntityRandom>()
            .0
            .gen_ratio(1, GOLEM_CHANCE);
        if tries && spawns {
            spawn_golem(world, id);
        }
    }
}

fn count(world: &mut World, id: VillageId, now: u64) {
    let Some(village) = world.resource::<Villages>().get(id) else {
        return;
    };
    let bounds = village.bounds();
    let around = world.resource::<Villages>().overlapping(bounds);
    let beds = world.resource_scope(|world, mut points: Mut<PointsOfInterest>| {
        let world = &*world;
        let villages = world.resource::<Villages>();
        points.count(world, (bounds.min, bounds.max), |place, kind| {
            kind == Poi::Bed
                && villages.owner_of_bed(place, &around) == Some(id)
                && poi::has_headroom(world, place)
        })
    });
    let wants_golem = beds.is_some_and(|beds| wants_golem(world, id, beds, now));
    let wait = if beds.is_some() {
        CENSUS_TICKS
    } else {
        COUNT_AGAIN_TICKS
    };
    if let Some(village) = world.resource_mut::<Villages>().get_mut(id) {
        village.census = Census {
            beds: beds.or(village.census.beds),
            wants_golem,
            next: now + wait,
        };
    }
}

fn wants_golem(world: &World, id: VillageId, beds: usize, now: u64) -> bool {
    let villages = world.resource::<Villages>();
    let Some(village) = villages.get(id) else {
        return false;
    };
    let villagers = village.villagers();
    if beds < GOLEM_BEDS || villages.golems(id) >= villagers.len() / VILLAGERS_PER_GOLEM {
        return false;
    }
    let housed = |&mob: &Entity| {
        let claims = world.get::<Claims>(mob);
        claims.is_some_and(|claims| claims.bed.is_some())
    };
    if !villagers.iter().all(housed) {
        return false;
    }
    let workers = villagers
        .iter()
        .filter(|&&mob| !is_child(world, mob) && !is_family(world, mob, NITWIT))
        .count();
    let worked = villagers
        .iter()
        .filter(|&&mob| {
            let last = world.get::<LastWorked>(mob);
            last.is_some_and(|last| last.0 + WORK_MEMORY_TICKS > now)
        })
        .count();
    worked * 4 >= workers * 3
}

/// Try to place a golem in the village `id`.
fn spawn_golem(world: &mut World, id: VillageId) {
    let Some(centre) = world
        .resource::<Villages>()
        .get(id)
        .map(|village| village.bounds().centre())
    else {
        return;
    };
    let (sideways, up) = GOLEM_REACH;
    let rng = &mut world.resource_mut::<EntityRandom>().0;
    let x = centre.x + rng.gen_range(-sideways..=sideways);
    let z = centre.z + rng.gen_range(-sideways..=sideways);
    let yaw = rng.gen_range(0.0f32..360.0);
    let Some(ground) = highest_floor(world, IVec3::new(x, centre.y + up, z), 2 * up + 1) else {
        return;
    };
    let feet = ground.as_dvec3() + DVec3::new(0.5, 1.0, 0.5);
    let half = GOLEM_ROOM.with_y(0.0) / 2.0;
    let room = Aabb::new(feet - half, feet + half + DVec3::Y * GOLEM_ROOM.y);
    if collides_with_blocks(&*world, room) {
        return;
    }
    let (identifier, event) = GOLEM;
    let reference = ActorReference {
        identifier: identifier.into(),
        event: Some(event.into()),
    };
    match spawn_mob_as(world, &reference, feet, yaw, SpawnCause::Spawned) {
        // It counts at once, or a second one would follow before its own look
        // or before the next census.
        Ok(golem) => {
            enrol(
                world,
                golem,
                Some(Member {
                    village: id,
                    role: Role::Defender,
                }),
            );
            if let Some(village) = world.resource_mut::<Villages>().get_mut(id) {
                village.census.wants_golem = false;
            }
        }
        Err(error) => warn!(%error, "a village could not make its golem"),
    }
}

/// The highest block with a collision box from `top` down, at most `depth`
/// blocks, if its top is a whole one.
pub(crate) fn highest_floor(world: &World, top: IVec3, depth: i32) -> Option<IVec3> {
    let mut boxes = Vec::new();
    for down in 0..depth {
        let block = top - IVec3::Y * down;
        boxes.clear();
        block_collision_boxes(world.block_at(block)?, &mut boxes);
        if !boxes.is_empty() {
            let whole = |shape: &Aabb| {
                shape.max.y >= 1.0
                    && shape.min.x <= 0.0
                    && shape.min.z <= 0.0
                    && shape.max.x >= 1.0
                    && shape.max.z >= 1.0
            };
            return boxes.iter().any(whole).then_some(block);
        }
    }
    None
}
