//! The natural spawn cycle and the world-generation pass.
//!
//! Every tick each ticking chunk rolls for a spawn attempt. An attempt picks
//! a random column of the chunk, finds its top spawn block (the surface) and
//! every cave floor below it (underground), and runs one cluster at each:
//! draw a spawn entry from the biome's pool, check its conditions and the
//! spawn position, then spawn a herd within the population caps. A freshly
//! generated chunk additionally runs one surface cluster in a random column
//! the first tick it is ticking; in a ticking area, which ticks without a
//! player, once a player is near enough for a mob to spawn there
//! ([`population_due`]).
//!
//! Brightness is the light at the block
//! ([`crate::world::light::brightness`]: the brighter of the block light and
//! the sky light after the time of day darkened it). While it rains, an entry
//! with `adjust_for_weather` judges the brightness under a sky darkened by
//! [`RAIN_DARKEN`]. `disallow_spawns_in_bubble` rejects a position in a bubble
//! column. `difficulty_filter` compares
//! with the world [`Difficulty`]; on
//! Peaceful only entries whose filter admits Peaceful spawn (vanilla
//! monster rules start at Easy).
//!
//! A structure has kinds of its own ([`structure`]), which come next to the
//! biome's.
//!
//! Each herd member then passes its native class's spawn check
//! (`spawn_check.rs`) and must not overlap block collision.

use std::collections::HashMap;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::SurfaceMob;
use super::position::{
    block, find_spawn_block, material, nearest_player, slab_half, spawn_position_ok,
};
use super::rules::{Category, Herd, NaturalSpawnRules, SpawnEntry, SpawnTarget, total_weight};
use super::spawn_check::{RAIN_DARKEN, raining};
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, PhysicsBody, Player, Position};
use crate::entity::mob::constants::{
    MATERIAL_LAVA, MATERIAL_LEAVES, MATERIAL_WATER, MOBS_PER_CHUNK_SURFACE,
    MOBS_PER_CHUNK_UNDERGROUND, SPAWN_CENSUS_RADIUS_CHUNKS, SPAWN_DISTANCE_CAP,
    SPAWN_GLOBAL_MOB_LIMIT, SPAWN_POSITION_OFFSET, SPAWN_TICK_ROLL, SPAWN_TICK_ROLL_MAX,
    TICKS_PER_SECOND,
};
use crate::entity::mob::native::SpawnClass;
use crate::entity::mob::state::Persistent;
use crate::entity::mob::{ActorReference, MobKind, SpawnCause, events, spawn_mob_as};
use crate::entity::systems::physics::{BlockSource, collides_with_blocks};
use crate::registry::BlockRegistry;
use crate::registry::block::BlockId;
use crate::registry::collision::Aabb;
use crate::server::game::types::BlockRegistryResource;
use crate::world::Chunk;
use crate::world::ecs::systems::{world_to_chunk_coords, world_to_local_coords};
use crate::world::ecs::{ChunkData, ChunkLoadConfig, ChunkManager, ChunkStateFlags};
use crate::world::light::{brightness, brightness_with_darken};
use crate::world::rules::{Difficulty, GameRules};

mod structure;

const MIN_Y: i32 = Chunk::STORAGE.start;
/// One above the highest block of any dimension (the spawn column search
/// starts here: a lower one's is air down to its own top).
const MAX_Y: i32 = Chunk::STORAGE.end;

/// The situation a spawn cluster is checked against.
#[derive(Debug, Clone, Copy)]
pub(super) struct Conditions {
    surface: bool,
    water: bool,
    lava: bool,
    underground: bool,
    brightness: i32,
    /// The brightness for entries that adjust for the weather.
    weather_brightness: i32,
    /// The spawn block (the mob stands on it).
    pub(super) pos: IVec3,
}

/// Per-tick inputs.
pub(super) struct Tick {
    /// The server tick.
    now: u64,
    tick_range: i32,
    difficulty: Difficulty,
    /// World age in seconds.
    age: u64,
    /// Positions of the players that can be spawned around.
    pub(super) players: Vec<DVec3>,
    /// Spawnable mobs at the start of the tick (the global limit).
    spawnable: u32,
    blocks: Arc<BlockRegistry>,
}

