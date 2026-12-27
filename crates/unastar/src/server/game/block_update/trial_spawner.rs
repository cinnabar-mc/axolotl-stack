//! Trial spawners: a wave of mobs for the players near one, then a reward for each
//! of them, then half an hour of rest.
//!
//! - One that holds a mob waits for players in survival or adventure within
//!   [`WAKES`] blocks. It remembers who came, also who comes during the fight.
//! - It brings [`MOBS`] mobs, two more for each further player, [`AT_ONCE`] at a time,
//!   one more for each further player: the first [`FIRST_MOB`] ticks after it woke, then
//!   one every [`BETWEEN_MOBS`] ticks at most.
//! - Once all came and none is left, its shutter opens and it throws out one reward
//!   for each player it remembers: a key or provisions, of the tables its actor names
//!   (`normal_config`, `ominous_config`), which for a placed one are the same.
//! - It then rests for [`REST`] ticks.
//! - A player with Trial Omen near one that waits, fights or rests makes it ominous,
//!   and Bad Omen turns into Trial Omen there ([`TRIAL_OMEN`]). The fight begins anew:
//!   the mobs of the old one vanish, and a rest ends at once. Its next rest over, it is
//!   an ordinary one again.
//! - During an ominous fight an item hangs up over a mob or a player every
//!   [`BETWEEN_ITEMS`] ticks of the world, for all spawners at once, and comes down on it
//!   (`entity::projectile::ominous`).
//! - The zombies and skeletons of an ominous one of a chamber wear and wield what the
//!   pack's tables of the trial chambers give ([`arm`]). A placed one arms nobody. Both
//!   have an `ominous_config`; only a chamber's says what its mobs carry ([`arms_mobs`]).
//! - The clients show the mob in the cage and what happens to it: `spawn_data` in the
//!   actor and the `LevelEvent`s [`DETECTED`] to [`BECAME_OMINOUS`].
//!
//! Measured on BDS 1.26.71 with one and two players (`docs/research/
//! trial-mobs-bds-1.26.71.md`): all of the above but the arms, how an omen ends a rest,
//! how far a mob may go and [`DETECTED_BY_OMINOUS`], which follow public reference
//! (minecraft.wiki "Trial Spawner"). The length of the rest is what BDS saves.
//!
//! What a spawner is at stays in its block actor, in a compound of our own
//! ([`OURS`]): a restart in the middle goes on. How BDS keeps its own was never
//! recorded, so one without a mob of ours, as in a world BDS saved, stays exactly as it
//! is, state and record.
//!
//! A mob that is not to be seen counts as gone only once every chunk it may be in
//! is here with its actors ([`surroundings_are_here`]): nobody wins by leaving and
//! coming back.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::{NBTTag, tag};

use crate::ecs::TickCounter;
use crate::entity::components::{
    ActiveEffect, EffectType, Effects, GameMode, PhysicsBody, Player, Position, Velocity,
};
use crate::entity::effects;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::sensing::{Sight, first_hit};
use crate::entity::mob::components::EquipmentConfig;
use crate::entity::mob::constants::MOB_EYE_HEIGHT_RATIO;
use crate::entity::mob::gear::GearSlot;
use crate::entity::mob::gear::drops::drop_equipment;
use crate::entity::mob::gear::spawn::equip_from_table;
use crate::entity::mob::leash;
use crate::entity::mob::net::sound::{level_event, play_level_sound};
use crate::entity::mob::persistence::{MobUniqueId, unique_id};
use crate::entity::mob::raid::omen::hear_omen;
use crate::entity::mob::state::Dead;
use crate::entity::projectile::{gaussian, ominous};
use crate::entity::riding;
use crate::entity::spawning::spawner::bring_one;
use crate::entity::systems::BlockSource;
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT, spawn_item_drop};
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::block_actors::{self, int, string};
use crate::server::game::blocks::write_block;
use crate::server::game::containers;
use crate::server::game::placement::placed_boxes;
use crate::server::game::scheduled::{is_scheduled, schedule};
use crate::server::game::types::block_network_ids;
use crate::world::block_entity::BlockEntity;
use crate::world::ecs::{
    ChunkManager, ColumnRequest, PendingActorRestore, request_column, world_to_chunk_coords,
};
use crate::world::rules::Difficulty;
use crate::world::scoreboard::PlayerUniqueId;

