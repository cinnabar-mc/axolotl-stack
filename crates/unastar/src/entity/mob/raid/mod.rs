//! Raids on villages (decision 0131).
//!
//! A raid begins where a player's Raid Omen runs out inside a village
//! ([`omen`]). A village has at most one. It sends wave after wave of raiders
//! ([`WAVES`]): three on easy, five on normal, seven on hard. The first comes 15
//! seconds after it began, each other so long after the last raider of the one
//! before fell.
//!
//! The raiders are ordinary mobs: `minecraft:spawn_for_raid` gives them what
//! makes them raid (`behavior.move_to_village`, more loot, doors they break).
//! Here is only who belongs to which raid ([`Raider`]) and how it goes:
//!
//! - The village wins with the last raider of the last wave. Every player who
//!   killed one is a Hero of the Village.
//! - It loses when it has no villager left or is no village any more; the
//!   raiders celebrate (`minecraft:start_celebrating`).
//! - After 48,000 ticks, or when a wave finds no place, the raid is over without
//!   either (`minecraft:raid_expired`).
//!
//! Players around the village get its bar once a second, as BDS sends a boss's.
//!
//! A raider that is unloaded with its chunk still counts, by its unique id, until
//! it is back ([`returned`]). One that is loaded and has no raid any more is let
//! go like those of an expired raid, so that it may despawn.
//!
//! A raid whose villagers are all unloaded stands still ([`villager_unloaded`]),
//! and so does one the middle of whose village is not loaded. Raids are saved
//! with the level data ([`record`]). When the villagers are back they have
//! [`FOUND_TICKS`] to make a village again: a village has no name that outlives
//! it, so the raid goes on with the one that lies there.
//!
//! A bell of the village rings as a raid begins and until each wave is there.
//! Villagers hide from the first to the last tick of it (`village::alarm`), and
//! celebrate when the raiders are beaten
//! (`minecraft:start_celebrating`). A mob with `minecraft:can_join_raid` that
//! is in the village and has a raider near it for a while is counted in
//! ([`JOIN_REACH`]). Without a
//! player near the raid stands still.
//!
//! Measured (BDS 1.26.51, `unastar-data/data/measured/technical/raid_easy.json`,
//! `raid_normal.json` and `raid_hard.json`): the waves of each difficulty, the times,
//! where a wave stands, the bar's texts, the bell and Hero of the Village I for
//! 48,000 ticks. Provisional, the Minecraft Wiki's for Bedrock: how long a raid lasts at most, and what a raid does
//! that finds no place.

pub mod omen;
pub mod record;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::{Range, RangeInclusive};

use bevy_ecs::lifecycle::HookContext;
use bevy_ecs::prelude::*;
use bevy_ecs::world::DeferredWorld;
use glam::{DVec3, IVec3};
use rand::Rng;
use tracing::warn;
use uuid::Uuid;

use super::boss::bar::send_raid_bar;
use super::combat::Hit;
use super::components::SelfEvent;
use super::components::raider::{CanJoinRaid, MoveToVillageGoal};
use super::events::fire_named;
use super::net::sound::play_level_sound;
use super::persistence::{MobUniqueId, mark_exchanged};
use super::state::Dead;
use super::village::alarm::{Alarmed, alarm};
use super::village::census::highest_floor;
use super::village::is_watched;
use super::village::settlement::{Bounds, VillageId, Villages, unloading};
use super::{ActorReference, SpawnCause, spawn_mob_as};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    ActiveEffect, EffectType, Health, Player, PlayerSession, PlayerUuid, Position,
};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::{collides_with_blocks, living_liquid};
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT, riding};
use crate::registry::block::BlockId;
use crate::registry::collision::Aabb;
use crate::world::ecs::{ChunkManager, world_to_chunk_coords};
use crate::world::rules::Difficulty;

const FOR_RAID: &str = "minecraft:spawn_for_raid";
const WITH_PILLAGER: &str = "minecraft:spawn_for_raid_with_pillager_rider";
const WITH_EVOKER: &str = "minecraft:spawn_for_raid_with_evoker_rider";
const PILLAGER: &str = "minecraft:pillager";
const VINDICATOR: &str = "minecraft:vindicator";
const WITCH: &str = "minecraft:witch";
const EVOKER: &str = "minecraft:evocation_illager";
const RAVAGER: &str = "minecraft:ravager";