/// The eyes of the players mobs spawn around.
pub(super) fn hosts(world: &mut World) -> Vec<DVec3> {
    let mut players = world.query_filtered::<(&Position, &GameMode), With<Player>>();
    players
        .iter(world)
        .filter(|(_, mode)| **mode != GameMode::Spectator)
        .map(|(position, _)| position.0)
        .collect()
}

impl Tick {
    pub(super) fn new(world: &mut World, rules: &NaturalSpawnRules, players: Vec<DVec3>) -> Self {
        let mut mobs = world.query::<&MobKind>();
        let spawnable = mobs
            .iter(world)
            .filter(|kind| rules.category(&kind.0.identifier).is_some())
            .count();
        let now = world.resource::<TickCounter>().current;
        Self {
            now,
            tick_range: world.resource::<ChunkLoadConfig>().simulation_distance,
            difficulty: *world.resource::<Difficulty>(),
            age: now / TICKS_PER_SECOND as u64,
            players,
            spawnable: u32::try_from(spawnable).unwrap_or(u32::MAX),
            blocks: Arc::clone(&world.resource::<BlockRegistryResource>().0),
        }
    }
}

/// Mob counts in the census area, `[surface as usize]`.
#[derive(Default)]
struct Census {
    base: [[i32; 7]; 2],
    types: [HashMap<Arc<str>, i32>; 2],
}

/// System: the natural spawn cycle (see the module docs).
pub fn natural_spawning(world: &mut World) {
    if !world.contains_resource::<NaturalSpawnRules>()
        || !world.resource::<GameRules>().do_mob_spawning
    {
        return;
    }
    world.resource_scope(|world, rules: Mut<NaturalSpawnRules>| run(world, &rules));
}

fn run(world: &mut World, rules: &NaturalSpawnRules) {
    let players = hosts(world);
    let manager = world.resource::<ChunkManager>();
    let mut chunks: Vec<((i32, i32), Entity, bool)> = manager
        .iter()
        .filter_map(|(coords, entity)| {
            let flags = world.get::<ChunkStateFlags>(entity)?;
            flags
                .is_ticking()
                .then_some((coords, entity, flags.needs_population()))
        })
        .collect();
    if chunks.is_empty() {
        return;
    }
    chunks.sort_unstable_by_key(|(coords, _, _)| *coords);
    let tick = Tick::new(world, rules, players);
    for (coords, entity, needs_population) in chunks {
        if needs_population
            && populate(world, rules, &tick, coords)
            && let Some(mut flags) = world.get_mut::<ChunkStateFlags>(entity)
        {
            flags.clear_needs_population();
        }
        if random_int(world, SPAWN_TICK_ROLL) <= SPAWN_TICK_ROLL_MAX {
            spawn_in_chunk(world, rules, &tick, coords);
            structure::spawn_in_chunk(world, rules, &tick, coords);
        }
    }
}

/// Whether a ticking area's chunk may try its world-generation pass this
/// tick. The chunk can tick where no mob could spawn for want of a player, so
/// it waits for one. It asks once a second, on its own tick, so that a large
/// area nobody visits costs next to nothing.
fn population_due(world: &World, tick: &Tick, (cx, cz): (i32, i32)) -> bool {
    let turn = tick.now as i64 + i64::from(cx) + i64::from(cz);
    if tick.players.is_empty() || turn.rem_euclid(TICKS_PER_SECOND as i64) != 0 {
        return false;
    }
    // Whatever the height, so that no column is searched for a far player.
    let middle = IVec3::new(cx * 16 + 8, 0, cz * 16 + 8);
    let players = tick.players.iter().map(|p| DVec3::new(p.x, 0.0, p.z));
    nearest_player(world, middle, tick.tick_range, SPAWN_DISTANCE_CAP, players).is_some()
}

