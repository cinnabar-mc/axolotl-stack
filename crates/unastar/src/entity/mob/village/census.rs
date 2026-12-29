//! What a village counts now and then: its beds, and whether it may have
//! another iron golem or cat.
//!
//! One census a village every [`CENSUS_TICKS`], at most [`CENSUSES_PER_TICK`]
//! a tick for the whole server. The beds are the ones in its bounds that have
//! room above them, claimed or not; they limit how many villagers are born
//! (`super::love`). Where villages overlap a bed counts for one of them.
//!
//! A village wants a golem when it has 20 beds and 10 villagers, every villager
//! has a bed, three in four of all of them worked in the last day, and
//! it has fewer golems than one for every ten villagers, unloaded ones
//! included. Then one tick in 700 brings it: it stands in a random column within 8
//! blocks of the middle, on the highest block there if that is a whole one with
//! room above it. The next one waits for the next census.
//!
//! A cat is wanted for every four beds a villager owns, at most five, and
//! every cat in the village counts, tamed ones too. Every 1,200 ticks after it was
//! founded a village that wants one gets one, placed as a golem is.
//!
//! The 20 beds and 10 villagers, that nitwits and children count among those who did not
//! work, the beat of the cats, the distance from the middle and that three beds bring no
//! cat and four bring one are BDS 1.26.51's (`measured/technical/village_newcomers.json`).
//!
//! Provisional, from the Minecraft Wiki: that every villager needs a bed, one golem for
//! ten, five cats at most, and one tick in 700 (56 waits on BDS took 601 ticks on
//! average). Ours: how many columns are tried at once ([`COLUMNS`]), and that
//! `doMobSpawning` stops both.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use tracing::warn;

use super::poi::{self, Claims, Poi, PointsOfInterest};
use super::settlement::{Member, Role, VillageId, Villages, enrol};
use super::standing;
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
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
/// One tick in this many brings a wanted golem.
const GOLEM_CHANCE: u32 = 700;
/// Ticks between two cats of a village.
const CAT_TICKS: u64 = 1_200;
/// Random columns tried for one golem or cat: no beat of BDS's cats was missed for want
/// of a place, with beds standing in that square.
const COLUMNS: usize = 10;
/// How far from the middle of the village it tries (sideways, up and down).
const GOLEM_REACH: (i32, i32) = (8, 6);
/// The free room a golem needs.
const GOLEM_ROOM: DVec3 = DVec3::new(2.0, 3.0, 2.0);
/// Beds a village needs for each of its cats, and the most cats it gets.
const BEDS_PER_CAT: usize = 4;
const MOST_CATS: usize = 5;
const CAT_ROOM: DVec3 = DVec3::new(0.6, 0.7, 0.6);
const GOLEM: Newcomer = Newcomer {
    identifier: "minecraft:iron_golem",
    event: "minecraft:from_village",
    room: GOLEM_ROOM,
    role: Role::Defender,
};
const CAT: Newcomer = Newcomer {
    identifier: "minecraft:cat",
    event: "minecraft:spawn_from_village",
    room: CAT_ROOM,
    role: Role::Cat,
};

/// Who appears in a village.
#[derive(Debug, Clone, Copy)]
pub struct Newcomer {
    identifier: &'static str,
    event: &'static str,
    /// The free room it needs.
    room: DVec3,
    role: Role,
}

/// The last count of a village.
#[derive(Debug, Clone, Copy, Default)]
pub struct Census {
    /// Beds with room above them; `None` before the first census.
    pub beds: Option<usize>,
    pub wants_golem: bool,
    pub wants_cat: bool,
    /// The tick of the next one.
    next: u64,
}

/// The tick a villager last arrived at its job site.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct LastWorked(pub u64);

