//! Vibrations: what blocks, items, players and mobs do that sculk sensors,
//! shriekers, wardens and allays hear.
//!
//! **Emitting** is one line where something happens: [`by_actor`] for what an
//! actor does where it stands, [`at_block`] for what happens at a block, both
//! with somebody to blame when there is one ([`caused_by`]). Doors, gates,
//! switches and plates need no line: [`watch_blocks`] hears them from the
//! block change, and [`movement`] watches steps, strokes, wing beats and
//! landings. Where no listener is within a chunk, an event costs the look at
//! nine chunk columns and is dropped.
//!
//! **Listening**: the sculk blocks of loaded chunks and the mobs with
//! `minecraft:vibration_listener` are kept by chunk column, so an event asks
//! only the listeners around it. A new listener needs an arm in two places:
//! what it wants to hear ([`Ear::wants`]) and what it does
//! ([`Ear::hears`]). Mobs have theirs in `mob::life::hearing`.
//!
//! **Travelling**: [`tick`] hands the events of the last tick to the listeners
//! that are free. Each takes the nearest one that no wool stops ([`muffle`]);
//! of two as near, the higher frequency. It reaches the listener a tick for
//! every block of the way after it happened, the last one begun counting whole,
//! and until then the listener hears nothing else.
//!
//! The travel time is measured: in three circuits of the BDS 1.26.51 sweeps a
//! block that broke 6 blocks from a sensor set it off 6 ticks later, in a
//! fourth a piston 6.08 blocks away did after 7, and a repeater, a lamp and blocks set by a plugin beside one did not
//! (`mob/tests/sculk.rs`). The rest is Java Edition's.

mod event;
mod movement;
mod muffle;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use zuri_nbt::{NBTTag, tag};

pub(crate) use event::GameEvent;
pub(crate) use movement::emit_movement;

use super::sculk::{self, Sculk, SculkKind};
use super::types::BlockRegistryResource;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{GameMode, PhysicsBody, Player, PlayerState, Position};
use crate::entity::mob::components::deliver::VibrationListener;
use crate::entity::mob::components::vibration::VibrationDamper;
use crate::entity::mob::life::hearing;
use crate::entity::mob::state::Dead;
use crate::entity::projectile::ProjectileFlight;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::world::chunk::{MIN_Y, SUBCHUNK_COUNT};
use crate::world::ecs::{BlockChanged, ChunkData, world_to_chunk_coords};

/// How far the best listener hears, in blocks: calibrated sensors and mobs.
const FARTHEST: i32 = 16;
/// Events kept in a tick; more go unheard. A bound of ours: 100 players and
/// 1,000 mobs that all step in one tick stay below it.
const MOST_EVENTS: usize = 4096;
/// Bounds of ours on looking for wool in a tick: a listener looks towards this
/// many blocks, nearest first, the listeners of a chunk column together this
/// often, and all of them this often. The one of a chunk keeps many listeners
/// behind wool in one place from making the others deaf.
const MOST_TRIED: usize = 8;
const MOST_LINES_IN_CHUNK: usize = 64;
const MOST_LINES: usize = 4096;
/// `LevelEventGeneric` of a vibration on its way (public protocol
/// documentation: `ParticlesVibrationSignal`). What it carries is not captured.
const VIBRATION_SIGNAL: i32 = 2027;

/// Something that happened, and who did it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Vibration {
    pub event: GameEvent,
    pub at: DVec3,
    pub source: Option<Entity>,
}

/// A vibration that reached its listener.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Heard {
    pub vibration: Vibration,
    /// Who shot the projectile that made it. It may be gone by now.
    pub shooter: Option<Entity>,
    /// How far it came, in blocks.
    pub distance: f64,
}

/// A vibration nobody has listened to yet.
#[derive(Debug, Clone, Copy)]
struct Emitted {
    tick: u64,
    vibration: Vibration,
    shooter: Option<Entity>,
}

/// What a listener listens for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Attention {
    /// A sensor: everything, or one frequency.
    Sensor(Option<u8>),
    Shrieker,
    /// A mob decides by itself (`mob::life::hearing`).
    Mob,
}

