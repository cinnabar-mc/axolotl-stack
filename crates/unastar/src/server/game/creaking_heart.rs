//! Creaking hearts: the block between two pale oak logs that wakes at night,
//! calls one creaking and keeps it.
//!
//! What the creaking does is its definition's: it crumbles by day, away from
//! its heart ([`is_bound`]) and farther than 34 blocks from it, stands still
//! while a player looks at it, and takes no damage. Here is the heart's part:
//!
//! - With a pale oak log lying along its axis on both ends a heart is `awake` in the
//!   hours the creaking lives (its definition's: after 12600, up to 23400) and `dormant`
//!   in the others; without them it is `uprooted`. All of them turn on the tick the hour
//!   does, and look at their logs with every [`LOOKS`] ticks.
//! - An awake heart that finds it has no creaking calls one with its next look, while a
//!   player is near, unless the world is peaceful or `doMobSpawning` is off.
//! - A player's hit on the creaking makes the heart ooze: two or three resin
//!   clumps on one of the logs around it, once in [`QUIET_TICKS`].
//!   Its clients see and hear a trail from the one to the other ([`trail`]).
//! - A comparator reads how near its creaking is: 15 beside it, 0 without one or 32
//!   blocks away. One the world grew itself gives 20 to 24 experience when it is broken
//!   (`block_drops`).
//! - A broken heart's creaking twitches and falls apart.
//!
//! A heart has one creaking at most. The creaking remembers its heart (its
//! saved home), the heart remembers nothing: a loaded heart waits
//! [`SETTLE_TICKS`] for its creaking to load as well, and one that turns up
//! after the heart called another is not bound and crumbles.
//!
//! Measured on BDS 1.26.71 (`docs/research/trial-mobs-bds-1.26.71.md`): the hours, the
//! logs, 121 calls, 32 oozings, the comparator at 34 distances and the trail's packets.
//! Not measured: how many places a call tries and how far up and down it looks, that
//! resin grows farther out than on the first log, and the wait of a loaded heart.

use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use rand::seq::SliceRandom;
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::{NBTTag, tag};

use super::block_update::support::{Face, multiface_bits};
use super::blocks::{layer_at, set_block, show_layer, store_layer};
use super::types::{BlockRegistryResource, block_network_ids};
use crate::ecs::TickCounter;
use crate::entity::components::{GameMode, Player, Position};
use crate::entity::mob::components::{Home, SelfEvent};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::net::sound::{
    body_centre, level_event, level_event_generic, play_level_sound,
};
use crate::entity::mob::state::Dead;
use crate::entity::mob::{ActorReference, MobKind, SpawnCause, spawn_mob_as};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::registry::block::{BlockId, StateValue};
use crate::registry::collision::Aabb;
use crate::world::Chunk;
use crate::world::chunk::blocks::WATER;
use crate::world::ecs::{BlockChanged, ChunkData};
use crate::world::rules::{Difficulty, GameRules, WorldTime};

/// Ticks between two looks of a heart at itself, drawn anew each time: 22 to 46 passed
/// between the end of a creaking and the next call, 33.7 on average, which is what is
/// left of one wait and all of another.
const LOOKS: RangeInclusive<u64> = 20..=24;
/// Ticks a loaded heart waits for the creaking it had.
const SETTLE_TICKS: u64 = 30;
/// Hearts looked at in a tick; the others wait. A safety cap of ours.
const CHECKS_PER_TICK: usize = 256;
/// The hours a creaking lives: after the first, up to the second.
const NIGHT: (i64, i64) = (12_600, 23_400);
/// How near a player's feet must be to the corner of a heart's block for it to call its
/// creaking, and where that appears: tries, blocks across and blocks up and down.
const PLAYER_RANGE: f64 = 32.0;
const CALL_TRIES: u32 = 5;
const CALL_ACROSS: i32 = 16;
const CALL_UP: i32 = 8;
/// The creaking's box.
const CREAKING_BOX: (f64, f64) = (0.9, 2.7);
/// Ticks after oozing in which another hit brings no more resin.
const QUIET_TICKS: u64 = 100;
/// Clumps of one oozing, and how far over the logs they spread: logs away from
/// the heart, and logs looked at.
const CLUMPS: (u32, u32) = (2, 3);
const OOZE_STEPS: u32 = 2;
const OOZE_LOGS: usize = 64;