/// The world-generation pass: one surface cluster in a random column.
/// `false` when the chunk has to wait for it ([`population_due`]).
fn populate(
    world: &mut World,
    rules: &NaturalSpawnRules,
    tick: &Tick,
    (cx, cz): (i32, i32),
) -> bool {
    let in_area = world
        .resource::<ChunkManager>()
        .area_chunks()
        .contains(&(cx, cz));
    if in_area && !population_due(world, tick, (cx, cz)) {
        return false;
    }
    let x = cx * 16 + random_int(world, 16);
    let z = cz * 16 + random_int(world, 16);
    let mut pos = IVec3::new(x, MAX_Y, z);
    if !find_spawn_block(world, &tick.blocks, &mut pos, false) || world.block_at(pos).is_none() {
        return true;
    }
    if in_area {
        let (feet, players) = (pos + IVec3::Y, tick.players.iter().copied());
        if nearest_player(world, feet, tick.tick_range, SPAWN_DISTANCE_CAP, players).is_none() {
            return false;
        }
    }
    let above = material(world, &tick.blocks, pos + IVec3::Y);
    let conditions = Conditions {
        surface: true,
        water: above == MATERIAL_WATER,
        lava: above == MATERIAL_LAVA,
        underground: false,
        brightness: 0,
        weather_brightness: 0,
        pos,
    };
    spawn_cluster(world, rules, tick, conditions, Pool::Biome);
    true
}

/// A spawn attempt: the surface of a random column, then every floor below.
fn spawn_in_chunk(world: &mut World, rules: &NaturalSpawnRules, tick: &Tick, (cx, cz): (i32, i32)) {
    let x = cx * 16 + random_int(world, 16);
    let z = cz * 16 + random_int(world, 16);
    let mut pos = IVec3::new(x, MAX_Y, z);
    let found = find_spawn_block(world, &tick.blocks, &mut pos, true);
    let both = |world: &World, liquid: u8| {
        material(world, &tick.blocks, pos + IVec3::Y) == liquid
            && material(world, &tick.blocks, pos + IVec3::new(0, 2, 0)) == liquid
    };
    let mut conditions = Conditions {
        surface: true,
        water: both(world, MATERIAL_WATER),
        lava: both(world, MATERIAL_LAVA),
        underground: false,
        brightness: 0,
        weather_brightness: 0,
        pos,
    };
    if world.block_at(pos).is_none() {
        return;
    }
    if found {
        spawn_cluster(world, rules, tick, conditions, Pool::Biome);
    }
    if material(world, &tick.blocks, pos) != MATERIAL_LEAVES {
        conditions.surface = false;
    }
    conditions.underground = true;
    while find_spawn_block(world, &tick.blocks, &mut pos, false) {
        conditions.pos = pos;
        if material(world, &tick.blocks, pos) != MATERIAL_LEAVES {
            conditions.surface = false;
        }
        let above = material(world, &tick.blocks, pos + IVec3::Y);
        conditions.water = above == MATERIAL_WATER;
        conditions.lava = above == MATERIAL_LAVA;
        spawn_cluster(world, rules, tick, conditions, Pool::Biome);
    }
}

/// The conditions on the surface of the column at (`x`, `z`); `None` where
/// nothing can stand on dry land.
pub(super) fn dry_surface(world: &World, tick: &Tick, x: i32, z: i32) -> Option<Conditions> {
    let mut pos = IVec3::new(x, MAX_Y, z);
    if !find_spawn_block(world, &tick.blocks, &mut pos, true) {
        return None;
    }
    let (ground, _) = block(world, &tick.blocks, pos)?;
    let above = material(world, &tick.blocks, pos + IVec3::Y);
    if slab_half(&tick.blocks, ground) == Some(false)
        || [MATERIAL_WATER, MATERIAL_LAVA].contains(&above)
    {
        return None;
    }
    let brightness = i32::from(brightness(world, pos + IVec3::Y));
    Some(Conditions {
        surface: true,
        water: false,
        lava: false,
        underground: false,
        brightness,
        weather_brightness: brightness,
        pos,
    })
}

/// Where a cluster's kind is drawn from.
#[derive(Clone, Copy)]
enum Pool<'r> {
    /// The rules of the biome.
    Biome,
    /// What spawns inside a structure.
    Structure(&'r [SpawnEntry]),
}