/// System (exclusive, `EntityLogicSet`): villages without places end, a few
/// others are counted, and golems and cats appear where they are wanted.
pub fn tick_villages(
    world: &mut World,
    mut due: Local<Vec<VillageId>>,
    mut wanting: Local<Vec<(VillageId, Newcomer)>>,
) {
    let now = world.resource::<TickCounter>().current;
    let mut villages = world.resource_mut::<Villages>();
    villages.forget_empty();
    for (id, village) in villages.iter_mut() {
        village.aggressors.retain(|aggressor| aggressor.until > now);
        standing::fade(&mut village.standings, &mut village.fades, now);
        if village.census.next <= now && due.len() < CENSUSES_PER_TICK {
            due.push(id);
        }
        if village.census.wants_golem {
            wanting.push((id, GOLEM));
        }
        let next_cat = village.next_cat.get_or_insert(now + CAT_TICKS);
        if *next_cat <= now {
            *next_cat = now + CAT_TICKS;
            if village.census.wants_cat {
                wanting.push((id, CAT));
            }
        }
    }
    for id in due.drain(..) {
        super::saved::drop_missing(world, id);
        count(world, id, now);
    }
    let spawns = world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.do_mob_spawning);
    for (id, newcomer) in wanting.drain(..) {
        let random = &mut world.resource_mut::<EntityRandom>().0;
        let comes = newcomer.role == Role::Cat || random.gen_ratio(1, GOLEM_CHANCE);
        if comes && spawns {
            appear(world, id, newcomer);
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
    let gone: Vec<IVec3> = {
        let points = world.resource::<PointsOfInterest>();
        let village = world.resource::<Villages>().get(id).into_iter();
        village
            .flat_map(|village| village.known())
            .filter(|&place| poi::at(world, points, place) == Some(None))
            .collect()
    };
    let wants_golem = beds.is_some_and(|beds| wants_golem(world, id, beds, now));
    let wants_cat = beds.is_some() && wants_cat(world, id);
    let wait = if beds.is_some() {
        CENSUS_TICKS
    } else {
        COUNT_AGAIN_TICKS
    };
    if let Some(village) = world.resource_mut::<Villages>().get_mut(id) {
        village.forget(&gone);
        village.census = Census {
            beds: beds.or(village.census.beds),
            wants_golem,
            wants_cat,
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
    let worked = villagers
        .iter()
        .filter(|&&mob| {
            let last = world.get::<LastWorked>(mob);
            last.is_some_and(|last| last.0 + WORK_MEMORY_TICKS > now)
        })
        .count();
    worked * 4 >= villagers.len() * 3
}

/// Whether the village `id` has fewer cats than its owned beds call for.
fn wants_cat(world: &World, id: VillageId) -> bool {
    let villages = world.resource::<Villages>();
    let villagers = villages
        .get(id)
        .map_or(&[][..], |village| village.villagers());
    let owned = villagers
        .iter()
        .filter(|&&mob| {
            let claims = world.get::<Claims>(mob);
            claims.is_some_and(|claims| claims.bed.is_some())
        })
        .count();
    villages.cats(id) < (owned / BEDS_PER_CAT).min(MOST_CATS)
}

/// Have `newcomer` appear in the village `id`, if one of the columns tried has room.
fn appear(world: &mut World, id: VillageId, newcomer: Newcomer) {
    let Some(centre) = world
        .resource::<Villages>()
        .get(id)
        .map(|village| village.bounds().centre())
    else {
        return;
    };
    let Some((feet, yaw)) = (0..COLUMNS).find_map(|_| place(world, centre, newcomer.room)) else {
        return;
    };
    let reference = ActorReference {
        identifier: newcomer.identifier.into(),
        event: Some(newcomer.event.into()),
    };
    match spawn_mob_as(world, &reference, feet, yaw, SpawnCause::Spawned) {
        // It counts at once, or a second one would follow before its own look
        // or before the next census.
        Ok(mob) => {
            enrol(
                world,
                mob,
                Some(Member {
                    village: id,
                    role: newcomer.role,
                }),
            );
            if let Some(village) = world.resource_mut::<Villages>().get_mut(id) {
                match newcomer.role {
                    Role::Cat => village.census.wants_cat = false,
                    _ => village.census.wants_golem = false,
                }
            }
        }
        Err(error) => warn!(%error, "a village could not make its golem or cat"),
    }
}

/// Try one random column near `centre`: where feet can be there with `room` free, and
/// which way they face.
fn place(world: &mut World, centre: IVec3, room: DVec3) -> Option<(DVec3, f32)> {
    let (sideways, up) = GOLEM_REACH;
    let rng = &mut world.resource_mut::<EntityRandom>().0;
    let x = centre.x + rng.gen_range(-sideways..=sideways);
    let z = centre.z + rng.gen_range(-sideways..=sideways);
    let yaw = rng.gen_range(0.0f32..360.0);
    let ground = highest_floor(world, IVec3::new(x, centre.y + up, z), 2 * up + 1)?;
    let feet = ground.as_dvec3() + DVec3::new(0.5, 1.0, 0.5);
    let half = room.with_y(0.0) / 2.0;
    let space = Aabb::new(feet - half, feet + half + DVec3::Y * room.y);
    (!collides_with_blocks(&*world, space)).then_some((feet, yaw))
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
