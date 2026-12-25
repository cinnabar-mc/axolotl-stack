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
//! - **An omen** makes one ominous ([`Trial::darken`]): a player near it with Bad Omen
//!   gets Trial Omen for it, the fight begins anew, and until it has rested its zombies
//!   and skeletons wear and wield what the pack's tables of the trial chambers give, and
//!   every [`BETWEEN_ITEMS`] ticks a potion, an arrow or a charge falls on somebody.
//! - The clients show the mob in the cage and what happens to it: `spawn_data` in the
//!   actor and the `LevelEvent`s [`DETECTED`] to [`DARKENED`]. Their numbers are the
//!   public protocol's; where they stand and what they carry is what a public
//!   translator between the editions sends (Geyser).
//!
//! The states and the tables are the game's own data. Everything else, the order of
//! the states included, follows public reference (minecraft.wiki "Trial Spawner",
//! Java Edition's numbers): nothing of it is measured on BDS 1.26.51. The actor that
//! shows an item before it falls (`minecraft:ominous_item_spawner`) was never recorded:
//! the item falls at once.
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
use crate::entity::components::{ActiveEffect, EffectType, Effects, GameMode, Player, Position};
use crate::entity::effects;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::EquipmentConfig;
use crate::entity::mob::gear::GearSlot;
use crate::entity::mob::gear::spawn::equip_from_table;
use crate::entity::mob::net::sound::{level_event, play_level_sound};
use crate::entity::mob::persistence::{MobUniqueId, unique_id};
use crate::entity::mob::state::Dead;
use crate::entity::projectile::launch_dispensed;
use crate::entity::spawning::spawner::bring_one;
use crate::entity::systems::BlockSource;
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::block_actors::{self, int, string};
use crate::server::game::block_drops::pop_resource;
use crate::server::game::blocks::write_block;
use crate::server::game::containers;
use crate::server::game::scheduled::{is_scheduled, schedule};
use crate::world::block_entity::BlockEntity;
use crate::world::chunk::blocks::AIR;
use crate::world::ecs::{
    ChunkManager, ColumnRequest, PendingActorRestore, request_column, world_to_chunk_coords,
};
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
/// How long Trial Omen lasts for each level of Bad Omen.
const OMEN_TICKS: u32 = 18_000;
/// Ticks from one item that falls on a player to the next, and how far above it.
const BETWEEN_ITEMS: i64 = 160;
const ITEMS_ABOVE: i32 = 3;
/// What falls, and what the mobs of an ominous one carry.
const ITEMS: &str = "loot_tables/spawners/trial_chamber/items_to_drop_when_ominous.json";
const MELEE: &str = "loot_tables/equipment/trial_chamber_melee.json";
const RANGED: &str = "loot_tables/equipment/trial_chamber_ranged.json";