/// How far a creaking is heard by a comparator.
const HEARD: f64 = 32.0;
/// `LevelEvent` of the trail between a heart and its creaking. The hit sends one with 20
/// particles at the heart, and the next [`TRAIL_SHOWN`] ticks one each with one at both.
const TRAIL: i32 = 9816;
const TRAIL_PARTICLES: i32 = 20;
const TRAIL_SHOWN: u32 = 50;
/// The trail is heard every [`TRAIL_BEAT`] ticks for so many, ever nearer to the heart: from
/// a fifth of the way on.
const TRAIL_TICKS: u32 = 100;
const TRAIL_BEAT: u32 = 10;
const TRAIL_STARTS: f64 = 0.2;
/// `LevelEvent` of a mob a block brings, with the creaking's box: one wide, three high.
const BROUGHT: i32 = 2004;
const BROUGHT_BOX: i32 = 1 | 3 << 8;

const CREAKING: &str = "minecraft:creaking";
const CALLED: &str = "minecraft:entity_spawned_by_creaking_heart";
const ENDS: &str = "minecraft:start_twitching";
const CALL_SOUND: &str = "creaking_heart_spawn";
const HEART: &str = "minecraft:creaking_heart";
const HEART_STATE: &str = "creaking_heart_state";
const AXIS: &str = "pillar_axis";

const FACES: [Face; 6] = [
    Face::Down,
    Face::Up,
    Face::North,
    Face::South,
    Face::West,
    Face::East,
];

/// What a creaking tells its heart (`execute_event_on_home_block`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeartEvent {
    Crumbling,
    HurtByPlayer,
}

impl HeartEvent {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "minecraft:on_spawned_creaking_crumbling" => Some(Self::Crumbling),
            "minecraft:on_spawned_creaking_damaged_by_player" => Some(Self::HurtByPlayer),
            _ => None,
        }
    }
}

/// The hearts of the loaded chunks.
#[derive(Resource, Debug, Default)]
pub(crate) struct CreakingHearts {
    hearts: HashMap<IVec3, Heart>,
    /// The creakings whose heart broke this tick.
    orphans: Vec<Entity>,
    /// Whether it was night when the hearts were last ticked.
    night: Option<bool>,
}

#[derive(Debug, Default)]
struct Heart {
    /// The tick it looks at itself again.
    due: u64,
    /// Ticks until it may call a creaking.
    settle: u64,
    creaking: Option<Entity>,
    /// It had none at its last look.
    missed: bool,
    /// The tick from which a hit makes it ooze again.
    oozes_from: u64,
    /// A hit made it ooze: the resin comes with the next tick.
    oozes: bool,
    /// Ticks its trail still runs.
    trail: u32,
}

/// Add what creaking hearts need to a server's world.
pub(super) fn install(world: &mut World) {
    world.init_resource::<CreakingHearts>();
    world.add_observer(watch_blocks);
    world.add_observer(watch_chunks);
}

/// Observer: hearts placed and broken.
fn watch_blocks(
    changed: On<BlockChanged>,
    blocks: Option<Res<BlockRegistryResource>>,
    mut hearts: ResMut<CreakingHearts>,
) {
    let Some(blocks) = blocks else {
        return;
    };
    let change = changed.event();
    let is_heart = |state| blocks.0.block_id(state) == Some(BlockId::CREAKING_HEART);
    match (is_heart(change.old_block), is_heart(change.new_block)) {
        (false, true) => {
            hearts.hearts.insert(change.block_pos, Heart::default());
        }
        (true, false) => {
            let broken = hearts.hearts.remove(&change.block_pos);
            hearts
                .orphans
                .extend(broken.and_then(|heart| heart.creaking));
        }
        _ => {}
    }
}

