//! Sniffer eggs: a placed egg cracks twice and then hatches a snifflet, in
//! 20 minutes, or 10 on moss or pale moss.
//!
//! An egg waits in [`EggTicks`] for its next crack: a third of the time plus up
//! to [`SPREAD`] ticks, drawn anew at every crack. What is under it counts when
//! the wait begins. The cracks are in the block's state, which the chunk keeps;
//! the wait is not saved. It goes on while the chunk is not loaded, and an egg
//! whose time came then cracks once it is back; only after a restart does an
//! egg wait its crack out again, from the load of its chunk ([`note_loaded`]).
//!
//! The times are the Minecraft Wiki's, which gives them for Java Edition; the
//! wiki and the packs give no time for Bedrock Edition. The thirds and the
//! spread are Java Edition's.
//!
//! **Cost.** Each egg waits once; a server tick runs at most [`MAX_TICKS`]. A
//! chunk that loads is searched only in the sections whose palette lists an
//! egg.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::RangeInclusive;
use std::sync::LazyLock;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

use crate::ecs::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::blocks::set_block;
use crate::world::ecs::{
    BlockChanged, ChunkData, ChunkManager, ChunkStateFlags, world_to_chunk_coords,
};

/// Ticks of one of the three cracks, off and on moss.
const CRACK_TICKS: u64 = 8000;
const MOSS_CRACK_TICKS: u64 = 4000;
const SPREAD: u64 = 300;
/// The most eggs one server tick cracks (a safety limit).
const MAX_TICKS: usize = 16;
/// How long an egg in a chunk that does not tick waits before it asks again.
const ASLEEP_TICKS: u64 = 200;
/// The states of an egg, whole first.
const CRACKS: [&str; 3] = ["no_cracks", "cracked", "max_cracked"];
const CRACKED_STATE: &str = "cracked_state";

const SNIFFER: &str = "minecraft:sniffer";
const CRACK_SOUND: &str = "block.sniffer_egg.crack";
const HATCH_SOUND: &str = "block.sniffer_egg.hatch";

static EGG: LazyLock<&'static BlockEntry> = LazyLock::new(|| {
    BlockRegistry::vanilla()
        .get(BlockId::SNIFFER_EGG.0)
        .expect("a vanilla block")
});

fn states() -> RangeInclusive<u32> {
    EGG.min_state_id..=EGG.max_state_id
}

/// Eggs waiting for their next crack.
#[derive(Resource, Debug, Default)]
pub(crate) struct EggTicks {
    due: BTreeMap<u64, Vec<IVec3>>,
    /// When each waiting egg cracks; an entry of `due` that says otherwise is
    /// of an egg that is gone.
    waiting: HashMap<IVec3, u64>,
    /// Eggs whose time came while their chunk was not loaded.
    overdue: HashSet<IVec3>,
    /// Eggs placed, cracked or loaded since the last tick: their wait begins
    /// or goes on with the next one.
    fresh: Vec<IVec3>,
}

impl EggTicks {
    fn schedule(&mut self, pos: IVec3, at: u64) {
        self.waiting.insert(pos, at);
        self.due.entry(at).or_default().push(pos);
    }

    /// Take at most `limit` of the eggs due at `now`.
    fn take(&mut self, now: u64, limit: usize) -> Vec<IVec3> {
        let mut taken = Vec::new();
        while taken.len() < limit
            && let Some(mut first) = self.due.first_entry()
            && *first.key() <= now
        {
            let at = *first.key();
            let Some(pos) = first.get_mut().pop() else {
                first.remove();
                continue;
            };
            if self.waiting.get(&pos) == Some(&at) {
                self.waiting.remove(&pos);
                taken.push(pos);
            }
        }
        taken
    }

    #[cfg(test)]
    pub(crate) fn due_at(&self, pos: IVec3) -> Option<u64> {
        self.waiting.get(&pos).copied()
    }
}

/// Observer: an egg that is placed or cracks waits for its next crack; one
/// that goes waits no more.
pub(crate) fn note_egg(changed: On<BlockChanged>, mut ticks: ResMut<EggTicks>) {
    let event = changed.event();
    let is_egg = states().contains(&event.new_block);
    if is_egg || !ticks.waiting.is_empty() {
        ticks.waiting.remove(&event.block_pos);
    }
    if is_egg {
        ticks.fresh.push(event.block_pos);
    }
}