/// Who comes in each wave: the mob, the event it spawns with, and how many.
const WAVES: [&[(&str, &str, u32)]; 7] = [
    &[(PILLAGER, FOR_RAID, 4)],
    &[(PILLAGER, FOR_RAID, 3), (VINDICATOR, FOR_RAID, 2)],
    &[(PILLAGER, FOR_RAID, 3), (RAVAGER, FOR_RAID, 1)],
    &[(PILLAGER, FOR_RAID, 3), (WITCH, FOR_RAID, 3)],
    &[
        (VINDICATOR, FOR_RAID, 4),
        (EVOKER, FOR_RAID, 1),
        (RAVAGER, FOR_RAID, 1),
        (RAVAGER, WITH_PILLAGER, 1),
    ],
    &[
        (PILLAGER, FOR_RAID, 5),
        (VINDICATOR, FOR_RAID, 2),
        (EVOKER, FOR_RAID, 1),
    ],
    &[
        (VINDICATOR, FOR_RAID, 6),
        (WITCH, FOR_RAID, 1),
        (EVOKER, FOR_RAID, 2),
        (RAVAGER, WITH_PILLAGER, 1),
        (RAVAGER, WITH_EVOKER, 1),
    ],
];
/// Ticks from the first ring of the bell to the first wave, and to each later one.
pub const GATHERING_TICKS: u32 = 301;
pub const PAUSE_TICKS: u32 = 301;
/// Ticks from the last raider's death until the next wave gathers, or the village
/// has won: every pause and both victories of the recording are this long.
pub const QUIET_TICKS: u32 = 41;
/// The longest a raid lasts, and how long its end is shown.
const LONGEST_TICKS: u64 = 48_000;
const END_TICKS: u32 = 600;
/// Ticks between two rings of the bell while a wave gathers: the least and the most
/// of the 31 recorded.
const TOLL_TICKS: RangeInclusive<u32> = 63..=100;
/// Where a wave comes: this far from the middle of the village and up or down,
/// on one of so many random columns, and the room it needs. Each raider has a
/// block of its own at most so far from there.
const WAVE_DISTANCE: Range<f64> = 52.0..72.0;
const WAVE_HEIGHT: i32 = 16;
const WAVE_SPREAD: i32 = 4;
const COLUMNS: usize = 20;
const ROOM: DVec3 = DVec3::new(2.0, 2.4, 2.0);
/// A wave without a place tries again after this many ticks, so many times.
const RETRY_TICKS: u32 = 20;
const TRIES: u32 = 5;
/// How far from the middle of the village the bar is seen.
const BAR_REACH: IVec3 = IVec3::new(64, 44, 64);
/// The most raids at a time and heroes of one: limits of ours.
const MOST_RAIDS: usize = 64;
const MOST_HEROES: usize = 64;
/// Hero of the Village: 40 minutes of its first level.
const HERO_TICKS: u32 = 48_000;
/// Ticks between two sends of the bar.
const BEAT_TICKS: u32 = 20;
const EXPIRED: &str = "minecraft:raid_expired";
const CHEER: &str = "minecraft:start_celebrating";
/// Ticks between two looks for who joins and who hides, and the most raiders
/// there are at a time with those that joined.
const LOOK_TICKS: u64 = 20;
/// A mob joins once a raider was this near for so long. BDS 1.26.51's trigger is
/// not known; this gives what every look of `measured/technical/raid_join.json`
/// shows: four that could not move were of the raid in its fourth wave, not before.
const JOIN_REACH: f64 = 23.0;
const JOIN_TICKS: u64 = 100;
/// Ticks between two horns while a wave fights (`raid_away.json` and the restart).
const HORN_TICKS: u32 = 600;
const MOST_RAIDERS: usize = 32;
/// The most unloaded villagers a raid remembers.
const MOST_ABSENT: usize = 256;
/// How long a village that is loaded again may take to be one.
const FOUND_TICKS: u32 = 1200;
const HORN: &str = "raid.horn";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RaidId(u32);

/// The mob is part of a raid (the `is_raider` filter).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet", on_replace = left)]
pub struct Raider(pub RaidId);

/// The tick since when a raider has been near a mob that can join the raid.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Joins(u64);

/// A raider that unloads stays in its raid.
fn left(mut world: DeferredWorld<'_>, context: HookContext) {
    let raider = world.get::<Raider>(context.entity).copied();
    if let (Some(raider), Some(id)) = (raider, unloading(&world, context.entity)) {
        let health = health_of(&world, context.entity);
        if let Some(mut raids) = world.get_resource_mut::<Raids>()
            && raids.raids.contains_key(&raider.0)
        {
            raids.away.insert(id, (raider.0, health));
        }
    }
}

/// `mob`, whose record names it `id`, is loaded: it goes on with its raid, or is
/// let go if it was in one that is over or forgotten.
pub fn returned(world: &mut World, mob: Entity, id: i64) {
    let raid = world.get_resource_mut::<Raids>().and_then(|mut raids| {
        for raid in raids.raids.values_mut() {
            raid.absent.remove(&id);
        }
        let (raid, _) = raids.away.remove(&id)?;
        raids.raids.get_mut(&raid)?.raiders.push(mob);
        Some(raid)
    });
    if let Some(raid) = raid {
        world.entity_mut(mob).insert(Raider(raid));
    } else if world.get::<MoveToVillageGoal>(mob).is_some() {
        fire_named(world, mob, &SelfEvent(EXPIRED.into()), None, "raid");
    }
}

/// The villager named `id` of `village` is unloaded, not dead: a raid on the
/// village is not lost while one is.
pub fn villager_unloaded(world: &mut DeferredWorld<'_>, village: VillageId, id: i64) {
    if let Some(mut raids) = world.get_resource_mut::<Raids>()
        && let Some(raid) = raids
            .raids
            .values_mut()
            .find(|raid| raid.village == Some(village))
        && raid.absent.len() < MOST_ABSENT
    {
        raid.absent.insert(id);
    }
}

/// How a raid ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Victory,
    Defeat,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The next wave comes in `left` of `of` ticks.
    Gathering {
        left: u32,
        of: u32,
    },
    Fighting,
    Over {
        end: End,
        left: u32,
    },
}

