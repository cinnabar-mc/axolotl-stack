//! Trial spawners: a wave of mobs for the players near one, then a reward for each
//! of them, then half an hour of rest.
//!
//! - One that holds a mob waits for players in survival or adventure within
//!   [`WAKES`] blocks. It remembers who came, also who comes during the fight.
//! - It brings [`MOBS`] mobs, two more for each further player, [`AT_ONCE`] at a time,
//!   one more for each further player, a mob every [`BETWEEN_MOBS`] ticks.
//! - Once all came and none is left, its shutter opens and it throws out one reward
//!   for each player it remembers: a key or provisions, of the tables of the vanilla
//!   pack, those of an ominous one if it is.
//! - It then rests for [`REST`] ticks.
//!
//! The states and the tables are the game's own data. Everything else, the order of
//! the states included, follows public reference (minecraft.wiki "Trial Spawner",
//! Java Edition's numbers): nothing of it is measured on BDS 1.26.51. An omen that
//! turns one ominous is missing.
//!
//! What a spawner is at stays in its block actor, under names of ours: a restart in
//! the middle goes on. A mob whose chunk is away counts as gone.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::{NBTTag, tag};

use crate::ecs::TickCounter;
use crate::entity::components::{GameMode, Player, Position};
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::persistence::{MobUniqueId, unique_id};
use crate::entity::mob::state::Dead;
use crate::entity::spawning::spawner::bring_one;
use crate::entity::systems::BlockSource;
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::block_actors::{self, int, string};
use crate::server::game::block_drops::pop_resource;
use crate::server::game::blocks::write_block;
use crate::server::game::containers;
use crate::server::game::scheduled::{is_scheduled, schedule};
use crate::world::rules::Difficulty;
use crate::world::scoreboard::PlayerUniqueId;

const STATE: &str = "trial_spawner_state";
const INACTIVE: i32 = 0;
const WAITING: i32 = 1;
const ACTIVE: i32 = 2;
const WON: i32 = 3;
const EJECTING: i32 = 4;
const RESTING: i32 = 5;

/// Ticks between two looks of one that waits or rests, and of one at work.
const LOOK: u64 = 20;
const WORK: u64 = 5;
const WAKES: f64 = 14.0;
/// A mob farther away than this is no longer its own.
const LOSES: f64 = 47.0;
const MOBS: i32 = 6;
const AT_ONCE: usize = 2;
const BETWEEN_MOBS: i64 = 40;
/// How far from it, across, mobs come.
const RANGE: i32 = 4;
const OPENS: i64 = 40;
const BETWEEN_REWARDS: i64 = 30;
const REST: i64 = 36_000;
/// Players it remembers (ours; it bounds the mobs too).
const MOST_PLAYERS: usize = 16;

const MOB: &str = "EntityIdentifier";
const PLAYERS: &str = "registered_players";
const ALIVE: &str = "current_mobs";
const CAME: &str = "total_mobs_spawned";
const NEXT: &str = "next_step_at";
const RESTED: &str = "cooldown_ends_at";

/// Tables of rewards with their weights: an ordinary spawner's and an ominous one's.
const REWARDS: [[(&str, u32); 2]; 2] = [
    [
        ("loot_tables/spawners/trial_chamber/key.json", 1),
        ("loot_tables/spawners/trial_chamber/consumables.json", 1),
    ],
    [
        ("loot_tables/spawners/ominous/trial_chamber/key.json", 3),
        (
            "loot_tables/spawners/ominous/trial_chamber/consumables.json",
            7,
        ),
    ],
];

/// What a spawner is at.
#[derive(Debug, Default)]
struct Trial {
    mob: Option<ActorType>,
    /// The unique ids of the players it remembers and of its mobs.
    players: Vec<i64>,
    alive: Vec<i64>,
    came: i32,
    next: i64,
    rested: i64,
}

fn longs(actor: &tag::Compound, key: &str) -> Vec<i64> {
    let Some(NBTTag::List(ids)) = actor.0.get(key) else {
        return Vec::new();
    };
    let ids = ids.0.iter().filter_map(|id| match id {
        NBTTag::Long(id) => Some(id.0),
        _ => None,
    });
    ids.collect()
}

