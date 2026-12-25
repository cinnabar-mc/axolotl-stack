//! Monster spawners: a cage with a player near brings its mob, a few at a time.
//!
//! - A spawner counts down while a player that is alive and no spectator is
//!   within `RequiredPlayerRange` (16) of its middle. At zero it tries
//!   `SpawnCount` (4) places within `SpawnRange` (4) of itself, one block down
//!   to one up. A mob comes where it has room and its class's own check
//!   ([`super::spawn_check`]) passes: a torch keeps zombies away, not blazes.
//! - With `MaxNearbyEntities` (6) of the kind around it, it stops. After mobs
//!   came or there were too many, it waits `MinSpawnDelay` to `MaxSpawnDelay`
//!   (200 to 800) ticks again; when no place was good it tries again soon.
//! - When mobs came, BDS 1.26.51 sends the cage's `BlockEvent` 1 with 0
//!   (`docs/research/unsent-packets-bds-1.26.51.md`); once for all of them is
//!   ours.
//! - `doMobSpawning` does not concern it. Peaceful has no monsters from it.
//!
//! The block actor holds the mob (`EntityIdentifier`) and may hold the values
//! above. They are Java Edition's defaults and its rules (Minecraft Wiki,
//! "Monster Spawner"); BDS 1.26.51 was not measured. The countdown is in it too
//! (`Delay`), written every [`SAVE_TICKS`] while it runs and whenever a new one begins.
//!
//! The columns around players are looked through for spawners every
//! [`LOOK_TICKS`], each at its own tick; no block is searched for.

use std::collections::{BTreeSet, HashMap};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{BlockEventPacket, McpePacket};
use rand::Rng;
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::{NBTTag, tag};

use super::rules::{Category, NaturalSpawnRules, SpawnTarget};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{GameMode, PhysicsBody, Player, Position};
use crate::entity::mob::{MobKind, MobRegistry, SpawnCause, spawn_mob};
use crate::entity::player_life::Dead;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::registry::block::BlockId;
use crate::registry::collision::Aabb;
use crate::server::game::block_actors;
use crate::server::game::block_update::trial_spawner;
use crate::world::ecs::{ChunkData, ChunkManager, ChunkStateFlags, world_to_chunk_coords};
use crate::world::rules::Difficulty;

/// How often a column is looked through again.
const LOOK_TICKS: u64 = 20;
/// Ticks until a spawner with no good place tries again (ours: Java Edition's
/// tries every tick).
const RETRY_TICKS: i32 = 10;
/// How often a countdown that runs is written to the actor.
const SAVE_TICKS: i32 = 100;
/// A spawner's first wait when its actor names none.
const FIRST_DELAY: i32 = 20;
/// The most a block actor may ask for: mobs at once, how far they come from it
/// and how far a player wakes it. Nothing farther is looked at.
const MOST_AT_ONCE: i32 = 16;
const MOST_NEARBY: i32 = 64;
const FARTHEST: i32 = 16;
/// The block event of a spawner that brought mobs.
const BROUGHT: i32 = 1;
/// `LevelEvent` of the flames for each mob, with the data BDS 1.26.51 sends for blazes
/// (`dimensions-fortress`). That other mobs have the same is provisional.
const FLAMES: i32 = 2004;
const FLAMES_DATA: i32 = 513;

/// The spawners in the columns players came near to.
#[derive(Resource, Debug, Default)]
pub struct Spawners(HashMap<(i32, i32), Column>);

#[derive(Debug, Default)]
struct Column {
    /// The tick it is looked through next.
    look_at: u64,
    cages: Vec<Cage>,
}

#[derive(Debug, Clone, PartialEq)]
struct Cage {
    pos: IVec3,
    actor: ActorType,
    delay: i32,
    wait: (i32, i32),
    count: i32,
    range: i32,
    nearby: i32,
    player_range: i32,
}

impl Cage {
    /// The spawner whose block actor is `actor`; `None` while it holds no mob.
    fn of(pos: IVec3, actor: &tag::Compound) -> Option<Self> {
        let number = |key: &str, default: i32, most: i32| {
            let value = match actor.0.get(key) {
                Some(NBTTag::Short(value)) => i32::from(value.0),
                Some(NBTTag::Int(value)) => value.0,
                _ => default,
            };
            value.clamp(0, most)
        };
        let Some(NBTTag::String(mob)) = actor.0.get("EntityIdentifier") else {
            return None;
        };
        let shortest = number("MinSpawnDelay", 200, i32::MAX - 1);
        Some(Self {
            pos,
            actor: ActorType::from_name(&mob.0)?,
            delay: number("Delay", FIRST_DELAY, i32::MAX - 1),
            wait: (
                shortest,
                number("MaxSpawnDelay", 800, i32::MAX - 1).max(shortest),
            ),
            count: number("SpawnCount", 4, MOST_AT_ONCE),
            range: number("SpawnRange", 4, FARTHEST),
            nearby: number("MaxNearbyEntities", 6, MOST_NEARBY),
            player_range: number("RequiredPlayerRange", 16, FARTHEST),
        })
    }