const STATE: &str = "trial_spawner_state";
const OMINOUS: &str = "ominous";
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
const FIRST_MOB: i64 = 40;
const BETWEEN_MOBS: i64 = 20;
/// How far from it, across, mobs come.
const RANGE: i32 = 4;
const OPENS: i64 = 40;
const FIRST_REWARD: i64 = 20;
const BETWEEN_REWARDS: i64 = 30;
const REST: i64 = 36_000;
const BETWEEN_ITEMS: i64 = 160;
/// How far over the eyes an item hangs at least, and how much farther at most.
const HANGS: (f64, i32) = (2.0, 3);
/// From where that counts on a player.
const PLAYER_HANG_HEIGHT: f64 = 1.52;
/// Where a reward comes out: over the corner of the block.
const TOP: DVec3 = DVec3::new(0.5, 0.875, 0.5);
/// How fast: up, and the spread on every axis (8 rewards; its shape is ours).
const EJECTS: (f64, f64) = (0.19, 0.045);
/// How long Trial Omen lasts for each level of the Bad Omen it comes from.
const TRIAL_OMEN: u32 = 18_000;
/// What the mobs of an ominous one carry.
const MELEE: &str = "equipment/trial_chamber_melee";
const RANGED: &str = "equipment/trial_chamber_ranged";

/// `LevelEvent`s: players were seen, a mob came, a reward came out, players were seen by
/// an ominous one, one became ominous.
const DETECTED: i32 = 3611;
const SPAWNED: i32 = 3612;
const EJECTED: i32 = 3613;
const DETECTED_BY_OMINOUS: i32 = 3615;
const BECAME_OMINOUS: i32 = 3616;

/// Players it remembers (ours; it bounds the mobs too).
const MOST_PLAYERS: usize = 16;

/// The compound that has all of the following.
const OURS: &str = "unastar:trial";
const MOB: &str = "mob";
const PLAYERS: &str = "registered_players";
const ALIVE: &str = "current_mobs";
const CAME: &str = "total_mobs_spawned";
const NEXT: &str = "next_step_at";
const RESTED: &str = "cooldown_ends_at";

const ITEMS: &str = "loot_tables/spawners/trial_chamber/items_to_drop_when_ominous.json";

/// The rewards of one whose actor names none, with their weights, ominous or not.
const REWARDS: [(&str, u32); 2] = [
    ("loot_tables/spawners/trial_chamber/key.json", 1),
    ("loot_tables/spawners/trial_chamber/consumables.json", 1),
];
/// Rewards one config may name.
const MOST_REWARDS: usize = 16;

/// The settings `actor` names for an ordinary fight or an ominous one.
fn config(actor: &tag::Compound, ominous: bool) -> Option<&tag::Compound> {
    let key = if ominous {
        "ominous_config"
    } else {
        "normal_config"
    };
    match actor.0.get(key) {
        Some(NBTTag::Compound(config)) => Some(config),
        _ => None,
    }
}

/// The tables a reward is drawn from, with their weights.
fn rewards(actor: &tag::Compound, ominous: bool) -> Vec<(String, u32)> {
    let named = config(actor, ominous).and_then(|config| config.0.get("loot_tables_to_eject"));
    let named = match named {
        Some(NBTTag::List(tables)) => tables.0.iter().take(MOST_REWARDS),
        _ => [].iter().take(0),
    };
    let named: Vec<_> = named
        .filter_map(|table| {
            let NBTTag::Compound(table) = table else {
                return None;
            };
            match (table.0.get("data"), table.0.get("weight")) {
                (Some(NBTTag::String(table)), Some(NBTTag::Int(weight))) => {
                    Some((table.0.clone(), weight.0.clamp(0, 1 << 16) as u32))
                }
                _ => None,
            }
        })
        .collect();
    if named.iter().any(|(_, weight)| *weight > 0) {
        return named;
    }
    REWARDS
        .map(|(table, weight)| (table.to_owned(), weight))
        .into()
}