fn long(actor: &tag::Compound, key: &str) -> i64 {
    match actor.0.get(key) {
        Some(NBTTag::Long(value)) => value.0,
        _ => 0,
    }
}

fn read(world: &World, pos: IVec3) -> tag::Compound {
    block_actors::read(world, pos)
        .unwrap_or_else(|| tag::Compound(block_actors::header("TrialSpawner", pos)))
}

impl Trial {
    fn of(actor: &tag::Compound) -> Self {
        let mut players = longs(actor, PLAYERS);
        players.truncate(MOST_PLAYERS);
        let mut alive = longs(actor, ALIVE);
        alive.truncate(AT_ONCE + MOST_PLAYERS);
        Self {
            mob: match actor.0.get(MOB) {
                Some(NBTTag::String(mob)) => ActorType::from_name(&mob.0),
                _ => None,
            },
            players,
            alive,
            came: match actor.0.get(CAME) {
                Some(NBTTag::Int(came)) => came.0.max(0),
                _ => 0,
            },
            next: long(actor, NEXT),
            rested: long(actor, RESTED),
        }
    }

    fn keep(&self, world: &mut World, pos: IVec3, mut actor: tag::Compound) {
        let list = |ids: &[i64]| {
            let ids = ids.iter().map(|id| NBTTag::Long(tag::Long(*id)));
            NBTTag::List(tag::List(ids.collect()))
        };
        for (key, value) in [
            (PLAYERS, list(&self.players)),
            (ALIVE, list(&self.alive)),
            (CAME, int(self.came)),
            (NEXT, NBTTag::Long(tag::Long(self.next))),
            (RESTED, NBTTag::Long(tag::Long(self.rested))),
        ] {
            actor.0.insert(key.into(), value);
        }
        block_actors::write(world, pos, actor);
    }

    /// The players besides the first.
    fn more(&self) -> usize {
        self.players.len().saturating_sub(1)
    }
}

/// The block at `pos` changed: a trial spawner there that waits for no look takes one.
pub(super) fn changed(world: &mut World, pos: IVec3) {
    let there = world
        .block_at(pos)
        .is_some_and(|state| world.registry().is(state, BlockId::TRIAL_SPAWNER));
    if there && !is_scheduled(world, pos) {
        schedule(world, pos, 1);
    }
}

/// The trial spawner at `pos` holds `mob` from now on. Its rest and who it remembers
/// stay: an egg wins no second reward.
pub(crate) fn hold(world: &mut World, pos: IVec3, mob: &str) {
    let mut actor = read(world, pos);
    actor.0.insert(MOB.into(), string(mob));
    if let Some(stored) = block_actors::write(world, pos, actor) {
        let packet = block_actors::data_packet(pos, &stored);
        block_actors::broadcast(world, pos, &packet, None);
    }
}

/// The look due at `pos`, where `state` of `entry` stands. Whether it is a trial
/// spawner.
pub(super) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    if entry.block_id() != BlockId::TRIAL_SPAWNER {
        return false;
    }
    let Some(StateValue::Int(at)) = entry.state_value(state, STATE) else {
        return true;
    };
    if !is_scheduled(world, pos) {
        let working = matches!(at, ACTIVE | WON | EJECTING);
        schedule(world, pos, if working { WORK } else { LOOK });
    }
    let actor = read(world, pos);
    let mut trial = Trial::of(&actor);
    let now = world
        .get_resource::<TickCounter>()
        .map_or(0, |ticks| i64::try_from(ticks.current).unwrap_or(i64::MAX));
    let ominous = entry.state_value(state, "ominous") == Some(StateValue::Byte(1));
    let next = match at {
        INACTIVE => trial.mob.map(|_| WAITING),
        WAITING if trial.mob.is_none() => Some(INACTIVE),
        WAITING => {
            trial.players = near(world, pos);
            trial.players.truncate(MOST_PLAYERS);
            let peaceful = world.get_resource::<Difficulty>() == Some(&Difficulty::Peaceful);
            (!trial.players.is_empty() && !peaceful).then(|| {
                (trial.alive, trial.came, trial.next) = (Vec::new(), 0, now);
                sound(world, pos, "trial_spawner.detect_player");
                ACTIVE
            })
        }
        ACTIVE => trial.fight(world, pos, now).then_some(WON),
        WON => (now >= trial.next).then(|| {
            sound(world, pos, "trial_spawner.open_shutter");
            trial.next = now;
            EJECTING
        }),
        EJECTING if now < trial.next => None,
        EJECTING => {
            if trial.players.pop().is_some() {
                reward(world, pos, ominous);
                trial.next = now + BETWEEN_REWARDS;
                None
            } else {
                sound(world, pos, "trial_spawner.close_shutter");
                Some(RESTING)
            }
        }
        // It never rests longer than it does at most, whatever its actor says.
        RESTING => (now >= trial.rested || trial.rested > now + REST).then_some(WAITING),
        _ => None,
    };
    let idle = next.is_none() && matches!(at, INACTIVE | WAITING | RESTING);
    if !idle {
        trial.keep(world, pos, actor);
    }
    if let Some(next) = next
        && let Some(next) = entry.with_state_value(state, STATE, StateValue::Int(next))
    {
        write_block(world, pos, next, false);
    }
    true
}