#[derive(Debug)]
pub struct Raid {
    /// `None` while it is not loaded.
    village: Option<VillageId>,
    /// How long the raid still waits for a village.
    patience: u32,
    /// The villagers that are unloaded, by unique id.
    absent: HashSet<i64>,
    /// The village's, while it lasts.
    bounds: Bounds,
    /// The waves there are, and those that came.
    pub waves: usize,
    pub wave: usize,
    pub phase: Phase,
    began: u64,
    tries: u32,
    raiders: Vec<Entity>,
    /// How many of its raiders are unloaded, and their health.
    away: (usize, f32),
    /// The health the wave came with.
    strength: f32,
    /// What the bar of a lost raid stands at.
    remains: f32,
    /// Players who killed a raider.
    heroes: Vec<Uuid>,
    /// Ticks until the bar is sent again.
    beat: u32,
    /// Ticks until the bell rings again.
    toll: u32,
    /// For how many ticks no raider has been left.
    quiet: u32,
    /// Ticks until the horn sounds again.
    horn: u32,
    /// A player is near ([`is_watched`]).
    watched: bool,
}

/// The raids of this world.
#[derive(Resource, Debug, Default)]
pub struct Raids {
    raids: BTreeMap<RaidId, Raid>,
    /// The raiders that are unloaded, by unique id: their raid and health.
    away: HashMap<i64, (RaidId, f32)>,
    next: u32,
}

impl Raids {
    /// The raid on `village`.
    pub fn on(&self, village: VillageId) -> Option<&Raid> {
        self.raids
            .values()
            .find(|raid| raid.village == Some(village))
    }

    #[cfg(test)]
    pub(crate) fn on_mut(&mut self, village: VillageId) -> Option<&mut Raid> {
        self.raids
            .values_mut()
            .find(|raid| raid.village == Some(village))
    }
}

/// A first wave stands at `feet`, sent against a village that is not loaded.
#[cfg(test)]
pub(crate) fn wave_at(world: &mut World, feet: DVec3) {
    let id = RaidId(0);
    let middle = feet.floor().as_ivec3();
    let mut raid = Raid {
        village: None,
        patience: FOUND_TICKS,
        absent: HashSet::from([1]),
        bounds: Bounds {
            min: middle - IVec3::splat(8),
            max: middle + IVec3::splat(8),
        },
        waves: 3,
        wave: 0,
        phase: Phase::Fighting,
        began: world.resource::<TickCounter>().current,
        tries: 0,
        raiders: Vec::new(),
        away: (0, 0.0),
        strength: 0.0,
        remains: 0.0,
        heroes: Vec::new(),
        beat: 0,
        toll: 0,
        quiet: 0,
        horn: 0,
        watched: true,
    };
    raid.send_wave(world, id, feet);
    let mut raids = world.get_resource_or_init::<Raids>();
    raids.raids.insert(id, raid);
}

/// How many raiders are in the world, and how many are waited for.
#[cfg(test)]
pub(crate) fn raiders_here_and_away(raids: &Raids) -> (usize, usize) {
    let here = raids.raids.values().map(|raid| raid.raiders.len());
    (here.sum(), raids.away.len())
}

impl Raid {
    pub fn raiders(&self) -> &[Entity] {
        &self.raiders
    }

    fn is_over(&self) -> bool {
        matches!(self.phase, Phase::Over { .. })
    }
}

/// Begin a raid on the village `feet` is in, unless it has one. Whether it did.
pub fn begin(world: &mut World, feet: IVec3) -> bool {
    let waves = match world.resource::<Difficulty>() {
        Difficulty::Peaceful => return false,
        Difficulty::Easy => 3,
        Difficulty::Normal => 5,
        Difficulty::Hard => WAVES.len(),
    };
    let villages = world.resource::<Villages>();
    let Some(village) = villages.at(feet) else {
        return false;
    };
    let Some(bounds) = villages.get(village).map(|village| village.bounds()) else {
        return false;
    };
    let began = world.resource::<TickCounter>().current;
    record::adopt(world);
    let mut raids = world.get_resource_or_init::<Raids>();
    let taken =
        raids.on(village).is_some() || raids.raids.values().any(|raid| raid.bounds.contains(feet));
    if taken || raids.raids.len() >= MOST_RAIDS {
        return false;
    }
    let id = RaidId(raids.next);
    raids.next = raids.next.wrapping_add(1);
    let raid = Raid {
        village: Some(village),
        patience: 0,
        absent: HashSet::new(),
        bounds,
        waves,
        wave: 0,
        phase: Phase::Gathering {
            left: GATHERING_TICKS,
            of: GATHERING_TICKS,
        },
        began,
        tries: 0,
        raiders: Vec::new(),
        away: (0, 0.0),
        strength: 0.0,
        remains: 0.0,
        heroes: Vec::new(),
        beat: 0,
        toll: 0,
        quiet: 0,
        horn: 0,
        watched: true,
    };
    raids.raids.insert(id, raid);
    let villagers = villagers_of(world, village);
    keep(world, &villagers);
    true
}

/// A saved raid names its raiders and villagers, so storage must have them: those
/// of `mobs` that were never saved are, in the same tick as the raid.
fn keep(world: &mut World, mobs: &[Entity]) {
    for &mob in mobs {
        if world.get::<MobUniqueId>(mob).is_none() {
            mark_exchanged(world, mob);
        }
    }
}