/// Observer: the hearts of a chunk that loads. Only the sections whose palette
/// names a heart are searched.
fn watch_chunks(
    added: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    blocks: Option<Res<BlockRegistryResource>>,
    mut hearts: ResMut<CreakingHearts>,
) {
    let (Ok(chunk), Some(blocks)) = (chunks.get(added.entity), blocks) else {
        return;
    };
    let Some(heart) = blocks.0.get_by_name(HEART) else {
        return;
    };
    let states = heart.min_state_id..=heart.max_state_id;
    let chunk = &chunk.inner;
    for base in Chunk::STORAGE.step_by(16) {
        if !chunk.section_may_contain(base, |state| states.contains(&state)) {
            continue;
        }
        for cell in 0..16 * 16 * 16 {
            let (x, y, z) = (cell & 15, base + (cell >> 8), (cell >> 4) & 15);
            if states.contains(&chunk.get_block(x as u8, y as i16, z as u8)) {
                let pos = IVec3::new(chunk.x * 16 + x, y, chunk.z * 16 + z);
                hearts.hearts.entry(pos).or_insert(Heart {
                    settle: SETTLE_TICKS,
                    ..Heart::default()
                });
            }
        }
    }
}

/// The block a creaking's heart is in: a creaking has a home only when a heart
/// called it.
fn heart_of(world: &World, creaking: Entity) -> Option<IVec3> {
    let kind = world.get::<MobKind>(creaking)?;
    let home = world.get::<Home>(creaking)?;
    (kind.0.actor_type == Some(ActorType::Creaking)).then(|| home.0.floor().as_ivec3())
}

/// `is_bound_to_creaking_heart`: the heart `creaking` came from still stands and
/// has no other. While the heart's chunk is not loaded nobody knows better.
pub(crate) fn is_bound(world: &World, creaking: Entity) -> bool {
    let Some(pos) = heart_of(world, creaking) else {
        return false;
    };
    let heart = world
        .get_resource::<CreakingHearts>()
        .and_then(|hearts| hearts.hearts.get(&pos));
    match heart {
        Some(heart) => heart.creaking == Some(creaking),
        None => world.block_at(pos).is_none(),
    }
}

/// A creaking tells its heart what happened to it.
pub(crate) fn home_event(world: &mut World, creaking: Entity, event: HeartEvent) {
    let Some(pos) = heart_of(world, creaking) else {
        return;
    };
    let now = world.resource::<TickCounter>().current;
    let Some(mut hearts) = world.get_resource_mut::<CreakingHearts>() else {
        return;
    };
    let Some(heart) = hearts
        .hearts
        .get_mut(&pos)
        .filter(|heart| heart.creaking == Some(creaking))
    else {
        return;
    };
    match event {
        HeartEvent::Crumbling => heart.creaking = None,
        HeartEvent::HurtByPlayer if now >= heart.oozes_from => {
            heart.oozes_from = now + QUIET_TICKS;
            heart.oozes = true;
            heart.trail = TRAIL_TICKS;
            trail(world, creaking, pos, (0, TRAIL_PARTICLES));
        }
        HeartEvent::HurtByPlayer => {}
    }
}

/// What a comparator reads from the heart at `pos`; `None` for another block.
pub(crate) fn comparator_signal(world: &World, pos: IVec3) -> Option<u8> {
    let heart = world
        .get_resource::<CreakingHearts>()?
        .hearts
        .get(&pos)?
        .creaking;
    let near = heart
        .and_then(|creaking| world.get::<Position>(creaking))
        .map_or(HEARD, |at| at.0.distance(foot(pos)).min(HEARD));
    Some(15 - (near / HEARD * 15.0).floor() as u8)
}

/// The middle of the bottom of the block at `pos`: distances to a heart end there.
fn foot(pos: IVec3) -> DVec3 {
    pos.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)
}

/// Particles between `creaking`, which was hit, and its heart at `pos`: so many at the
/// creaking and at the heart.
fn trail(world: &World, creaking: Entity, pos: IVec3, (there, here): (i32, i32)) {
    let Some(at) = body_centre(world, creaking) else {
        return;
    };
    let heart = pos.as_dvec3();
    let mut fields = tag::Compound::default();
    for (key, amount) in [("CreakingAmount", there), ("HeartAmount", here)] {
        fields.0.insert(key.into(), NBTTag::Int(tag::Int(amount)));
    }
    for (key, place) in [
        ("CreakingX", at.x),
        ("CreakingY", at.y),
        ("CreakingZ", at.z),
        ("HeartX", heart.x),
        ("HeartY", heart.y),
        ("HeartZ", heart.z),
    ] {
        let place = NBTTag::Float(tag::Float(place as f32));
        fields.0.insert(key.into(), place);
    }
    level_event_generic(world, at, TRAIL, fields);
}