/// Observer: the eggs of a chunk that loads wait for their next crack.
pub(crate) fn note_loaded(
    add: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    mut ticks: ResMut<EggTicks>,
) {
    let Ok(chunk) = chunks.get(add.entity).map(|chunk| &chunk.inner) else {
        return;
    };
    let is_egg = |state: u32| states().contains(&state);
    for section in chunk.section_y_indices().map(i32::from) {
        if !chunk.section_may_hold(section, is_egg) {
            continue;
        }
        for y in section * 16..section * 16 + 16 {
            for (x, z) in (0u8..16).flat_map(|x| (0u8..16).map(move |z| (x, z))) {
                if is_egg(chunk.get_block(x, y as i16, z)) {
                    let corner = IVec3::new(chunk.x * 16, y, chunk.z * 16);
                    ticks
                        .fresh
                        .push(corner + IVec3::new(i32::from(x), 0, i32::from(z)));
                }
            }
        }
    }
}

/// Have the egg at `pos` wait a full crack.
fn wait(world: &mut World, pos: IVec3) {
    let below = world
        .block_at(pos - IVec3::Y)
        .and_then(|state| world.registry().block_id(state));
    let ticks = match below {
        Some(BlockId::MOSS_BLOCK | BlockId::PALE_MOSS_BLOCK) => MOSS_CRACK_TICKS,
        _ => CRACK_TICKS,
    };
    let spread = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(0..SPREAD);
    let now = world.resource::<TickCounter>().current;
    world
        .resource_mut::<EggTicks>()
        .schedule(pos, now + ticks + spread);
}

/// Have the egg at `pos` wait, unless it does or is gone. One whose time came
/// while it was away has waited enough.
fn resume(world: &mut World, pos: IVec3) {
    let is_egg = world
        .block_at(pos)
        .is_some_and(|state| states().contains(&state));
    let now = world.resource::<TickCounter>().current;
    let mut ticks = world.resource_mut::<EggTicks>();
    let overdue = ticks.overdue.remove(&pos);
    if !is_egg || ticks.waiting.contains_key(&pos) {
        return;
    }
    if overdue {
        ticks.schedule(pos, now);
    } else {
        wait(world, pos);
    }
}

/// System (exclusive: edits chunks): crack and hatch the eggs whose time has
/// come.
pub(crate) fn tick_eggs(world: &mut World) {
    let now = world.resource::<TickCounter>().current;
    for pos in std::mem::take(&mut world.resource_mut::<EggTicks>().fresh) {
        resume(world, pos);
    }
    for pos in world.resource_mut::<EggTicks>().take(now, MAX_TICKS) {
        let Some(state) = world.block_at(pos) else {
            world.resource_mut::<EggTicks>().overdue.insert(pos);
            continue;
        };
        if !states().contains(&state) {
            continue;
        }
        let (x, z) = world_to_chunk_coords(pos.x, pos.z);
        let ticks = world
            .get_resource::<ChunkManager>()
            .and_then(|chunks| chunks.get_by_coords(x, z))
            .and_then(|chunk| world.get::<ChunkStateFlags>(chunk))
            .is_some_and(ChunkStateFlags::is_ticking);
        if ticks {
            crack(world, pos, state);
        } else {
            world
                .resource_mut::<EggTicks>()
                .schedule(pos, now + ASLEEP_TICKS);
        }
    }
}

/// The egg `state` at `pos` cracks one step; the third hatches it.
fn crack(world: &mut World, pos: IVec3, state: u32) {
    let cracks = match EGG.state_value(state, CRACKED_STATE) {
        Some(StateValue::Str(name)) => CRACKS.iter().position(|crack| *crack == name),
        _ => None,
    };
    let next = cracks
        .and_then(|cracks| CRACKS.get(cracks + 1).copied())
        .and_then(|name| EGG.with_state_value(state, CRACKED_STATE, StateValue::Str(name)));
    let centre = pos.as_dvec3() + DVec3::splat(0.5);
    let Some(next) = next else {
        hatch(world, pos, centre);
        return;
    };
    play_level_sound(world, None, centre, CRACK_SOUND, -1);
    set_block(world, pos, next, false);
}

fn hatch(world: &mut World, pos: IVec3, centre: DVec3) {
    play_level_sound(world, None, centre, HATCH_SOUND, -1);
    set_block(world, pos, BlockId::AIR.0, false);
    let yaw = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(0.0f32..360.0);
    let feet = pos.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    if let Err(error) = spawn_mob(world, SNIFFER, feet, yaw, SpawnCause::Born) {
        tracing::warn!(%error, "a sniffer egg could not hatch");
    }
}