/// Ring a bell of the village.
fn ring_bell(world: &mut World, village: VillageId) {
    let is_bell = |at: IVec3| {
        let registry = world.registry();
        world
            .block_at(at)
            .and_then(|state| registry.get_by_runtime_id(state))
            .is_some_and(|block| block.block_id() == BlockId::BELL)
    };
    let bell = world
        .resource::<Villages>()
        .get(village)
        .and_then(|village| village.places().iter().copied().find(|at| is_bell(*at)));
    if let Some(bell) = bell {
        crate::server::game::utility::ring_powered_bell(world, bell);
    }
}

/// How a raid finds its village.
enum Attendance {
    Here(VillageId),
    /// Not loaded, or not a village again yet.
    Asleep,
    /// Its last villager died or became something else.
    Lost,
}

/// `target` took `hit`; `killed` when it died of it. A player who kills a raider
/// is a hero if the village wins.
pub fn after_hit(world: &mut World, target: Entity, hit: &Hit, killed: bool) {
    let (true, Some(raider)) = (killed, world.get::<Raider>(target).copied()) else {
        return;
    };
    let killer = hit
        .attacker
        .and_then(|attacker| world.get::<PlayerUuid>(attacker))
        .map(|uuid| uuid.0);
    if let Some(killer) = killer
        && let Some(mut raids) = world.get_resource_mut::<Raids>()
        && let Some(raid) = raids.raids.get_mut(&raider.0)
        && !raid.heroes.contains(&killer)
        && raid.heroes.len() < MOST_HEROES
    {
        raid.heroes.push(killer);
    }
}

/// System (exclusive, `EntityLogicSet`): every raid goes on by a tick.
pub fn tick_raids(world: &mut World) {
    record::adopt(world);
    if world
        .get_resource::<Raids>()
        .is_none_or(|raids| raids.raids.is_empty())
    {
        return;
    }
    world.resource_scope(|world, mut raids: Mut<Raids>| {
        let Raids { raids, away, .. } = &mut *raids;
        raids.retain(|id, raid| {
            let far = away.values().filter(|(raid, _)| raid == id);
            raid.away = far.fold((0, 0.0), |(count, sum), (_, health)| {
                (count + 1, sum + *health)
            });
            raid.show(world);
            raid.step(world, *id)
        });
        away.retain(|_, (id, _)| raids.get(id).is_some_and(|raid| !raid.is_over()));
    });
}

impl Raid {
    /// One tick; `false` once it is over and its end was shown.
    fn step(&mut self, world: &mut World, id: RaidId) -> bool {
        if let Phase::Over { left, .. } = &mut self.phase {
            *left = left.saturating_sub(1);
            return *left > 0;
        }
        let now = world.resource::<TickCounter>().current;
        let peaceful = *world.resource::<Difficulty>() == Difficulty::Peaceful;
        if peaceful || now.saturating_sub(self.began) > LONGEST_TICKS {
            self.end(world, End::Expired);
            return true;
        }
        // Checked with the villages, not each tick.
        if now.is_multiple_of(LOOK_TICKS) {
            self.watched = is_watched(world, self.bounds.centre());
        }
        if !self.watched {
            return true;
        }
        match self.attend(world) {
            Attendance::Here(village) => {
                if now.is_multiple_of(LOOK_TICKS) {
                    if !self.raiders.is_empty() {
                        self.recruit(world, id);
                    }
                    hide(world, village);
                }
                if matches!(self.phase, Phase::Gathering { .. }) {
                    self.toll_bell(world, village);
                }
            }
            Attendance::Asleep => return true,
            Attendance::Lost => {
                self.end(world, End::Defeat);
                return true;
            }
        }
        match self.phase {
            Phase::Gathering { left, of } if left > 0 => {
                self.phase = Phase::Gathering { left: left - 1, of };
            }
            Phase::Gathering { of, .. } => {
                if let Some(feet) = wave_place(world, self.bounds.centre()) {
                    self.tries = 0;
                    self.send_wave(world, id, feet);
                } else if self.tries < TRIES {
                    let left = RETRY_TICKS;
                    self.phase = Phase::Gathering { left, of };
                    self.tries += 1;
                } else {
                    self.end(world, End::Expired);
                }
            }
            Phase::Fighting => {
                self.muster(world, id);
                self.sound_horn(world);
                // Until the wave counts as beaten the bar says that none is left.
                let left = !self.raiders.is_empty() || self.away.0 > 0;
                self.quiet = if left { 0 } else { self.quiet + 1 };
                let cleared = self.quiet >= QUIET_TICKS;
                if cleared && self.wave < self.waves {
                    self.toll = 0;
                    self.quiet = 0;
                    self.phase = Phase::Gathering {
                        left: PAUSE_TICKS,
                        of: PAUSE_TICKS,
                    };
                } else if cleared {
                    self.end(world, End::Victory);
                }
            }
            Phase::Over { .. } => {}
        }
        true
    }