/// Whether the mobs of an ominous fight at the spawner of `actor` are armed: its
/// `ominous_config` lists mobs with `equipment`, or is only the name of a chamber's
/// settings. Those are the two forms the structures of the trial chambers of BDS 1.26.51
/// have; what BDS makes of them was not recorded. A placed one has settings, saved by BDS
/// 1.26.71, that list no mobs.
fn arms_mobs(actor: &tag::Compound) -> bool {
    let mobs = match actor.0.get("ominous_config") {
        Some(NBTTag::String(_)) => return true,
        Some(NBTTag::Compound(config)) => config.0.get("spawn_potentials"),
        _ => None,
    };
    let Some(NBTTag::List(mobs)) = mobs else {
        return false;
    };
    mobs.0.iter().any(|mob| {
        matches!(mob, NBTTag::Compound(mob)
            if matches!(mob.0.get("data"), Some(NBTTag::Compound(data))
                if data.0.contains_key("equipment")))
    })
}

/// What a spawner is at.
#[derive(Debug, Default)]
struct Trial {
    mob: Option<ActorType>,
    /// The unique ids of the players it remembers and of its mobs.
    players: Vec<i64>,
    alive: Vec<i64>,
    came: i32,
    next: i64,
    /// When its rest is over.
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
    /// What we keep in `actor`; nothing, and no mob, for a spawner that is not ours.
    fn of(actor: &tag::Compound) -> Self {
        let Some(NBTTag::Compound(actor)) = actor.0.get(OURS) else {
            return Self::default();
        };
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
        let mut ours = tag::Compound::default();
        for (key, value) in [
            (PLAYERS, list(&self.players)),
            (ALIVE, list(&self.alive)),
            (CAME, int(self.came)),
            (NEXT, NBTTag::Long(tag::Long(self.next))),
            (RESTED, NBTTag::Long(tag::Long(self.rested))),
        ] {
            ours.0.insert(key.into(), value);
        }
        if let Some(mob) = self.mob {
            ours.0.insert(MOB.into(), string(mob.name()));
        }
        actor.0.insert(OURS.into(), NBTTag::Compound(ours));
        block_actors::write(world, pos, actor);
    }