/// `LevelEvent`s: players were seen, a mob came, a reward came out, and a player was
/// seen by an ominous one, one became ominous.
const DETECTED: i32 = 3611;
const SPAWNED: i32 = 3612;
const EJECTED: i32 = 3613;
const DETECTED_DARK: i32 = 3615;
const DARKENED: i32 = 3616;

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
const NEXT_ITEM: &str = "next_item_at";
const OMINOUS: &str = "ominous";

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
    next_item: i64,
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
            next_item: long(actor, NEXT_ITEM),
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
            (NEXT_ITEM, NBTTag::Long(tag::Long(self.next_item))),
        ] {
            ours.0.insert(key.into(), value);
        }
        if let Some(mob) = self.mob {
            ours.0.insert(MOB.into(), string(mob.name()));
        }
        actor.0.insert(OURS.into(), NBTTag::Compound(ours));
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
    if !is_scheduled(world, pos) {
        let working = matches!(at, ACTIVE | WON | EJECTING);
        schedule(world, pos, if working { WORK } else { LOOK });
    }
    let now = world
        .get_resource::<TickCounter>()
        .map_or(0, |ticks| i64::try_from(ticks.current).unwrap_or(i64::MAX));
    let ominous = entry.state_value(state, OMINOUS) == Some(StateValue::Byte(1));
    let peaceful = world.get_resource::<Difficulty>() == Some(&Difficulty::Peaceful);
    if !ominous && !peaceful && matches!(at, WAITING | ACTIVE | RESTING) && take_omen(world, pos) {
        trial.darken(world, pos, now);
        trial.keep(world, pos, actor);
        let dark = entry
            .with_state_value(state, OMINOUS, StateValue::Byte(1))
            .and_then(|dark| entry.with_state_value(dark, STATE, StateValue::Int(ACTIVE)));
        if let Some(dark) = dark {
            write_block(world, pos, dark, false);
        }
        return true;
    }
    let next = match at {
        INACTIVE => Some(WAITING),
        WAITING => {
            trial.players = ids(&near(world, pos));
            trial.players.truncate(MOST_PLAYERS);
            (!trial.players.is_empty() && !peaceful).then(|| {
                (trial.alive, trial.came, trial.next) = (Vec::new(), 0, now);
                trial.next_item = now + BETWEEN_ITEMS;
                sound(world, pos, "trial_spawner.detect_player");
                let seen = if ominous { DETECTED_DARK } else { DETECTED };
                let count = trial.players.len() as i32;
                level_event(world, pos.as_dvec3(), seen, count);
                ACTIVE
            })
        }
        ACTIVE => trial.fight(world, pos, now, ominous).then_some(WON),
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
    let idle = next.is_none() && matches!(at, WAITING | RESTING);
    if !idle {
        trial.keep(world, pos, actor);
    }
    // The omen ends with the rest.
    let state = if (at, next) == (RESTING, Some(WAITING)) {
        entry
            .with_state_value(state, OMINOUS, StateValue::Byte(0))
            .unwrap_or(state)
    } else {
        state
    };
    if let Some(next) = next
        && let Some(next) = entry.with_state_value(state, STATE, StateValue::Int(next))
    {
        write_block(world, pos, next, false);
    }
    true
}

impl Trial {
    /// An omen came near: its mobs go, and it begins anew, ominous.
    fn darken(&mut self, world: &mut World, pos: IVec3, now: i64) {
        let mut mobs = world.query::<(Entity, &MobUniqueId)>();
        let gone: Vec<Entity> = mobs
            .iter(world)
            .filter(|(_, id)| self.alive.contains(&id.0))
            .map(|(mob, _)| mob)
            .collect();
        for mob in gone {
            world.despawn(mob);
        }
        self.players = ids(&near(world, pos));
        self.players.truncate(MOST_PLAYERS);
        (self.alive, self.came) = (Vec::new(), 0);
        (self.next, self.rested) = (now + BETWEEN_MOBS, 0);
        self.next_item = now + BETWEEN_ITEMS;
        sound(world, pos, "trial_spawner.charge_activate");
        level_event(world, pos.as_dvec3(), DARKENED, 0);
    }