/// The trail of the heart at `pos` with `left` ticks to go. The sound's data says how far
/// it has come: -1000 at the creaking, 1000 at the heart.
fn run_trail(world: &World, creaking: Entity, pos: IVec3, left: u32) {
    let run = TRAIL_TICKS - left;
    if run < TRAIL_SHOWN {
        trail(world, creaking, pos, (1, 1));
    }
    if run.is_multiple_of(TRAIL_BEAT)
        && let Some(from) = body_centre(world, creaking)
    {
        let way = TRAIL_STARTS + (1.0 - TRAIL_STARTS) * f64::from(run) / f64::from(TRAIL_TICKS);
        let at = from.lerp(pos.as_dvec3() + 0.5, way);
        let far = ((2.0 * way - 1.0) as f32 * 1000.0) as i32;
        play_level_sound(world, None, at, "block.creaking_heart.trail", far);
    }
}

type Creakings = (Entity, &'static Home, &'static MobKind);

/// System (exclusive, `EntityLogicSet`, before the environment sensors ask
/// [`is_bound`]): the hearts of this tick.
pub(crate) fn tick_hearts(world: &mut World, creakings: &mut QueryState<Creakings, Without<Dead>>) {
    let orphans = std::mem::take(&mut world.resource_mut::<CreakingHearts>().orphans);
    for creaking in orphans {
        if world.get_entity(creaking).is_ok() && world.get::<Dead>(creaking).is_none() {
            let ends = SelfEvent(Arc::from(ENDS));
            fire_named(world, creaking, &ends, None, "creaking_heart");
        }
    }
    if world.resource::<CreakingHearts>().hearts.is_empty() {
        return;
    }
    let owned: HashMap<Entity, IVec3> = creakings
        .iter(world)
        .filter(|(_, _, kind)| kind.0.actor_type == Some(ActorType::Creaking))
        .map(|(creaking, home, _)| (creaking, home.0.floor().as_ivec3()))
        .collect();
    let now = world.resource::<TickCounter>().current;
    let mut hearts = world.resource_mut::<CreakingHearts>();
    for heart in hearts.hearts.values_mut() {
        heart.settle = heart.settle.saturating_sub(1);
        heart.creaking = heart.creaking.filter(|known| owned.contains_key(known));
    }
    for (&creaking, pos) in &owned {
        if let Some(heart) = hearts.hearts.get_mut(pos) {
            heart.creaking.get_or_insert(creaking);
        }
    }
    let mut wet = Vec::new();
    let mut trails = Vec::new();
    for (&pos, heart) in &mut hearts.hearts {
        if std::mem::take(&mut heart.oozes) {
            wet.push(pos);
        }
        let Some(creaking) = heart.creaking.filter(|_| heart.trail > 0) else {
            heart.trail = 0;
            continue;
        };
        trails.push((creaking, pos, heart.trail));
        heart.trail -= 1;
    }
    for pos in wet {
        ooze(world, pos);
    }
    for (creaking, pos, left) in trails {
        run_trail(world, creaking, pos, left);
    }
    let night = is_night(world);
    let wait = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(LOOKS);
    let mut hearts = world.resource_mut::<CreakingHearts>();
    if hearts.night.replace(night).is_some_and(|was| was != night) {
        // The hour turns every loaded heart on its own tick, as on BDS, which is no look
        // of theirs. So this pass goes over CHECKS_PER_TICK on purpose, twice a day.
        let all: Vec<IVec3> = hearts.hearts.keys().copied().collect();
        for pos in all {
            settle_state(world, pos);
        }
        hearts = world.resource_mut::<CreakingHearts>();
    }
    let due: Vec<(IVec3, bool)> = hearts
        .hearts
        .iter_mut()
        .filter(|(_, heart)| now >= heart.due)
        .take(CHECKS_PER_TICK)
        .map(|(&pos, heart)| {
            heart.due = now + wait;
            let alone = heart.creaking.is_none() && heart.settle == 0;
            let calls = alone && heart.missed;
            heart.missed = alone;
            (pos, calls)
        })
        .collect();
    for (pos, alone) in due {
        let Some(awake) = settle_state(world, pos) else {
            // Its chunk is gone.
            world.resource_mut::<CreakingHearts>().hearts.remove(&pos);
            continue;
        };
        if !(awake && alone) {
            continue;
        }
        if let Some(creaking) = call_creaking(world, pos)
            && let Some(heart) = world.resource_mut::<CreakingHearts>().hearts.get_mut(&pos)
        {
            heart.creaking = Some(creaking);
            // However soon this one goes, the heart has to miss it first.
            heart.missed = false;
        }
    }
}