    /// Ticks until it looks again: at work it does not miss the tick something is due.
    fn waits(&self, now: i64, working: bool) -> u64 {
        if !working {
            return LOOK;
        }
        let due = [
            // It may be any number: it was read from the actor.
            self.next.saturating_sub(now),
            BETWEEN_ITEMS - now.rem_euclid(BETWEEN_ITEMS),
        ];
        let next = due.into_iter().filter(|&ticks| ticks > 0).min();
        next.map_or(WORK, |ticks| WORK.min(ticks as u64))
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
    let mut trial = Trial::of(&actor);
    trial.mob = ActorType::from_name(mob);
    // The client shows the mob in the cage by this.
    let mut shown = tag::Compound::default();
    shown.0.insert("TypeId".into(), string(mob));
    shown.0.insert("Weight".into(), int(1));
    actor.0.insert("spawn_data".into(), NBTTag::Compound(shown));
    trial.keep(world, pos, actor);
    if let Some(Ok(stored)) = block_actors::read(world, pos).map(BlockEntity::from_bedrock_compound)
    {
        block_actors::broadcast(world, pos, &block_actors::data_packet(pos, &stored), None);
    }
    changed(world, pos);
}

/// The mob the trial spawner at `pos` holds.
#[cfg(test)]
pub(crate) fn held(world: &World, pos: IVec3) -> Option<ActorType> {
    Trial::of(&read(world, pos)).mob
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
    let actor = read(world, pos);
    let mut trial = Trial::of(&actor);
    if trial.mob.is_none() {
        // Empty, or of BDS: it is not ours to change. An egg starts the looks again.
        return true;
    }
    let now = world
        .get_resource::<TickCounter>()
        .map_or(0, |ticks| i64::try_from(ticks.current).unwrap_or(i64::MAX));
    let mut ominous = entry.state_value(state, OMINOUS) == Some(StateValue::Byte(1));
    let peaceful = world.get_resource::<Difficulty>() == Some(&Difficulty::Peaceful);
    if !ominous
        && !peaceful
        && matches!(at, WAITING | ACTIVE | RESTING)
        && let Some((player, bad)) = omen_near(world, pos)
        && trial.mobs_are_here(world, pos)
    {
        if bad {
            turn_omen(world, player);
        }
        trial.begin_ominous(world, pos, now);
        // At work from now on: an item may be due before the next look of one that waits.
        look_again(world, pos, trial.waits(now, true));
        trial.keep(world, pos, actor);
        write_states(world, pos, entry, state, ACTIVE, true);
        return true;
    }
    let next = match at {
        INACTIVE => Some(WAITING),
        WAITING => {
            trial.players = near(world, pos).into_iter().map(|(_, id)| id).collect();
            trial.players.truncate(MOST_PLAYERS);
            (!trial.players.is_empty() && !peaceful).then(|| {
                (trial.alive, trial.came, trial.next) = (Vec::new(), 0, now + FIRST_MOB);
                let seen = if ominous {
                    DETECTED_BY_OMINOUS
                } else {
                    DETECTED
                };
                let count = trial.players.len() as i32;
                level_event(world, pos.as_dvec3(), seen, count);
                ACTIVE
            })
        }
        ACTIVE => {
            if ominous {
                trial.hang_item(world, pos, now);
            }
            let arms = ominous && arms_mobs(&actor);
            trial.fight(world, pos, now, (ominous, arms)).then_some(WON)
        }
        WON => (now >= trial.next).then(|| {
            sound(world, pos, "trial_spawner.open_shutter");
            trial.next = now + FIRST_REWARD;
            EJECTING
        }),
        EJECTING if now < trial.next => None,
        EJECTING => {
            if trial.players.pop().is_some() {
                reward(world, pos, &rewards(&actor, ominous));
                trial.next = now + BETWEEN_REWARDS;
                None
            } else {
                sound(world, pos, "trial_spawner.close_shutter");
                Some(RESTING)
            }
        }
        // It never rests longer than it does at most, whatever its actor says.
        RESTING => (now >= trial.rested || trial.rested > now + REST).then(|| {
            ominous = false;
            WAITING
        }),
        _ => None,
    };
    // Before its state is written, which would have it look at once.
    let working = matches!(next.unwrap_or(at), ACTIVE | WON | EJECTING);
    look_again(world, pos, trial.waits(now, working));
    let idle = next.is_none() && matches!(at, WAITING | RESTING);
    if !idle {
        trial.keep(world, pos, actor);
    }
    if let Some(next) = next {
        write_states(world, pos, entry, state, next, ominous);
    }
    true
}

/// The next look of the spawner at `pos`, unless one is due anyway.
fn look_again(world: &mut World, pos: IVec3, ticks: u64) {
    if !is_scheduled(world, pos) {
        schedule(world, pos, ticks);
    }
}

fn write_states(
    world: &mut World,
    pos: IVec3,
    entry: &BlockEntry,
    state: u32,
    at: i32,
    ominous: bool,
) {
    let next = entry
        .with_state_value(state, STATE, StateValue::Int(at))
        .and_then(|next| {
            entry.with_state_value(next, OMINOUS, StateValue::Byte(u8::from(ominous)))
        });
    if let Some(next) = next {
        write_block(world, pos, next, false);
    }
}

/// A player near `pos` whose omen makes the spawner there ominous, and whether that is
/// Bad Omen, which turns first. Who has Trial Omen goes before.
fn omen_near(world: &mut World, pos: IVec3) -> Option<(Entity, bool)> {
    let bad = EffectType::from_name("bad_omen")?;
    let omen = EffectType::from_name("trial_omen")?;
    let near = near(world, pos);
    let who = |effect| {
        near.iter().map(|(player, _)| *player).find(|&player| {
            world
                .get::<Effects>(player)
                .is_some_and(|effects| effects.has(effect))
        })
    };
    who(omen)
        .map(|player| (player, false))
        .or_else(|| who(bad).map(|player| (player, true)))
}

/// `player`'s Bad Omen turns into Trial Omen.
fn turn_omen(world: &mut World, player: Entity) {
    let (Some(bad), Some(omen)) = (
        EffectType::from_name("bad_omen"),
        EffectType::from_name("trial_omen"),
    ) else {
        return;
    };
    let level = effects::take(world, player, bad).map_or(0, |bad| u32::from(bad.level));
    let ticks = TRIAL_OMEN.saturating_mul(level + 1);
    if effects::give(world, player, omen, ActiveEffect::new(0, ticks)).is_some() {
        effects::show_on_screen(world, player, omen);
    }
    hear_omen(world, player, "apply_effect.trial_omen");
}

impl Trial {
    /// The fight begins anew, against an ominous spawner: its mobs vanish, and who is near
    /// is remembered beside who was.
    fn begin_ominous(&mut self, world: &mut World, pos: IVec3, now: i64) {
        let mut mobs = world.query_filtered::<(Entity, &MobUniqueId), Without<Dead>>();
        let old: Vec<Entity> = mobs
            .iter(world)
            .filter(|(_, id)| self.alive.contains(&id.0))
            .map(|(mob, _)| mob)
            .collect();
        for mob in old {
            // What a player gave or lost to it stays behind: a lead, things it took up.
            drop_equipment(world, mob, false);
            leash::release(world, mob, None);
            riding::let_off(world, mob);
            world.despawn(mob);
        }
        self.alive.clear();
        self.came = 0;
        self.next = now + BETWEEN_MOBS;
        self.remember(near(world, pos));
        level_event(world, pos.as_dvec3(), BECAME_OMINOUS, 0);
    }