impl Trial {
    /// A look during the fight; whether it is won.
    fn fight(&mut self, world: &mut World, pos: IVec3, now: i64) -> bool {
        for player in near(world, pos) {
            if self.players.len() < MOST_PLAYERS && !self.players.contains(&player) {
                self.players.push(player);
            }
        }
        let middle = pos.as_dvec3() + 0.5;
        let mut mobs = world.query_filtered::<(&MobUniqueId, &Position), Without<Dead>>();
        let here: Vec<i64> = mobs
            .iter(world)
            .filter(|(id, at)| {
                self.alive.contains(&id.0) && at.0.distance_squared(middle) <= LOSES * LOSES
            })
            .map(|(id, _)| id.0)
            .collect();
        self.alive = here;
        let more = self.more();
        let all = MOBS + 2 * more as i32;
        if self.came >= all {
            if self.alive.is_empty() {
                (self.next, self.rested) = (now + OPENS, now + REST);
                return true;
            }
            return false;
        }
        if self.alive.len() < AT_ONCE + more
            && now >= self.next
            && let Some(mob) = self.mob.and_then(|mob| bring_one(world, mob, pos, RANGE))
        {
            self.alive.push(unique_id(world, mob));
            self.came += 1;
            self.next = now + BETWEEN_MOBS;
            sound(world, pos, "trial_spawner.spawn_mob");
        }
        false
    }
}

/// The unique ids of the players near enough to `pos` who fight.
fn near(world: &mut World, pos: IVec3) -> Vec<i64> {
    let middle = pos.as_dvec3() + 0.5;
    let mut players = world.query_filtered::<
        (&Position, &GameMode, &PlayerUniqueId),
        (With<Player>, Without<crate::entity::player_life::Dead>),
    >();
    players
        .iter(world)
        .filter(|(at, mode, _)| {
            let feet = at.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
            matches!(mode, GameMode::Survival | GameMode::Adventure)
                && feet.distance_squared(middle) <= WAKES * WAKES
        })
        .map(|(.., id)| id.0)
        .collect()
}

/// Throw out what one player gets.
fn reward(world: &mut World, pos: IVec3, ominous: bool) {
    let tables = REWARDS[usize::from(ominous)];
    let all: u32 = tables.iter().map(|(_, weight)| weight).sum();
    let mut drawn = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(0..all);
    let table = tables.iter().find(|(_, weight)| {
        let here = drawn < *weight;
        drawn = drawn.saturating_sub(*weight);
        here
    });
    let Some((table, _)) = table else {
        return;
    };
    let seed = containers::loot_seed(world, 0);
    for stack in containers::rolled_loot(world, table, seed, pos) {
        pop_resource(world, pos + IVec3::Y, stack);
    }
    sound(world, pos, "trial_spawner.eject_item");
}

fn sound(world: &World, pos: IVec3, name: &str) {
    play_level_sound(world, None, pos.as_dvec3() + 0.5, name, -1);
}