    fn attend(&mut self, world: &World) -> Attendance {
        let villages = world.resource::<Villages>();
        let middle = self.bounds.centre();
        // Founded again by another bed it may lie a little off.
        let village = self.village.or_else(|| {
            villages
                .overlapping(self.bounds)
                .into_iter()
                .min_by_key(|(id, bounds)| (bounds.centre().distance_squared(middle), *id))
                .map(|(id, _)| id)
        });
        let village = village.and_then(|id| Some((id, villages.get(id)?)));
        if let Some((id, village)) = village.filter(|(_, village)| !village.villagers().is_empty())
        {
            self.village = Some(id);
            self.patience = 0;
            self.bounds = village.bounds();
            return Attendance::Here(id);
        }
        let (x, z) = world_to_chunk_coords(middle.x, middle.z);
        let loaded = world
            .get_resource::<ChunkManager>()
            .is_some_and(|chunks| chunks.get_by_coords(x, z).is_some());
        if !loaded || !self.absent.is_empty() {
            self.village = None;
            self.patience = FOUND_TICKS;
            return Attendance::Asleep;
        }
        if self.patience == 0 {
            return Attendance::Lost;
        }
        self.patience -= 1;
        Attendance::Asleep
    }

    /// The bell rings when it is due.
    fn toll_bell(&mut self, world: &mut World, village: VillageId) {
        self.toll = self.toll.saturating_sub(1);
        if self.toll > 0 {
            return;
        }
        self.toll = world.resource_mut::<EntityRandom>().0.gen_range(TOLL_TICKS);
        ring_bell(world, village);
    }

    /// The horn sounds again from one of the raiders.
    fn sound_horn(&mut self, world: &World) {
        self.horn = self.horn.saturating_sub(1);
        if self.horn > 0 {
            return;
        }
        self.horn = HORN_TICKS;
        if let Some(raider) = self.raiders.first().copied()
            && let Some(feet) = world.get::<Position>(raider)
        {
            play_level_sound(world, Some(raider), feet.0, HORN, -1);
        }
    }

    /// Who can join a raid, is in the village and had a raider near it for long
    /// enough does.
    fn recruit(&mut self, world: &mut World, id: RaidId) {
        type Free = (With<CanJoinRaid>, Without<Raider>, Without<Dead>);
        let room = MOST_RAIDERS.saturating_sub(self.raiders.len() + self.away.0);
        let now = world.resource::<TickCounter>().current;
        let places: Vec<DVec3> = self
            .raiders
            .iter()
            .filter_map(|&raider| world.get::<Position>(raider))
            .map(|feet| feet.0)
            .collect();
        let mut mobs = world.query_filtered::<(Entity, &Position, Option<&Joins>), Free>();
        let free: Vec<(Entity, bool, Option<Joins>)> = mobs
            .iter(world)
            .filter(|(_, feet, _)| self.bounds.contains(feet.0.floor().as_ivec3()))
            .map(|(mob, feet, joins)| {
                let near = |place: &DVec3| place.distance(feet.0) <= JOIN_REACH;
                (mob, places.iter().any(near), joins.copied())
            })
            .take(room)
            .collect();
        for (mob, near, since) in free {
            match since {
                None if near => {
                    world.entity_mut(mob).insert(Joins(now));
                }
                Some(_) if !near => {
                    world.entity_mut(mob).remove::<Joins>();
                }
                Some(since) if now.saturating_sub(since.0) >= JOIN_TICKS => {
                    world.entity_mut(mob).remove::<Joins>();
                    world.entity_mut(mob).insert(Raider(id));
                    self.raiders.push(mob);
                    self.strength += health_of(world, mob);
                    mark_exchanged(world, mob);
                    fire_named(world, mob, &SelfEvent(FOR_RAID.into()), None, "raid");
                }
                _ => {}
            }
        }
    }

    /// The next wave stands at `feet`.
    fn send_wave(&mut self, world: &mut World, id: RaidId, feet: DVec3) {
        let mut taken = Vec::new();
        for (identifier, event, count) in WAVES[self.wave] {
            let reference = ActorReference {
                identifier: (*identifier).into(),
                event: Some((*event).into()),
            };
            for _ in 0..*count {
                let place = own_place(world, feet, &mut taken);
                match spawn_mob_as(world, &reference, place, 0.0, SpawnCause::Spawned) {
                    Ok(raider) => {
                        world.entity_mut(raider).insert(Raider(id));
                        mark_exchanged(world, raider);
                        self.raiders.push(raider);
                    }
                    Err(error) => warn!(%identifier, %error, "a raider did not come"),
                }
            }
        }
        self.wave += 1;
        self.phase = Phase::Fighting;
        self.strength = self.health(world);
        self.horn = HORN_TICKS;
        play_level_sound(world, self.raiders.first().copied(), feet, HORN, -1);
    }

    /// Who is still there: the living raiders and those who came riding on one.
    fn muster(&mut self, world: &mut World, id: RaidId) {
        self.raiders.retain(|&raider| {
            world.get::<Raider>(raider).is_some() && world.get::<Dead>(raider).is_none()
        });
        let riders: Vec<Entity> = self
            .raiders
            .iter()
            .flat_map(|&raider| riding::riders_of(world, raider))
            .copied()
            .filter(|&rider| {
                world.get::<Player>(rider).is_none() && world.get::<Raider>(rider).is_none()
            })
            .collect();
        for rider in riders {
            world.entity_mut(rider).insert(Raider(id));
            mark_exchanged(world, rider);
            self.raiders.push(rider);
            self.strength += health_of(world, rider);
        }
    }

    fn health(&self, world: &World) -> f32 {
        let healths = self.raiders.iter();
        healths.map(|&raider| health_of(world, raider)).sum()
    }