    /// Whether all its mobs are to be seen, or none that is not can be in a chunk that
    /// is not loaded yet: such a one would come back as nobody's.
    fn mobs_are_here(&self, world: &mut World, pos: IVec3) -> bool {
        let mut mobs = world.query_filtered::<&MobUniqueId, Without<Dead>>();
        let here = mobs.iter(world).filter(|id| self.alive.contains(&id.0));
        here.count() >= self.alive.len() || surroundings_are_here(world, pos)
    }

    /// An ominous fight: when it is time, one of the items of the place hangs up over
    /// a mob or a player that fights.
    fn hang_item(&self, world: &mut World, pos: IVec3, now: i64) {
        if now.rem_euclid(BETWEEN_ITEMS) != 0 {
            return;
        }
        let players: Vec<Entity> = near(world, pos)
            .into_iter()
            .map(|(player, _)| player)
            .collect();
        let mut alive = world.query_filtered::<(Entity, &MobUniqueId), Without<Dead>>();
        let mobs: Vec<Entity> = alive
            .iter(world)
            .filter(|(_, id)| self.alive.contains(&id.0))
            .map(|(mob, _)| mob)
            .collect();
        let items = containers::rolled_loot(world, ITEMS, place_seed(pos), pos);
        let all: u32 = items.iter().map(|item| u32::from(item.count)).sum();
        let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
        let over = if rng.r#gen() { &mobs } else { &players };
        if over.is_empty() || all == 0 {
            return;
        }
        let target = over[rng.gen_range(0..over.len())];
        let height = HANGS.0 + f64::from(rng.gen_range(0..=HANGS.1));
        let mut drawn = rng.gen_range(0..all);
        let item = items.iter().find(|item| {
            let here = drawn < u32::from(item.count);
            drawn = drawn.saturating_sub(u32::from(item.count));
            here
        });
        if let Some(item) = item
            && let Some(at) = place_over(world, target, height)
            && ominous::hang(world, at, item)
        {
            level_event(world, pos.as_dvec3(), SPAWNED, 1);
        }
    }