    /// A look during the fight; whether it is won.
    fn fight(&mut self, world: &mut World, pos: IVec3, now: i64, ominous: bool) -> bool {
        let here = near(world, pos);
        if ominous && now >= self.next_item {
            self.next_item = now + BETWEEN_ITEMS;
            drop_on_one(world, pos, &here);
        }
        for player in ids(&here) {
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
            if ominous {
                arm(world, mob);
            }
            self.alive.push(unique_id(world, mob));
            self.came += 1;
            self.next = now + BETWEEN_MOBS;
            sound(world, pos, "trial_spawner.spawn_mob");
            let feet = world.get::<Position>(mob).map(|at| at.0);
            for at in [Some(middle), feet].into_iter().flatten() {
                level_event(world, at, SPAWNED, i32::from(ominous));
            }
        }
        false
    }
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

/// Whether a player who fights near `pos` has Trial Omen, or Bad Omen, which becomes
/// it: longer the worse it was.
fn take_omen(world: &mut World, pos: IVec3) -> bool {
    let (Some(bad), Some(trial)) = (
        EffectType::from_name("bad_omen"),
        EffectType::from_name("trial_omen"),
    ) else {
        return false;
    };
    let mut taken = false;
    for fighter in near(world, pos) {
        let Some(effects) = world.get::<Effects>(fighter.entity) else {
            continue;
        };
        taken |= effects.has(trial);
        let Some(level) = effects.get(bad).map(|omen| omen.level) else {
            continue;
        };
        effects::take(world, fighter.entity, bad);
        let ticks = OMEN_TICKS * (u32::from(level) + 1);
        effects::give(world, fighter.entity, trial, ActiveEffect::new(0, ticks));
        let source = Some(fighter.entity);
        play_level_sound(world, source, fighter.feet, "apply_effect.trial_omen", -1);
        taken = true;
    }
    taken
}

/// The mob of an ominous spawner gets the gear of its kind; it drops none of it.
fn arm(world: &mut World, mob: Entity) {
    let Some(kind) = world.get::<MobKind>(mob).map(|kind| kind.0.actor_type) else {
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

/// Something of the pack's table falls on one of `players`, from as high above its
/// head as there is air.
fn drop_on_one(world: &mut World, pos: IVec3, players: &[Fighter]) {
    if players.is_empty() {
        return;
    }
    let seed = containers::loot_seed(world, 0);
    let mut items = containers::rolled_loot(world, ITEMS, seed, pos);
    if items.is_empty() {
        return;
    }
    let mut random = world.get_resource_or_init::<EntityRandom>();
    let head = players[random.0.gen_range(0..players.len())].feet + DVec3::Y * PLAYER_EYE_HEIGHT;
    let item = items.swap_remove(random.0.gen_range(0..items.len()));
    let free = (1..=ITEMS_ABOVE)
        .take_while(|up| {
            let cell = head.floor().as_ivec3() + IVec3::Y * *up;
            world.block_at(cell) == Some(*AIR)
        })
        .last();
    let start = head + DVec3::Y * f64::from(free.unwrap_or(0));
    if let Err(error) = launch_dispensed(world, &item, start, DVec3::NEG_Y) {
        tracing::warn!(item = item.item_id(), ?error, "an ominous item cannot fall");
        return;
    }
    let name = "ominous_item_spawner.spawn_item";
    play_level_sound(world, None, start, name, -1);
}

/// A player who fights.
struct Fighter {
    entity: Entity,
    id: i64,
    feet: DVec3,
}

fn ids(fighters: &[Fighter]) -> Vec<i64> {
    fighters.iter().map(|fighter| fighter.id).collect()
}

/// The players near enough to `pos` who fight.
fn near(world: &mut World, pos: IVec3) -> Vec<Fighter> {
    let middle = pos.as_dvec3() + 0.5;
    let mut players = world.query_filtered::<
        (Entity, &Position, &GameMode, &PlayerUniqueId),
        (With<Player>, Without<crate::entity::player_life::Dead>),
    >();
    players
        .iter(world)
        .filter(|(_, _, mode, _)| matches!(mode, GameMode::Survival | GameMode::Adventure))
        .map(|(entity, at, _, id)| Fighter {
            entity,
            id: id.0,
            feet: at.0 - DVec3::Y * PLAYER_EYE_HEIGHT,
        })
        .filter(|fighter| fighter.feet.distance_squared(middle) <= WAKES * WAKES)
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
    level_event(world, pos.as_dvec3() + 0.5, EJECTED, 0);
}

fn sound(world: &World, pos: IVec3, name: &str) {
    play_level_sound(world, None, pos.as_dvec3() + 0.5, name, -1);
}