    fn end(&mut self, world: &mut World, end: End) {
        // BDS 1.26.51 leaves the bar of a lost raid where it stood.
        self.remains = self.share(world);
        self.phase = Phase::Over {
            end,
            left: END_TICKS,
        };
        let event = match end {
            End::Defeat => CHEER,
            End::Victory | End::Expired => EXPIRED,
        };
        for raider in std::mem::take(&mut self.raiders) {
            if world.get::<Raider>(raider).is_some() {
                world.entity_mut(raider).remove::<Raider>();
                fire_named(world, raider, &SelfEvent(event.into()), None, "raid");
            }
        }
        if end == End::Victory {
            self.thank(world);
            self.rejoice(world);
        }
    }

    /// The villagers come out and celebrate.
    fn rejoice(&self, world: &mut World) {
        let villagers = self
            .village
            .map_or_else(Vec::new, |village| villagers_of(world, village));
        for villager in villagers {
            world.entity_mut(villager).remove::<Alarmed>();
            fire_named(world, villager, &SelfEvent(CHEER.into()), None, "raid");
        }
    }

    fn thank(&self, world: &mut World) {
        let Some(hero) = EffectType::from_name("village_hero") else {
            return;
        };
        let mut players = world.query_filtered::<(Entity, &PlayerUuid), With<Player>>();
        let heroes: Vec<Entity> = players
            .iter(world)
            .filter(|(_, uuid)| self.heroes.contains(&uuid.0))
            .map(|(player, _)| player)
            .collect();
        for player in heroes {
            // Without particles, as BDS 1.26.51 gives it.
            let effect = ActiveEffect {
                show_particles: false,
                ..ActiveEffect::new(0, HERO_TICKS)
            };
            crate::entity::effects::show_on_screen(world, player, hero);
            crate::entity::effects::give(world, player, hero, effect);
        }
    }

    /// What the bar says and how full it is.
    /// How much of the wave's health is left.
    fn share(&self, world: &World) -> f32 {
        let left = self.health(world) + self.away.1;
        (left / self.strength.max(f32::MIN_POSITIVE)).clamp(0.0, 1.0)
    }

    fn bar(&self, world: &World) -> (String, f32) {
        const NAME: &str = "%raid.name";
        match self.phase {
            Phase::Gathering { left, of } => (NAME.into(), 1.0 - left as f32 / of.max(1) as f32),
            Phase::Fighting => {
                let name = match self.raiders.len() + self.away.0 {
                    few @ 0..=2 => format!("{NAME} - %raid.progress {few}"),
                    _ => NAME.into(),
                };
                (name, self.share(world))
            }
            Phase::Over { end, .. } => match end {
                End::Victory => (format!("{NAME} - %raid.victory"), 0.0),
                End::Defeat => (format!("{NAME} - %raid.defeat"), self.remains),
                End::Expired => ("%raid.expiry".into(), 0.0),
            },
        }
    }

    /// Send the players around the village the bar when it is due.
    fn show(&mut self, world: &mut World) {
        // Nobody is there, or it is not known whose raid it is.
        if self.village.is_none() && !self.is_over() {
            return;
        }
        if self.beat > 0 {
            self.beat -= 1;
            return;
        }
        self.beat = BEAT_TICKS - 1;
        let centre = self.bounds.centre();
        let mut players =
            world.query_filtered::<(Entity, &Position), (With<Player>, With<PlayerSession>)>();
        let viewers: Vec<Entity> = players
            .iter(world)
            .filter(|(_, eyes)| {
                let feet = eyes.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
                let block = feet.floor().as_ivec3();
                (block - centre).abs().cmple(BAR_REACH).all() || self.bounds.contains(block)
            })
            .map(|(player, _)| player)
            .collect();
        let (name, share) = self.bar(world);
        for viewer in viewers {
            send_raid_bar(world, viewer, &name, share);
        }
    }
}

fn villagers_of(world: &World, village: VillageId) -> Vec<Entity> {
    let village = world.resource::<Villages>().get(village);
    village.map_or_else(Vec::new, |village| village.villagers().to_vec())
}

/// The villagers of `village` hide.
fn hide(world: &mut World, village: VillageId) {
    let villagers = villagers_of(world, village);
    // Also those that were born or came since the raid began.
    keep(world, &villagers);
    alarm(world, &villagers);
}

fn health_of(world: &World, raider: Entity) -> f32 {
    world
        .get::<Health>(raider)
        .map_or(0.0, |health| health.current)
}

/// Where a wave can stand around `centre`: on the highest whole block of a
/// random column, in the dry and with room for a ravager.
fn wave_place(world: &mut World, centre: IVec3) -> Option<DVec3> {
    (0..COLUMNS).find_map(|_| {
        let random = &mut world.resource_mut::<EntityRandom>().0;
        let way = random.gen_range(0.0..std::f64::consts::TAU);
        let distance = random.gen_range(WAVE_DISTANCE);
        let aside = DVec3::new(way.cos(), 0.0, way.sin()) * distance;
        let top = centre + aside.round().as_ivec3() + IVec3::Y * WAVE_HEIGHT;
        standing(world, top, 2 * WAVE_HEIGHT + 1)
    })
}

/// A place beside `feet` for one raider that is not `taken`, or `feet` itself.
fn own_place(world: &mut World, feet: DVec3, taken: &mut Vec<DVec3>) -> DVec3 {
    let middle = feet.floor().as_ivec3();
    let place = (0..COLUMNS).find_map(|_| {
        let random = &mut world.resource_mut::<EntityRandom>().0;
        let mut aside = || random.gen_range(-WAVE_SPREAD..=WAVE_SPREAD);
        let top = middle + IVec3::new(aside(), WAVE_SPREAD, aside());
        standing(world, top, 2 * WAVE_SPREAD + 1).filter(|place| !taken.contains(place))
    });
    let place = place.unwrap_or(feet);
    taken.push(place);
    place
}