    fn remember(&mut self, near: Vec<(Entity, i64)>) {
        for (_, player) in near {
            if self.players.len() < MOST_PLAYERS && !self.players.contains(&player) {
                self.players.push(player);
            }
        }
    }

    /// A look during the fight; whether it is won.
    fn fight(
        &mut self,
        world: &mut World,
        pos: IVec3,
        now: i64,
        (ominous, arms): (bool, bool),
    ) -> bool {
        self.remember(near(world, pos));
        let middle = pos.as_dvec3() + 0.5;
        let mut mobs = world.query_filtered::<(&MobUniqueId, &Position), Without<Dead>>();
        let here: Vec<i64> = mobs
            .iter(world)
            .filter(|(id, at)| {
                self.alive.contains(&id.0) && at.0.distance_squared(middle) <= LOSES * LOSES
            })
            .map(|(id, _)| id.0)
            .collect();
        if here.len() < self.alive.len() && !surroundings_are_here(world, pos) {
            return false;
        }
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
            if arms {
                arm(world, mob);
            }
            self.alive.push(unique_id(world, mob));
            self.came += 1;
            self.next = now + BETWEEN_MOBS;
            let feet = world.get::<Position>(mob).map(|at| at.0);
            for at in [feet, Some(pos.as_dvec3())].into_iter().flatten() {
                level_event(world, at, SPAWNED, i32::from(ominous));
            }
            if let Some(feet) = feet {
                play_level_sound(world, None, feet, "trial_spawner.spawn_mob", -1);
            }
        }
        false
    }
}

/// The items of an ominous fight are those of its place: the same for all spawners of a
/// few rooms.
fn place_seed(pos: IVec3) -> i64 {
    let room = pos.div_euclid(IVec3::new(30, 20, 30));
    room.to_array().iter().fold(1_i64, |seed, &at| {
        seed.wrapping_mul(1_000_003).wrapping_add(i64::from(at))
    })
}

/// Where an item hangs `height` over the eyes of `target`, or under what is over it (which
/// is not measured); `None` without room.
fn place_over(world: &World, target: Entity, height: f64) -> Option<DVec3> {
    let at = world.get::<Position>(target)?.0;
    // A player's place is its eyes, a mob's its feet.
    let (feet, eyes) = if world.get::<Player>(target).is_some() {
        (at - DVec3::Y * PLAYER_EYE_HEIGHT, PLAYER_HANG_HEIGHT)
    } else {
        let tall = world
            .get::<PhysicsBody>(target)
            .map_or(0.0, |body| body.height);
        (at, tall * MOB_EYE_HEIGHT_RATIO)
    };
    let top = feet + DVec3::Y * (eyes + height);
    let under = match first_hit(world, feet, top) {
        Sight::Clear => return Some(top),
        Sight::Block(block) => block - IVec3::Y,
        Sight::Unloaded => return None,
    };
    let free = placed_boxes(world.registry(), under, world.block_at(under)?).is_empty();
    free.then(|| under.as_dvec3() + 0.5)
}

/// Whether every chunk a mob of the spawner at `pos` may be in is loaded, with the
/// actors stored in it. Asks for those that are not, or a fight at the edge of a short
/// view would never end; one that cannot be had holds nobody.
fn surroundings_are_here(world: &mut World, pos: IVec3) -> bool {
    let far = LOSES.ceil() as i32;
    let (low, high) = (
        world_to_chunk_coords(pos.x - far, pos.z - far),
        world_to_chunk_coords(pos.x + far, pos.z + far),
    );
    let mut here = true;
    for x in low.0..=high.0 {
        for z in low.1..=high.1 {
            here &= match request_column(world, (x, z)) {
                ColumnRequest::Loading => false,
                ColumnRequest::Failed => true,
                ColumnRequest::Loaded => world
                    .get_resource::<ChunkManager>()
                    .and_then(|chunks| chunks.get_by_coords(x, z))
                    .is_none_or(|chunk| world.get::<PendingActorRestore>(chunk).is_none()),
            };
        }
    }
    here
}