/// Whether it is the creaking's time of the day.
pub(super) fn is_night(world: &World) -> bool {
    let hour = world.resource::<WorldTime>().time_of_day();
    hour > NIGHT.0 && hour <= NIGHT.1
}

/// Whether the block at `pos` is a pale oak log of any kind; with `axis`, one
/// that lies along it.
fn is_log(world: &World, pos: IVec3, axis: Option<StateValue>) -> bool {
    let Some(state) = world.block_at(pos) else {
        return false;
    };
    world
        .registry()
        .get_by_runtime_id(state)
        .is_some_and(|block| {
            matches!(
                block.block_id(),
                BlockId::PALE_OAK_LOG
                    | BlockId::PALE_OAK_WOOD
                    | BlockId::STRIPPED_PALE_OAK_LOG
                    | BlockId::STRIPPED_PALE_OAK_WOOD
            ) && (axis.is_none() || block.state_value(state, AXIS) == axis)
        })
}

/// Give the heart at `pos` the state its logs and the hour ask for; whether it
/// is awake. `None` when no loaded heart is there.
fn settle_state(world: &mut World, pos: IVec3) -> Option<bool> {
    let state = world.block_at(pos)?;
    let registry = world.registry();
    let block = registry
        .get_by_runtime_id(state)
        .filter(|block| block.block_id() == BlockId::CREAKING_HEART)?;
    let axis = block.state_value(state, AXIS)?;
    let along = match axis {
        StateValue::Str("x") => IVec3::X,
        StateValue::Str("z") => IVec3::Z,
        _ => IVec3::Y,
    };
    let rooted = [pos + along, pos - along]
        .into_iter()
        .all(|end| is_log(world, end, Some(axis)));
    let name = match (rooted, is_night(world)) {
        (false, _) => "uprooted",
        (true, false) => "dormant",
        (true, true) => "awake",
    };
    let wanted = block.with_state_value(state, HEART_STATE, StateValue::Str(name))?;
    if wanted != state {
        set_block(world, pos, wanted, false);
    }
    Some(rooted && is_night(world))
}

/// A creaking near the heart at `pos`, if a player is near and there is room.
fn call_creaking(world: &mut World, pos: IVec3) -> Option<Entity> {
    let spawns = world.resource::<GameRules>().do_mob_spawning
        && world.get_resource::<Difficulty>() != Some(&Difficulty::Peaceful);
    let centre = pos.as_dvec3() + DVec3::splat(0.5);
    let corner = pos.as_dvec3();
    let mut players = world.query_filtered::<(&Position, Option<&GameMode>), With<Player>>();
    let watched = players.iter(world).any(|(eyes, mode)| {
        let feet = eyes.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
        mode != Some(&GameMode::Spectator) && feet.distance(corner) <= PLAYER_RANGE
    });
    if !spawns || !watched {
        return None;
    }
    let feet = (0..CALL_TRIES).find_map(|_| {
        let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
        let mut across = || rng.gen_range(-CALL_ACROSS..=CALL_ACROSS);
        let column = pos + IVec3::new(across(), 0, across());
        room_at(world, column)
    })?;
    let reference = ActorReference {
        identifier: Arc::from(CREAKING),
        event: Some(Arc::from(CALLED)),
    };
    let creaking = match spawn_mob_as(world, &reference, feet, 0.0, SpawnCause::Spawned) {
        Ok(creaking) => creaking,
        Err(error) => {
            tracing::warn!(%error, "a creaking heart could not call its creaking");
            return None;
        }
    };
    world.entity_mut(creaking).insert(Home(centre));
    let place = feet.floor();
    level_event(world, place, BROUGHT, BROUGHT_BOX);
    play_level_sound(world, Some(creaking), place, CALL_SOUND, -1);
    if let Some(state) = world.block_at(pos) {
        let block = block_network_ids(world).to_wire(state) as i32;
        play_level_sound(world, None, corner, CALL_SOUND, block);
    }
    Some(creaking)
}