/// The feet of who stands on the highest block from `top` down, if it is dry
/// there and there is room.
fn standing(world: &World, top: IVec3, depth: i32) -> Option<DVec3> {
    let ground = highest_floor(world, top, depth)?;
    let feet = ground.as_dvec3() + DVec3::new(0.5, 1.0, 0.5);
    let half = ROOM.with_y(0.0) / 2.0;
    let room = Aabb::new(feet - half, feet + half + DVec3::Y * ROOM.y);
    let free = !collides_with_blocks(world, room) && living_liquid(world, room).is_none();
    free.then_some(feet)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn fixture(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    /// Raids on easy, normal and hard as BDS 1.26.51 had them, and how many waves.
    fn recorded() -> [(Value, usize); 3] {
        macro_rules! raid {
            ($name:literal) => {
                fixture(include_str!(concat!(
                    "../../../../../unastar-data/data/measured/technical/",
                    $name
                )))
            };
        }
        [
            (raid!("raid_easy.json"), 3),
            (raid!("raid_normal.json"), 5),
            (raid!("raid_hard.json"), 7),
        ]
    }

    /// Everybody who comes in `wave`, riders too.
    fn raiders_of(wave: &[(&str, &str, u32)]) -> BTreeMap<String, u32> {
        let mut out: BTreeMap<String, u32> = BTreeMap::new();
        for (kind, event, count) in wave {
            *out.entry((*kind).into()).or_default() += count;
            let rider = match *event {
                WITH_PILLAGER => PILLAGER,
                WITH_EVOKER => EVOKER,
                _ => continue,
            };
            *out.entry(rider.into()).or_default() += count;
        }
        out
    }

    /// The rows of one session of `case`, by tick.
    fn session(case: &Value, session: usize) -> Vec<&Value> {
        let mut rows: Vec<&Value> = case["rows"].as_array().unwrap().iter().collect();
        rows.extend(case["only"][session].as_array().unwrap());
        rows.sort_by_key(|row| row[0].as_u64());
        rows
    }

    fn feet(raider: &Value) -> DVec3 {
        let axis = |index: usize| raider[index].as_f64().unwrap();
        DVec3::new(axis(1), axis(2), axis(3))
    }

    /// Four that could not move stood 14 blocks from the bell from the first wave
    /// on. BDS counted them in during the fourth, and the fifth waited for their
    /// death: so our rule says at each look of the recording.
    #[test]
    fn who_comes_to_a_raid_joins_it_when_bds_counts_it() {
        let raid = fixture(include_str!(
            "../../../../../unastar-data/data/measured/technical/raid_join.json"
        ));
        for index in 0..2 {
            let rows = session(&raid["cases"]["join"], index);
            let ticks = |what: &str| -> Vec<u64> {
                let rows = rows.iter().filter(|row| row[1] == what);
                rows.map(|row| row[0].as_u64().unwrap()).collect()
            };
            let waves = ticks("wave");
            // The guests stand at x 14.5; who came with a wave is elsewhere.
            let guest = |raider: &&Value| {
                let place = feet(raider);
                (place.x - 14.6).abs() < 0.4 && place.z.abs() < 6.5
            };
            let mut since = None;
            let mut joined = None;
            for (wave, &start) in waves.iter().enumerate().take(4) {
                // Where the wave came and where it was at each look after.
                let came: Vec<DVec3> = rows
                    .iter()
                    .filter(|row| row[1] == "raider" && row[0] == start)
                    .map(|row| feet(&row[2]))
                    .collect();
                let mut looks = vec![(start, came)];
                for row in rows.iter().filter(|row| row[1] == "raiders at") {
                    let tick = row[0].as_u64().unwrap();
                    if tick > start && tick < start + 200 {
                        let raiders = row[2].as_array().unwrap().iter();
                        let own = raiders.filter(|raider| !guest(raider));
                        let own = own.map(feet).filter(|place| place.x < 70.0);
                        looks.push((tick, own.collect()));
                    }
                }
                for (tick, raiders) in looks {
                    // The one nearest to who came brings the others in.
                    let near = raiders.iter().any(|place| {
                        [-6.0, -3.0, 0.0, 3.0]
                            .iter()
                            .any(|z| place.distance(DVec3::new(14.5, 0.0, *z)) <= JOIN_REACH)
                    });
                    since = near.then(|| since.unwrap_or(tick));
                    if since.is_some_and(|since| tick - since >= JOIN_TICKS) {
                        joined.get_or_insert(wave + 1);
                    }
                }
                since = None;
            }
            assert_eq!(joined, Some(4), "session {index}");
            let died = rows
                .iter()
                .find(|row| row[1] == "event" && row[2] == "the guests die")
                .and_then(|row| row[0].as_u64())
                .unwrap();
            let quiet = u64::from(QUIET_TICKS + PAUSE_TICKS);
            assert!(waves[4].abs_diff(died + quiet) <= 2, "{waves:?}, {died}");
        }
    }

    /// A raid whose players were away for 1,200 ticks, and one over a restart of
    /// the server in its second wave: the same waves follow at the same pace.
    #[test]
    fn a_raid_goes_on_as_on_bds() {
        macro_rules! recording {
            ($name:literal) => {
                fixture(include_str!(concat!(
                    "../../../../../unastar-data/data/measured/technical/",
                    $name
                )))
            };
        }
        let (away, restart) = (
            recording!("raid_away.json"),
            recording!("raid_restart.json"),
        );
        let pause = u64::from(QUIET_TICKS + PAUSE_TICKS);
        for (case, first) in [
            (&away["cases"]["away"], 0),
            // The rest of the second wave and those after it.
            (&restart["cases"]["restart@2"], 1),
        ] {
            for index in 0..2 {
                let rows = session(case, index);
                let mut came = Vec::new();
                let mut fell = Vec::new();
                for row in rows.iter().filter(|row| row[1] == "raiders") {
                    let (tick, count) = (row[0].as_u64().unwrap(), row[2].as_u64().unwrap());
                    if rows.iter().any(|wave| wave[1] == "wave" && wave[0] == tick) {
                        came.push((tick, count));
                    } else if count == 0 && !came.is_empty() {
                        fell.push(tick);
                    }
                }
                let ours: Vec<u64> = WAVES[first..5]
                    .iter()
                    .map(|wave| raiders_of(wave).values().sum::<u32>().into())
                    .collect();
                let theirs: Vec<u64> = came.iter().map(|wave| wave.1).collect();
                assert_eq!(theirs, ours);
                for (fell, came) in fell.iter().zip(&came[1..]) {
                    assert!((came.0 - fell).abs_diff(pause) <= 1, "{fell}, {came:?}");
                }
            }
        }
    }

    /// Who comes in each wave of a raid on easy, normal and hard, and how long
    /// after the raid began and after the last raider fell (two sessions each).
    #[test]
    fn waves_come_as_on_bds() {
        for (fixture, waves) in recorded() {
            compare(&fixture, waves);
        }
    }

    fn compare(fixture: &Value, waves: usize) {
        let case = &fixture["cases"]["plain"];
        for session in 0..2 {
            let mut rows: Vec<&Value> = case["rows"].as_array().unwrap().iter().collect();
            rows.extend(case["only"][session].as_array().unwrap());
            rows.sort_by_key(|row| row[0].as_u64());
            // The first look at a wave that came within the last 100 ticks.
            let mut came: Vec<(u64, u64)> = Vec::new();
            let mut looks: Vec<BTreeMap<String, u32>> = Vec::new();
            // When each wave's last raider was gone.
            let mut fell: Vec<u64> = Vec::new();
            for row in rows {
                let tick = row[0].as_u64().unwrap();
                match row[1].as_str().unwrap() {
                    "wave" => came.push((tick, row[2].as_u64().unwrap())),
                    "raiders" if row[2] == 0 && tick > 0 => fell.push(tick),
                    "raiders at" if came.len() == looks.len() + 1 => {
                        let mut kinds = BTreeMap::new();
                        for raider in row[2].as_array().unwrap() {
                            let kind = format!("minecraft:{}", raider[0].as_str().unwrap());
                            *kinds.entry(kind).or_default() += 1;
                        }
                        looks.push(kinds);
                    }
                    _ => {}
                }
            }
            assert_eq!(
                came.iter().map(|wave| wave.1 as usize).collect::<Vec<_>>(),
                (1..=waves).collect::<Vec<_>>()
            );
            for (wave, bds) in WAVES.iter().zip(looks) {
                assert_eq!(raiders_of(wave), bds, "session {session}");
            }
            // Bad Omen came at 300, Raid Omen ran for 600 more.
            let first = came[0].0 - 902;
            assert!(first.abs_diff(u64::from(GATHERING_TICKS)) <= 1, "{first}");
            // Every later wave, after the last raider before it fell.
            assert_eq!(fell.len(), waves);
            for (fell, came) in fell.iter().zip(&came[1..]) {
                let pause = came.0 - fell;
                let ours = u64::from(QUIET_TICKS + PAUSE_TICKS);
                assert!(pause.abs_diff(ours) <= 1, "{pause}");
            }
            // The scene of the packets begins with Bad Omen, 300 ticks later.
            let packets = &fixture["cases"]["raid: plain"];
            let mut packets: Vec<&Value> = (packets["rows"].as_array().unwrap().iter())
                .chain(packets["only"][session].as_array().unwrap())
                .collect();
            packets.sort_by_key(|row| row[0].as_u64());
            let at = |what: &str| -> Vec<u64> {
                let rows = packets.iter().filter(|row| row[1] == what);
                rows.map(|row| row[0].as_u64().unwrap()).collect()
            };
            let won = at("effect village_hero")[0] + 300 - fell[waves - 1];
            assert!(won.abs_diff(u64::from(QUIET_TICKS)) <= 1, "{won}");
            // The bell, but for the pauses while a wave fights.
            let rings = at("sound block.bell.hit");
            let gaps: Vec<u64> = rings.windows(2).map(|pair| pair[1] - pair[0]).collect();
            let gaps = gaps.into_iter().filter(|gap| *gap < 200);
            assert!(gaps.clone().count() >= 3 * waves);
            for gap in gaps {
                assert!(TOLL_TICKS.contains(&(gap as u32)), "{gap}");
            }
        }
    }
}