/// The mob of an ominous spawner gets the gear of its kind; it drops none of it.
fn arm(world: &mut World, mob: Entity) {
    let Some(kind) = world.get::<MobKind>(mob).and_then(|kind| kind.0.actor_type) else {
        return;
    };
    let table = match kind {
        ActorType::Zombie | ActorType::Husk => MELEE,
        ActorType::Skeleton | ActorType::Stray | ActorType::Bogged => RANGED,
        _ => return,
    };
    let config = EquipmentConfig {
        table: Some(table.into()),
        drop_chances: [Some(0.0); GearSlot::COUNT],
    };
    equip_from_table(world, mob, &config, true);
}

/// The players near enough to `pos` who fight, with their unique ids.
fn near(world: &mut World, pos: IVec3) -> Vec<(Entity, i64)> {
    let middle = pos.as_dvec3() + 0.5;
    let mut players = world.query_filtered::<
        (Entity, &Position, &GameMode, &PlayerUniqueId),
        (With<Player>, Without<crate::entity::player_life::Dead>),
    >();
    players
        .iter(world)
        .filter(|(_, at, mode, _)| {
            let feet = at.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
            matches!(mode, GameMode::Survival | GameMode::Adventure)
                && feet.distance_squared(middle) <= WAKES * WAKES
        })
        .map(|(player, .., id)| (player, id.0))
        .collect()
}

/// Throw out what one player gets, of one of `tables`.
fn reward(world: &mut World, pos: IVec3, tables: &[(String, u32)]) {
    let all: u32 = tables.iter().map(|(_, weight)| weight).sum();
    let mut drawn = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(0..all.max(1));
    let table = tables.iter().find(|(_, weight)| {
        let here = drawn < *weight;
        drawn = drawn.saturating_sub(*weight);
        here
    });
    let Some((table, _)) = table else {
        return;
    };
    let seed = containers::loot_seed(world, 0);
    let corner = pos.as_dvec3();
    for stack in containers::rolled_loot(world, table, seed, pos) {
        let Some(item) = spawn_item_drop(world, corner + TOP, stack, None) else {
            continue;
        };
        let (up, spread) = EJECTS;
        let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
        let off = DVec3::new(gaussian(rng), gaussian(rng), gaussian(rng)) * spread;
        world.entity_mut(item).insert(Velocity(DVec3::Y * up + off));
    }
    let block = world.block_at(pos);
    let block = block.map_or(-1, |state| block_network_ids(world).to_wire(state) as i32);
    let over = corner + DVec3::new(0.5, 1.0, 0.5);
    play_level_sound(world, None, over, "trial_spawner.eject_item", block);
    level_event(world, corner, EJECTED, 0);
}

fn sound(world: &World, pos: IVec3, name: &str) {
    play_level_sound(world, None, pos.as_dvec3(), name, -1);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One at work looks when the next mob or the next hanging item is due, whatever its
    /// saved record says.
    #[test]
    fn a_spawner_at_work_misses_no_tick_something_is_due() {
        let waits = |next, now| {
            let trial = Trial {
                next,
                ..Trial::default()
            };
            trial.waits(now, true)
        };
        assert_eq!(waits(103, 100), 3);
        assert_eq!(waits(400, 158), 2, "an item");
        assert_eq!(waits(400, 100), WORK);
        assert_eq!(waits(i64::MIN, 100), WORK);
        assert_eq!(waits(i64::MAX, -100), WORK);
    }
}