/// The highest place in the column of `at` a creaking fits on.
fn room_at(world: &World, at: IVec3) -> Option<DVec3> {
    let (width, height) = CREAKING_BOX;
    (-CALL_UP..=CALL_UP).rev().find_map(|up| {
        let floor = at + IVec3::Y * (up - 1);
        let feet = (at + IVec3::Y * up).as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
        let ground = Aabb::from_feet(feet - DVec3::Y * 0.1, width, 0.1);
        let leaves = world
            .registry()
            .get_by_runtime_id(world.block_at(floor)?)
            .is_none_or(|block| block.string_id.ends_with("_leaves"));
        (!leaves
            && collides_with_blocks(world, ground)
            && !collides_with_blocks(world, Aabb::from_feet(feet, width, height)))
        .then_some(feet)
    })
}

/// Resin comes out of the logs around the heart at `pos`: the order of the sides is drawn
/// once, so all of it comes to the same log while that has room.
fn ooze(world: &mut World, pos: IVec3) {
    let mut faces = FACES;
    faces.shuffle(&mut world.get_resource_or_init::<EntityRandom>().0);
    let (least, most) = CLUMPS;
    let clumps = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(least..=most);
    for _ in 0..clumps {
        let Some((at, clump)) = clump_place(world, pos, &faces) else {
            return;
        };
        let is_source = |state| state == Some(*WATER);
        let wet = is_source(world.block_at(at)) || is_source(layer_at(world, at));
        set_block(world, at, clump, false);
        // The water it came into stays around it.
        if wet && let Some(chunk) = store_layer(world, at, *WATER) {
            show_layer(world, chunk, at);
        }
        let block = block_network_ids(world).to_wire(clump) as i32;
        play_level_sound(world, None, at.as_dvec3(), "place", block);
    }
}

/// The nearest log around the heart with a free side, both in the order of `faces`:
/// where the next clump goes and what it is.
fn clump_place(world: &World, heart: IVec3, faces: &[Face; 6]) -> Option<(IVec3, u32)> {
    let mut reached = vec![(heart, 0)];
    let mut seen = HashSet::from([heart]);
    let mut next = 0;
    while let Some(&(at, steps)) = reached.get(next) {
        next += 1;
        if at != heart {
            let clump = faces.iter().find_map(|&side| {
                let cell = at + side.offset();
                Some((cell, clump_on(world, cell, side.opposite())?))
            });
            if clump.is_some() {
                return clump;
            }
        }
        if steps == OOZE_STEPS {
            continue;
        }
        for &side in faces {
            let log = at + side.offset();
            if seen.len() < OOZE_LOGS && is_log(world, log, None) && seen.insert(log) {
                reached.push((log, steps + 1));
            }
        }
    }
    None
}

/// The resin clump in `cell` with one more face, on its side `holder`; `None`
/// where there is no room.
fn clump_on(world: &World, cell: IVec3, holder: Face) -> Option<u32> {
    let registry = world.registry();
    let state = world.block_at(cell)?;
    let block = registry.get_by_runtime_id(state)?;
    let resin = registry.get_by_name("minecraft:resin_clump")?;
    let (property, bits) = multiface_bits(resin)?;
    let (_, bit) = bits.iter().find(|(face, _)| *face == holder)?;
    let has = match block.block_id() {
        BlockId::AIR => 0,
        _ if state == *WATER => 0,
        BlockId::RESIN_CLUMP => match resin.state_value(state, property)? {
            StateValue::Int(has) => has,
            _ => return None,
        },
        _ => return None,
    };
    if has & bit != 0 {
        return None;
    }
    resin.with_state_value(resin.default_state_id, property, StateValue::Int(has | bit))
}