    fn middle(&self) -> DVec3 {
        self.pos.as_dvec3() + DVec3::splat(0.5)
    }
}

/// System (exclusive: spawns mobs): one tick of the spawners near players.
pub fn tick_spawners(world: &mut World) {
    if !world.contains_resource::<NaturalSpawnRules>() {
        return;
    }
    let mut players =
        world.query_filtered::<(&Position, &GameMode), (With<Player>, Without<Dead>)>();
    let players: Vec<DVec3> = players
        .iter(world)
        .filter(|(_, mode)| **mode != GameMode::Spectator)
        .map(|(eye, _)| eye.0 - DVec3::Y * PLAYER_EYE_HEIGHT)
        .collect();
    let mut near = BTreeSet::new();
    for feet in &players {
        let feet = feet.floor().as_ivec3();
        let (x, z) = world_to_chunk_coords(feet.x, feet.z);
        near.extend((-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (x + dx, z + dz))));
    }
    let mut spawners = std::mem::take(&mut *world.get_resource_or_init::<Spawners>());
    let chunks = world.resource::<ChunkManager>();
    // Kept while the column is loaded, so nobody starts a countdown anew by
    // walking away and back.
    spawners
        .0
        .retain(|(x, z), _| chunks.contains_coords(*x, *z));
    let now = world.resource::<TickCounter>().current;
    // Every mob's place, once in a tick in which a spawner is due.
    let mut mobs = None;
    for column in near {
        if !ticks(world, column) {
            continue;
        }
        let entry = spawners.0.entry(column).or_default();
        if now >= entry.look_at {
            entry.look_at = now + LOOK_TICKS;
            entry.cages = look(world, column, &entry.cages);
        }
        for cage in &mut entry.cages {
            let reach = f64::from(cage.player_range).powi(2);
            let middle = cage.middle();
            if !players
                .iter()
                .any(|feet| feet.distance_squared(middle) < reach)
            {
                continue;
            }
            cage.delay -= 1;
            if cage.delay > 0 {
                if cage.delay % SAVE_TICKS == 0 {
                    save(world, cage);
                }
                continue;
            }
            let mobs = mobs.get_or_insert_with(|| places(world));
            cage.delay = if bring(world, cage, mobs) {
                let (shortest, longest) = cage.wait;
                let mut random = world.resource_mut::<EntityRandom>();
                random.0.gen_range(shortest..=longest)
            } else {
                RETRY_TICKS
            };
            if cage.delay != RETRY_TICKS {
                save(world, cage);
            }
        }
    }
    *world.resource_mut::<Spawners>() = spawners;
}

/// Write the countdown of `cage` to its actor.
fn save(world: &mut World, cage: &Cage) {
    if let Some(mut actor) = block_actors::read(world, cage.pos) {
        let delay = i16::try_from(cage.delay).unwrap_or(i16::MAX);
        actor
            .0
            .insert("Delay".into(), NBTTag::Short(tag::Short(delay)));
        block_actors::write(world, cage.pos, actor);
    }
}

fn ticks(world: &World, (x, z): (i32, i32)) -> bool {
    let chunk = world.resource::<ChunkManager>().get_by_coords(x, z);
    chunk
        .and_then(|chunk| world.get::<ChunkStateFlags>(chunk))
        .is_some_and(ChunkStateFlags::is_ticking)
}

/// The spawners in a column; those of `known` that are still the same go on
/// counting.
fn look(world: &World, (x, z): (i32, i32), known: &[Cage]) -> Vec<Cage> {
    let chunk = world.resource::<ChunkManager>().get_by_coords(x, z);
    let Some(chunk) = chunk.and_then(|chunk| world.get::<ChunkData>(chunk)) else {
        return Vec::new();
    };
    let actors = chunk.inner.block_entities().iter();
    let is_spawner = |pos: &IVec3| {
        world
            .block_at(*pos)
            .is_some_and(|state| world.registry().is(state, BlockId::MOB_SPAWNER))
    };
    actors
        .map(|actor| IVec3::from_array(actor.position()))
        .filter(is_spawner)
        .filter_map(|pos| Cage::of(pos, &block_actors::read(world, pos)?))
        .map(|found| {
            let same = |old: &&Cage| old.pos == found.pos && old.actor == found.actor;
            let delay = known.iter().find(same).map(|old| old.delay);
            Cage {
                delay: delay.unwrap_or(found.delay),
                ..found
            }
        })
        .collect()
}