/// Who listens. Ordered, so that a tick has one order of events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Ear {
    Block([i32; 3]),
    Mob(Entity),
}

impl Ear {
    /// Whether it listens at all: a sensor at rest, a shrieker that is still.
    fn is_free(self, world: &World) -> bool {
        match self {
            Self::Block(pos) => sculk::is_free(world, IVec3::from_array(pos)),
            Self::Mob(_) => true,
        }
    }

    /// What it listens for now, worked out once for all it could hear.
    fn attention(self, world: &mut World) -> Option<Attention> {
        match self {
            Self::Block(pos) => sculk::attention(world, IVec3::from_array(pos)),
            Self::Mob(_) => Some(Attention::Mob),
        }
    }

    /// Whether it takes `vibration`, paying `attention`.
    fn wants(self, world: &World, attention: Attention, vibration: &Vibration) -> bool {
        match (self, attention) {
            (Self::Mob(mob), _) => hearing::wants(world, mob, vibration),
            (Self::Block(pos), attention) => {
                sculk::wants(world, IVec3::from_array(pos), attention, vibration)
            }
        }
    }

    /// What it took has arrived.
    fn hears(self, world: &mut World, heard: Heard) {
        match self {
            Self::Block(pos) => sculk::hears(world, IVec3::from_array(pos), heard),
            Self::Mob(mob) => hearing::hears(world, mob, heard),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Travelling {
    due: u64,
    heard: Heard,
}

type Column = (i32, i32);

/// The listeners of the loaded chunks, what happened since they last listened
/// and what is on its way to them.
#[derive(Resource, Debug, Default)]
pub(crate) struct Vibrations {
    blocks: HashMap<Column, HashMap<IVec3, SculkKind>>,
    /// As of the last [`tick`].
    mobs: HashMap<Column, Vec<(Entity, DVec3)>>,
    emitted: Vec<Emitted>,
    /// Said once a tick is enough.
    said: HashSet<(GameEvent, IVec3, Option<Entity>)>,
    travelling: BTreeMap<Ear, Travelling>,
    /// Whom to blame for the blocks that change now ([`caused_by`]).
    doer: Option<Entity>,
}

/// The chunk columns a listener within `reach` blocks of `at` can be in.
fn columns(at: DVec3, reach: i32) -> impl Iterator<Item = Column> {
    let at = at.floor().as_ivec3();
    let low = world_to_chunk_coords(at.x.saturating_sub(reach), at.z.saturating_sub(reach));
    let high = world_to_chunk_coords(at.x.saturating_add(reach), at.z.saturating_add(reach));
    (low.0..=high.0).flat_map(move |x| (low.1..=high.1).map(move |z| (x, z)))
}

impl Vibrations {
    /// Whether nobody listens in the chunk columns around `at`.
    fn is_silent(&self, at: DVec3) -> bool {
        (self.blocks.is_empty() && self.mobs.is_empty())
            || !columns(at, FARTHEST)
                .any(|column| self.blocks.contains_key(&column) || self.mobs.contains_key(&column))
    }

    fn push(&mut self, emitted: Emitted) {
        let vibration = emitted.vibration;
        let at = vibration.at.floor().as_ivec3();
        if self.emitted.len() < MOST_EVENTS
            && self.said.insert((vibration.event, at, vibration.source))
        {
            self.emitted.push(emitted);
        }
    }

    /// The sculk blocks of `wanted` within `reach` blocks of `at`, nearest
    /// first.
    pub(super) fn blocks_near(&self, at: DVec3, reach: i32, wanted: SculkKind) -> Vec<IVec3> {
        let from = at.floor().as_ivec3();
        let mut near: Vec<(i32, IVec3)> = columns(at, reach)
            .filter_map(|column| self.blocks.get(&column))
            .flatten()
            .filter(|(_, kind)| **kind == wanted)
            .map(|(pos, _)| ((*pos - from).length_squared(), *pos))
            .filter(|(distance, _)| *distance <= reach * reach)
            .collect();
        near.sort_by_key(|(distance, pos)| (*distance, pos.to_array()));
        near.into_iter().map(|(_, pos)| pos).collect()
    }
}

/// Add what listening needs to a server's world.
pub(super) fn install(world: &mut World) {
    world.init_resource::<Vibrations>();
    world.init_resource::<Sculk>();
    world.add_observer(watch_blocks);
    world.add_observer(watch_chunks);
    world.add_observer(forget_chunks);
}

/// Whether nobody ever hears `event` from `source`: a spectator, a warden, or
/// somebody who sneaks.
fn goes_unheard(world: &World, source: Entity, event: GameEvent) -> bool {
    world.get::<GameMode>(source) == Some(&GameMode::Spectator)
        || world.get::<VibrationDamper>(source).is_some()
        || (event.is_hushed_by_sneaking()
            && world
                .get::<PlayerState>(source)
                .is_some_and(|state| state.sneaking))
}

/// Whether somebody could hear `event` from `source`.
pub(super) fn is_audible(world: &World, source: Entity, event: GameEvent) -> bool {
    !goes_unheard(world, source, event)
}

/// `vibration` happens, on or to the block `block` when it has to do with one.
pub(crate) fn emit(world: &mut World, vibration: Vibration, block: Option<u32>) {
    let heard = vibration.at.is_finite()
        && world
            .get_resource::<Vibrations>()
            .is_some_and(|ears| !ears.is_silent(vibration.at));
    if !heard || block.is_some_and(|state| muffle::dampens(world, state)) {
        return;
    }
    let source = vibration
        .source
        .or_else(|| world.get_resource::<Vibrations>()?.doer);
    if source.is_some_and(|source| goes_unheard(world, source, vibration.event)) {
        return;
    }
    let shooter = source
        .and_then(|source| world.get::<ProjectileFlight>(source))
        .and_then(|flight| flight.owner);
    let emitted = Emitted {
        tick: now(world),
        vibration: Vibration {
            source,
            ..vibration
        },
        shooter,
    };
    if let Some(mut ears) = world.get_resource_mut::<Vibrations>() {
        ears.push(emitted);
    }
}

/// `actor` does `event` where it stands.
pub(crate) fn by_actor(world: &mut World, actor: Entity, event: GameEvent) {
    let Some(at) = world.get::<Position>(actor).map(|position| position.0) else {
        return;
    };
    let at = if world.get::<Player>(actor).is_some() {
        at - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT
    } else {
        at
    };
    let source = Some(actor);
    emit(world, Vibration { event, at, source }, None);
}

/// `event` happens at the block `pos`; `source` did it, if anybody.
pub(crate) fn at_block(world: &mut World, pos: IVec3, event: GameEvent, source: Option<Entity>) {
    let at = centre(pos);
    emit(world, Vibration { event, at, source }, None);
}

/// The block `state` at `pos` is placed or broken: wool makes no noise.
pub(crate) fn to_block(
    world: &mut World,
    pos: IVec3,
    state: u32,
    event: GameEvent,
    source: Option<Entity>,
) {
    let at = centre(pos);
    emit(world, Vibration { event, at, source }, Some(state));
}

/// Do `act`; `doer` is to blame for the vibrations of what it changes.
pub(crate) fn caused_by<T>(
    world: &mut World,
    doer: Entity,
    act: impl FnOnce(&mut World) -> T,
) -> T {
    let before = world
        .get_resource_mut::<Vibrations>()
        .and_then(|mut ears| ears.doer.replace(doer));
    let done = act(world);
    if let Some(mut ears) = world.get_resource_mut::<Vibrations>() {
        ears.doer = before;
    }
    done
}

pub(super) fn centre(pos: IVec3) -> DVec3 {
    pos.as_dvec3() + DVec3::splat(0.5)
}

pub(super) fn now(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current)
}

/// The sound a block makes by turning from `old` to `new`: doors, gates and
/// trapdoors open and close, levers, buttons, hooks and plates go on and off.
fn turned(block: &BlockEntry, old: u32, new: u32) -> Option<GameEvent> {
    let on = |state, property| match block.state_value(state, property) {
        Some(StateValue::Byte(value)) => Some(value != 0),
        Some(StateValue::Int(value)) => Some(value != 0),
        _ => None,
    };
    let id = block.string_id.as_str();
    let (property, begins, ends) = if block.block_id() == BlockId::LEVER {
        (
            "open_bit",
            GameEvent::BlockActivate,
            GameEvent::BlockDeactivate,
        )
    } else if block.state_value(new, "open_bit").is_some() {
        // A barrel's lid is its container's to tell.
        if block.block_id() == BlockId::BARREL {
            return None;
        }
        ("open_bit", GameEvent::BlockOpen, GameEvent::BlockClose)
    } else {
        let property = if id.ends_with("_button") {
            "button_pressed_bit"
        } else if id.ends_with("_pressure_plate") {
            "redstone_signal"
        } else if block.block_id() == BlockId::TRIPWIRE_HOOK {
            "powered_bit"
        } else {
            return None;
        };
        (
            property,
            GameEvent::BlockActivate,
            GameEvent::BlockDeactivate,
        )
    };
    match (on(old, property)?, on(new, property)?) {
        (false, true) => Some(begins),
        (true, false) => Some(ends),
        _ => None,
    }
}

/// Observer: sculk blocks set and gone, and blocks that turn ([`turned`]).
fn watch_blocks(
    changed: On<BlockChanged>,
    registry: Option<Res<BlockRegistryResource>>,
    tick: Option<Res<TickCounter>>,
    mut ears: ResMut<Vibrations>,
    mut sculk: ResMut<Sculk>,
) {
    let Some(registry) = registry else {
        return;
    };
    let change = changed.event();
    let pos = change.block_pos;
    let block = |state| registry.0.get_by_runtime_id(state);
    let (Some(old), Some(new)) = (block(change.old_block), block(change.new_block)) else {
        return;
    };
    let column = world_to_chunk_coords(pos.x, pos.z);
    let kind = SculkKind::of(new.block_id());
    if kind != SculkKind::of(old.block_id()) {
        sculk.forget(|other| other == pos);
        if let Some(kind) = kind {
            ears.blocks.entry(column).or_default().insert(pos, kind);
        } else if let Some(blocks) = ears.blocks.get_mut(&column) {
            blocks.remove(&pos);
            if blocks.is_empty() {
                ears.blocks.remove(&column);
            }
        }
    }
    let at = centre(pos);
    if old.id == new.id
        && !ears.is_silent(at)
        && let Some(event) = turned(new, change.old_block, change.new_block)
    {
        let source = ears.doer;
        let tick = tick.map_or(0, |tick| tick.current);
        ears.push(Emitted {
            tick,
            vibration: Vibration { event, at, source },
            shooter: None,
        });
    }
}

/// Observer: the sculk blocks of a chunk that loads. Only the sections whose
/// palette names one are searched.
fn watch_chunks(
    added: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    registry: Option<Res<BlockRegistryResource>>,
    mut ears: ResMut<Vibrations>,
    mut sculk: ResMut<Sculk>,
) {
    let (Ok(chunk), Some(registry)) = (chunks.get(added.entity), registry) else {
        return;
    };
    let kind = |state| registry.0.block_id(state).and_then(SculkKind::of);
    let chunk = &chunk.inner;
    let mut found = HashMap::new();
    for bottom in (MIN_Y..MIN_Y + i32::from(SUBCHUNK_COUNT) * 16).step_by(16) {
        if !chunk.section_may_contain(bottom, |state| kind(state).is_some()) {
            continue;
        }
        for cell in 0..16 * 16 * 16 {
            let (x, y, z) = (cell & 15, bottom + (cell >> 8), (cell >> 4) & 15);
            if let Some(kind) = kind(chunk.get_block(x as u8, y as i16, z as u8)) {
                let pos = IVec3::new(chunk.x * 16 + x, y, chunk.z * 16 + z);
                found.insert(pos, kind);
                sculk.wake(pos);
            }
        }
    }
    if !found.is_empty() {
        ears.blocks.insert((chunk.x, chunk.z), found);
    }
}

/// Observer: a chunk that unloads takes its listeners along.
fn forget_chunks(
    removed: On<Remove, ChunkData>,
    chunks: Query<&ChunkData>,
    mut ears: ResMut<Vibrations>,
    mut sculk: ResMut<Sculk>,
) {
    if let Ok(chunk) = chunks.get(removed.entity) {
        let column = (chunk.inner.x, chunk.inner.z);
        if ears.blocks.remove(&column).is_some() {
            sculk.forget(|pos| world_to_chunk_coords(pos.x, pos.z) == column);
        }
    }
}

type ListeningMobs = (With<VibrationListener>, Without<Dead>);

/// One event a listener may take.
struct Candidate {
    distance: f64,
    emitted: Emitted,
}

/// System (exclusive: edits chunks), before the circuit steps: the events of
/// the last tick find their listeners, what arrives is heard, and the sculk
/// blocks move on.
pub(crate) fn tick(
    world: &mut World,
    mobs: &mut QueryState<(Entity, &Position, &PhysicsBody), ListeningMobs>,
) {
    let now = now(world);
    let mut listening: HashMap<Column, Vec<(Entity, DVec3)>> = HashMap::new();
    for (mob, position, body) in mobs.iter(world) {
        let ear = position.0 + DVec3::Y * (body.height * 0.5);
        let cell = ear.floor().as_ivec3();
        listening
            .entry(world_to_chunk_coords(cell.x, cell.z))
            .or_default()
            .push((mob, ear));
    }
    let events = {
        let Some(mut ears) = world.get_resource_mut::<Vibrations>() else {
            return;
        };
        ears.mobs = listening;
        ears.said.clear();
        let emitted = std::mem::take(&mut ears.emitted);
        let (events, early): (Vec<_>, Vec<_>) =
            emitted.into_iter().partition(|emitted| emitted.tick < now);
        ears.emitted = early;
        events
    };
    if !events.is_empty() {
        send_off(world, &events);
    }
    let arrived: Vec<(Ear, Heard)> = {
        let mut ears = world.resource_mut::<Vibrations>();
        let due: Vec<Ear> = ears
            .travelling
            .iter()
            .filter(|(_, travelling)| travelling.due <= now)
            .map(|(ear, _)| *ear)
            .collect();
        due.into_iter()
            .filter_map(|ear| Some((ear, ears.travelling.remove(&ear)?.heard)))
            .collect()
    };
    for (ear, heard) in arrived {
        ear.hears(world, heard);
    }
    sculk::tick(world);
}

/// A listener in reach of something, and what it could take.
struct Listener {
    at: DVec3,
    /// Whether it takes anything at all now.
    free: bool,
    candidates: Vec<Candidate>,
}

/// Every free listener takes the event it wants most of `events`.
fn send_off(world: &mut World, events: &[Emitted]) {
    // Who could hear what, before anybody is asked.
    let mut reached: BTreeMap<Ear, Listener> = BTreeMap::new();
    {
        let ears = world.resource::<Vibrations>();
        for &emitted in events {
            let vibration = emitted.vibration;
            let from = vibration.at.floor().as_ivec3();
            let mut reach = |ear: Ear, at: DVec3, range: i32| {
                let apart = at.floor().as_ivec3() - from;
                if apart.length_squared() > range * range {
                    return;
                }
                let listener = reached.entry(ear).or_insert_with(|| Listener {
                    at,
                    free: !ears.travelling.contains_key(&ear) && ear.is_free(world),
                    candidates: Vec::new(),
                });
                if listener.free {
                    listener.candidates.push(Candidate {
                        distance: vibration.at.distance(at),
                        emitted,
                    });
                }
            };
            for column in columns(vibration.at, FARTHEST) {
                for (pos, kind) in ears.blocks.get(&column).into_iter().flatten() {
                    if let Some(range) = kind.hearing() {
                        reach(Ear::Block(pos.to_array()), centre(*pos), range);
                    }
                }
                for &(mob, at) in ears.mobs.get(&column).into_iter().flatten() {
                    reach(Ear::Mob(mob), at, FARTHEST);
                }
            }
        }
    }
    let mut listeners: Vec<(Ear, Listener)> = reached
        .into_iter()
        .filter(|(_, listener)| listener.free)
        .collect();
    let first = first_served(now(world), listeners.len());
    listeners.rotate_left(first);
    let mut budget = Budget::default();
    for (ear, listener) in listeners {
        take(world, ear, listener, &mut budget);
    }
}

/// Which of `listeners` listeners is served first at `tick`: another one every
/// tick, spread over all of them, so that whoever the bounds leave out has its
/// turn soon.
fn first_served(tick: u64, listeners: usize) -> usize {
    let spread = tick.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
    (spread % listeners.max(1) as u64) as usize
}

/// The looks for wool of a tick.
#[derive(Default)]
struct Budget {
    all: usize,
    columns: HashMap<Column, usize>,
}

impl Budget {
    /// Whether a listener at `at` may look once more.
    fn spend(&mut self, at: DVec3) -> bool {
        let cell = at.floor().as_ivec3();
        let column = self
            .columns
            .entry(world_to_chunk_coords(cell.x, cell.z))
            .or_default();
        if self.all == MOST_LINES || *column == MOST_LINES_IN_CHUNK {
            return false;
        }
        self.all += 1;
        *column += 1;
        true
    }
}

/// `ear` takes the event it wants most of those that reach it.
fn take(world: &mut World, ear: Ear, listener: Listener, budget: &mut Budget) {
    let Listener {
        at, mut candidates, ..
    } = listener;
    let Some(attention) = ear.attention(world) else {
        return;
    };
    candidates.retain(|candidate| ear.wants(world, attention, &candidate.emitted.vibration));
    candidates.sort_by(|a, b| {
        let frequency = |candidate: &Candidate| candidate.emitted.vibration.event.frequency();
        a.distance
            .total_cmp(&b.distance)
            .then_with(|| frequency(b).cmp(&frequency(a)))
    });
    // The blocks wool keeps from it: whatever else happened there is no louder.
    let mut kept_out: Vec<IVec3> = Vec::new();
    let mut taken = None;
    for candidate in candidates {
        let from = candidate.emitted.vibration.at;
        let cell = from.floor().as_ivec3();
        if kept_out.contains(&cell) {
            continue;
        }
        if kept_out.len() == MOST_TRIED || !budget.spend(at) {
            break;
        }
        if muffle::muffled(world, from, at) {
            kept_out.push(cell);
        } else {
            taken = Some(candidate);
            break;
        }
    }
    let Some(Candidate { distance, emitted }) = taken else {
        return;
    };
    let ticks = travel_ticks(distance);
    show(world, emitted.vibration.at, at, ticks);
    let travelling = Travelling {
        due: emitted.tick + ticks,
        heard: Heard {
            vibration: emitted.vibration,
            shooter: emitted.shooter,
            distance,
        },
    };
    let mut ears = world.resource_mut::<Vibrations>();
    ears.travelling.insert(ear, travelling);
}

/// Ticks a vibration takes over `distance` blocks: one for each block it
/// begins. Measured on BDS 1.26.51: 6 for 6 blocks, 7 for the 6.08 to a piston.
fn travel_ticks(distance: f64) -> u64 {
    (distance.ceil() as u64).max(1)
}

/// Show a vibration that takes `ticks` ticks from `from` to `to`.
fn show(world: &World, from: DVec3, to: DVec3, ticks: u64) {
    let point = |at: DVec3| {
        NBTTag::Compound(
            tag::Compound::builder()
                .with_string("type", "vec3")
                .with_float("x", at.x as f32)
                .with_float("y", at.y as f32)
                .with_float("z", at.z as f32)
                .build(),
        )
    };
    let mut fields = HashMap::new();
    fields.insert("origin".to_owned(), point(from));
    fields.insert("target".to_owned(), point(to));
    fields.insert(
        "timeToLive".to_owned(),
        NBTTag::Float((ticks as f32 / 20.0).into()),
    );
    let fields = tag::Compound(fields);
    crate::entity::mob::net::sound::level_event_generic(world, from, VIBRATION_SIGNAL, fields);
}