fn spawn_cluster(
    world: &mut World,
    rules: &NaturalSpawnRules,
    tick: &Tick,
    mut conditions: Conditions,
    pool: Pool<'_>,
) {
    let blocks = &tick.blocks;
    let Some((ground, _)) = block(world, blocks, conditions.pos) else {
        return;
    };
    if blocks
        .get_by_runtime_id(ground)
        .is_none_or(|entry| entry.block_id() == BlockId::AIR)
    {
        return;
    }
    let feet = conditions.pos + IVec3::Y;
    conditions.brightness = i32::from(brightness(world, feet));
    conditions.weather_brightness = if raining(world) {
        i32::from(brightness_with_darken(world, feet, RAIN_DARKEN))
    } else {
        conditions.brightness
    };
    let lookup = if conditions.water || conditions.lava {
        Conditions {
            pos: conditions.pos + IVec3::Y,
            ..conditions
        }
    } else {
        conditions
    };
    // A bottom slab offers no mob.
    if slab_half(blocks, ground) == Some(false) {
        return;
    }
    let Some(entry) = draw_entry(world, rules, tick, &lookup, pool) else {
        return;
    };
    let herd = draw_herd(world, entry);
    if !can_spawn_in_conditions(entry, &conditions, tick) {
        return;
    }
    if entry.rarity >= 1 && random_int(world, entry.rarity as i32) != 0 {
        return;
    }
    let count = draw_size(world, &herd);
    if count <= 0 {
        return;
    }
    if !spawn_position_ok(world, blocks, entry, feet, tick.tick_range, &tick.players) {
        return;
    }
    if let Some(reason) = &entry.blocked {
        tracing::trace!(source = %entry.source, reason = %reason, "drawn spawn entry is blocked");
        return;
    }
    spawn_herd(world, rules, tick, entry, (&herd, count), &conditions);
}

/// The one mob BDS never spawns in herds, whatever its rule says: 353 zombified
/// piglins came one by one in 20 minutes over the wastes and the crimson forest,
/// where its rule asks for two to four, while piglins, hoglins, magma cubes and
/// striders came as theirs ask (BDS 1.26.71,
/// `mob/testdata/bds-1.26.71-nether.json`; 1.26.51 did the same).
const LONER: &str = "minecraft:zombie_pigman";

/// The herd `entry` spawns this time.
pub(super) fn draw_herd(world: &mut World, entry: &SpawnEntry) -> Herd {
    if entry.herds.is_empty() || &*entry.identifier == LONER {
        return Herd::SINGLE;
    }
    let index = random_int(world, entry.herds.len() as i32);
    entry.herds[index as usize].clone()
}

/// How many mobs `herd` has this time.
pub(super) fn draw_size(world: &mut World, herd: &Herd) -> i32 {
    let f: f32 = world.resource_mut::<EntityRandom>().0.r#gen();
    ((herd.max_size - herd.min_size) as f32 * f * f).round() as i32 + herd.min_size
}

/// Spawn up to `count` mobs of `entry` as `herd` on the block of `conditions`,
/// as many as the caps let. Returns whether one did.
pub(super) fn spawn_herd(
    world: &mut World,
    rules: &NaturalSpawnRules,
    tick: &Tick,
    entry: &SpawnEntry,
    (herd, mut count): (&Herd, i32),
    conditions: &Conditions,
) -> bool {
    let chunk = world_to_chunk_coords(conditions.pos.x, conditions.pos.z);
    let global_room = SPAWN_GLOBAL_MOB_LIMIT.saturating_sub(tick.spawnable) as i32;
    if tick.spawnable + count as u32 > SPAWN_GLOBAL_MOB_LIMIT {
        count = global_room;
    }
    let mut census = census(world, rules, chunk);
    let surface = usize::from(conditions.surface);
    let limit = entry.density[usize::from(!conditions.surface)];
    if limit >= 0 {
        let current = census.types[surface]
            .get(&entry.identifier)
            .copied()
            .unwrap_or(0);
        if limit <= current + count {
            count = limit - current;
        }
    }
    let position = DVec3::new(
        f64::from(conditions.pos.x) + SPAWN_POSITION_OFFSET,
        f64::from(conditions.pos.y + 1),
        f64::from(conditions.pos.z) + SPAWN_POSITION_OFFSET,
    );
    let mut spawned = Vec::new();
    for permutation in &entry.permutations {
        if count <= 0 {
            break;
        }
        if permutation.entity_type.is_none() {
            continue;
        }
        let guaranteed = (permutation.min_guaranteed as i32).min(count);
        for _ in 0..guaranteed {
            if pop_cap_allows(&census, entry.category, conditions.surface) {
                spawn_one(
                    world,
                    rules,
                    &mut census,
                    &permutation.target,
                    position,
                    conditions.surface,
                    &mut spawned,
                );
            }
        }
        count -= guaranteed;
    }
    while count > 0 {
        if pop_cap_allows(&census, entry.category, conditions.surface) {
            let target = permuted(world, entry);
            spawn_one(
                world,
                rules,
                &mut census,
                target,
                position,
                conditions.surface,
                &mut spawned,
            );
        }
        count -= 1;
    }
    send_herd_events(world, herd, entry.spawn_event.as_deref(), &spawned);
    if entry.persistent {
        for &mob in &spawned {
            world.entity_mut(mob).insert(Persistent);
        }
    }
    !spawned.is_empty()
}