/// Somewhere up to `around` blocks away across, more often near, and a block
/// down to one up; from the corner of a block.
fn near_by(world: &mut World, around: f64) -> DVec3 {
    let mut random = world.resource_mut::<EntityRandom>();
    let mut across = || 0.5 + (random.0.r#gen::<f64>() - random.0.r#gen::<f64>()) * around;
    let (x, z) = (across(), across());
    DVec3::new(x, f64::from(random.0.gen_range(-1..=1)), z)
}

fn places(world: &mut World) -> Vec<(ActorType, DVec3)> {
    let mut mobs = world.query::<(&MobKind, &Position)>();
    mobs.iter(world)
        .filter_map(|(kind, position)| Some((kind.0.actor_type?, position.0)))
        .collect()
}

/// A new `actor` at `feet`; `None` without room for it there, an error when this
/// server cannot spawn it at all.
fn put(world: &mut World, actor: ActorType, feet: DVec3) -> Result<Option<Entity>, ()> {
    let mob = spawn_mob(world, actor.name(), feet, 0.0, SpawnCause::Spawned).map_err(|error| {
        tracing::warn!(actor = actor.name(), %error, "a spawner's mob cannot spawn");
    })?;
    let stuck = world.get::<PhysicsBody>(mob).is_some_and(|body| {
        collides_with_blocks(world, Aabb::from_feet(feet, body.width, body.height))
    });
    if stuck {
        world.despawn(mob);
        return Ok(None);
    }
    Ok(Some(mob))
}

/// One `actor` for the trial spawner at `cage`, up to `around` blocks from it, in any
/// light; `None` when the place drawn has no room, or on peaceful for a monster.
pub(crate) fn bring_one(
    world: &mut World,
    actor: ActorType,
    cage: IVec3,
    around: i32,
) -> Option<Entity> {
    let monster = world
        .get_resource::<NaturalSpawnRules>()
        .and_then(|rules| rules.category(actor.name()))
        .is_none_or(|category| category == Category::Monster);
    if monster && world.get_resource::<Difficulty>() == Some(&Difficulty::Peaceful) {
        return None;
    }
    let feet = cage.as_dvec3() + near_by(world, f64::from(around));
    put(world, actor, feet).ok().flatten()
}

/// The spawner at `pos` holds `mob` from now on; whether there is one, and `mob` is
/// one of the game's: a pack's would leave it empty.
pub(crate) fn hold(world: &mut World, pos: IVec3, mob: &str) -> bool {
    if ActorType::from_name(mob).is_none() {
        return false;
    }
    let block = world
        .block_at(pos)
        .and_then(|state| world.registry().block_id(state));
    match block {
        Some(BlockId::MOB_SPAWNER) => {
            let mut actor = block_actors::read(world, pos)
                .unwrap_or_else(|| tag::Compound(block_actors::header("MobSpawner", pos)));
            let mob = block_actors::string(mob);
            actor.0.insert("EntityIdentifier".into(), mob);
            if let Some(stored) = block_actors::write(world, pos, actor) {
                let packet = block_actors::data_packet(pos, &stored);
                block_actors::broadcast(world, pos, &packet, None);
            }
        }
        Some(BlockId::TRIAL_SPAWNER) => trial_spawner::hold(world, pos, mob),
        _ => return false,
    }
    true
}

/// The spawner `cage` is due: whether it waits its full time now, because mobs
/// came or enough are around.
fn bring(world: &mut World, cage: &Cage, mobs: &mut Vec<(ActorType, DVec3)>) -> bool {
    let target = SpawnTarget::resolve(cage.actor.name(), world.resource::<MobRegistry>());
    let actor = cage.actor;
    let SpawnTarget::Mob {
        class,
        immune_to_wither,
        ..
    } = target
    else {
        return true;
    };
    let rules = world.resource::<NaturalSpawnRules>();
    let monster = rules
        .category(actor.name())
        .is_none_or(|c| c == Category::Monster);
    if monster && *world.resource::<Difficulty>() == Difficulty::Peaceful {
        return true;
    }
    let around = f64::from(cage.range);
    let area = Aabb::new(
        cage.pos.as_dvec3() - around,
        cage.pos.as_dvec3() + 1.0 + around,
    );
    // Whether mobs came, and whether no more are wanted.
    let (mut came, mut enough) = (0, false);
    for _ in 0..cage.count {
        let kin = |(kind, at): &&(ActorType, DVec3)| {
            *kind == actor && at.clamp(area.min, area.max) == *at
        };
        if mobs.iter().filter(kin).count() >= cage.nearby as usize {
            enough = true;
            break;
        }
        let feet = cage.pos.as_dvec3() + near_by(world, around);
        let allowed = world.resource::<NaturalSpawnRules>().native_blocks.allows(
            world,
            class,
            immune_to_wither,
            feet.floor().as_ivec3(),
        );
        if !allowed {
            continue;
        }
        match put(world, actor, feet) {
            Ok(Some(_)) => {
                mobs.push((actor, feet));
                came += 1;
            }
            Ok(None) => {}
            Err(()) => {
                enough = true;
                break;
            }
        }
    }
    if came > 0 {
        tell(world, cage.pos, came);
    }
    came > 0 || enough
}

/// Tells the clients that see the cage that it brought `mobs` mobs: flames for each,
/// then the cage.
fn tell(world: &World, cage: IVec3, mobs: usize) {
    let corner = cage.as_dvec3();
    for _ in 0..mobs {
        crate::entity::mob::net::sound::level_event(world, corner, FLAMES, FLAMES_DATA);
    }
    let brought = McpePacket::from(BlockEventPacket {
        block_position: block_actors::block_pos(cage),
        event_type: BROUGHT,
        event_value: 0,
    });
    block_actors::broadcast(world, cage, &brought, None);
}