/// The weighted draw among the entries of `pool` whose conditions hold.
fn draw_entry<'r>(
    world: &mut World,
    rules: &'r NaturalSpawnRules,
    tick: &Tick,
    lookup: &Conditions,
    pool: Pool<'r>,
) -> Option<&'r SpawnEntry> {
    let mut candidates: Vec<&SpawnEntry> = match pool {
        Pool::Biome => rules
            .pools
            .get(&biome_at(world, lookup.pos)?)?
            .iter()
            .map(|&index| &rules.entries[index])
            .collect(),
        Pool::Structure(entries) => entries.iter().collect(),
    };
    candidates.retain(|entry| can_spawn_in_conditions(entry, lookup, tick));
    let total = total_weight(candidates.iter().map(|entry| entry.weight));
    let mut roll = if total == 0 {
        0
    } else {
        random_int(world, total)
    };
    candidates.into_iter().find(|entry| {
        roll -= entry.weight as i32;
        roll < 0
    })
}

/// What a non-guaranteed herd member spawns as.
fn permuted<'e>(world: &mut World, entry: &'e SpawnEntry) -> &'e SpawnTarget {
    let total = total_weight(entry.permutations.iter().map(|p| p.weight));
    if total == 0 {
        return &entry.own;
    }
    let mut roll = random_int(world, total);
    for permutation in &entry.permutations {
        roll -= permutation.weight as i32;
        if roll < 0 {
            return entry.target(permutation);
        }
    }
    &entry.own
}

pub(super) fn can_spawn_in_conditions(
    entry: &SpawnEntry,
    conditions: &Conditions,
    tick: &Tick,
) -> bool {
    let y = conditions.pos.y;
    (MIN_Y..MAX_Y).contains(&y)
        && (entry.height.0..=entry.height.1).contains(&y)
        && (!conditions.water || entry.underwater)
        && (!conditions.lava || entry.lava)
        && (!conditions.surface || entry.surface)
        && (!conditions.underground || entry.underground)
        && (entry.difficulty.0..=entry.difficulty.1).contains(&tick.difficulty)
        && (entry.brightness.0..=entry.brightness.1).contains(&if entry.adjust_for_weather {
            conditions.weather_brightness
        } else {
            conditions.brightness
        })
        && (entry.world_age.0..=entry.world_age.1).contains(&tick.age)
        // The spawn delay ends at world age 0 (an entry with a delay filter
        // has its own clock, `super::delayed`).
        && tick.age > 0
}

fn pop_cap_allows(census: &Census, category: Option<Category>, surface: bool) -> bool {
    let Some(category) = category else {
        return false;
    };
    let caps = if surface {
        &MOBS_PER_CHUNK_SURFACE
    } else {
        &MOBS_PER_CHUNK_UNDERGROUND
    };
    let cap = caps[category.index()] as i32;
    cap > 0 && census.base[usize::from(surface)][category.index()] < cap
}

/// Mobs within [`SPAWN_CENSUS_RADIUS_CHUNKS`] of `chunk`, by category and
/// type, split by whether the natural cycle spawned them on the surface.
fn census(world: &mut World, rules: &NaturalSpawnRules, (cx, cz): (i32, i32)) -> Census {
    let mut census = Census::default();
    let mut mobs = world.query::<(&MobKind, &Position, Has<SurfaceMob>)>();
    for (kind, position, surface) in mobs.iter(world) {
        let at = position.0.floor().as_ivec3();
        let (mx, mz) = world_to_chunk_coords(at.x, at.z);
        if (mx - cx).abs() > SPAWN_CENSUS_RADIUS_CHUNKS
            || (mz - cz).abs() > SPAWN_CENSUS_RADIUS_CHUNKS
        {
            continue;
        }
        let actor = &kind.0.identifier;
        let pool = usize::from(surface);
        if let Some(category) = rules.category(actor) {
            census.base[pool][category.index()] += 1;
        }
        *census.types[pool].entry(Arc::clone(actor)).or_default() += 1;
    }
    census
}

/// Spawn one herd member when its native class's spawn check passes and its
/// body does not overlap block collision.
fn spawn_one(
    world: &mut World,
    rules: &NaturalSpawnRules,
    census: &mut Census,
    target: &SpawnTarget,
    position: DVec3,
    surface: bool,
    spawned: &mut Vec<Entity>,
) {
    let SpawnTarget::Mob {
        actor,
        class,
        immune_to_wither,
        event,
    } = target
    else {
        return;
    };
    let (class, immune_to_wither) = (*class, *immune_to_wither);
    let feet = position.floor().as_ivec3();
    // On the surface of a swamp it needs no slime chunk.
    let class = if class == SpawnClass::Slime
        && surface
        && world.resource_scope(|world, mut random: Mut<EntityRandom>| {
            super::spawn_check::in_swamp(world, feet, &mut random.0)
        }) {
        SpawnClass::Mob
    } else {
        class
    };
    if !rules
        .native_blocks
        .allows(world, class, immune_to_wither, feet)
    {
        return;
    }
    let reference = ActorReference {
        identifier: Arc::clone(actor),
        event: event.clone(),
    };
    let mob = match spawn_mob_as(world, &reference, position, 0.0, SpawnCause::Spawned) {
        Ok(mob) => mob,
        Err(error) => {
            tracing::warn!(%actor, %error, "natural spawn failed");
            return;
        }
    };
    let obstructed = world.get::<PhysicsBody>(mob).is_some_and(|body| {
        collides_with_blocks(world, Aabb::from_feet(position, body.width, body.height))
    });
    if obstructed {
        world.despawn(mob);
        return;
    }
    if surface {
        world.entity_mut(mob).insert(SurfaceMob);
    }
    let pool = usize::from(surface);
    if let Some(category) = rules.category(actor) {
        census.base[pool][category.index()] += 1;
    }
    *census.types[pool].entry(Arc::clone(actor)).or_default() += 1;
    spawned.push(mob);
}

/// `initial_event` on the first `initial_event_count` members, `event` on
/// every member from `event_skip_count` on, then the rule's `spawn_event` on
/// all of them.
fn send_herd_events(world: &mut World, herd: &Herd, spawn_event: Option<&str>, spawned: &[Entity]) {
    if herd.event.is_none() && herd.initial_event.is_none() && spawn_event.is_none() {
        return;
    }
    for (index, &mob) in spawned.iter().enumerate() {
        if index < herd.initial_event_count
            && let Some(name) = &herd.initial_event
        {
            fire(world, mob, name);
        }
        if index >= herd.event_skip_count
            && let Some(name) = &herd.event
        {
            fire(world, mob, name);
        }
        if let Some(name) = spawn_event {
            fire(world, mob, name);
        }
    }
    crate::entity::definition::apply_pending_definitions(world);
    for &mob in spawned {
        crate::entity::mob::derive_entity(world, mob);
    }
}

/// Run an event the mob defines (undefined events do nothing).
fn fire(world: &mut World, mob: Entity, name: &str) {
    let Some(handle) = world
        .get::<MobKind>(mob)
        .and_then(|kind| kind.0.events.event(name))
    else {
        return;
    };
    if let Err(error) = events::fire_event(world, mob, &handle, None) {
        tracing::warn!(event = name, %error, "herd event failed");
    }
}

fn chunk_at(world: &World, pos: IVec3) -> Option<&ChunkData> {
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    world.get::<ChunkData>(world.resource::<ChunkManager>().get_by_coords(cx, cz)?)
}

pub(super) fn biome_at(world: &World, pos: IVec3) -> Option<u32> {
    let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
    chunk_at(world, pos)?.inner.biome_at(x, y, z)
}

pub(super) fn random_int(world: &mut World, bound: i32) -> i32 {
    world
        .resource_mut::<EntityRandom>()
        .0
        .gen_range(0..bound.max(1))
}
