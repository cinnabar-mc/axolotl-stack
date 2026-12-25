//! Blocks that give their power to who is near: beacons ([`beacon`]) and
//! conduits ([`conduit`]).
//!
//! Neither waits for anything to happen beside it: each looks at the blocks
//! around it every few seconds, and gives what they earn to the players in
//! reach for longer than that. [`PowerBlocks`] holds the loaded ones in the
//! order of their next look: those placed or broken, by [`BlockChanged`], and
//! those of a chunk that loads.
//!
//! **Cost.** A tick with nothing due reads the head of a queue. A tick runs at
//! most [`LOOKS_PER_TICK`] looks, the longest overdue first, so a floor of
//! beacons makes them slower and not the server. A look reads some hundred
//! blocks at most, and only one that gives power goes through the players.

use std::collections::{BTreeSet, HashMap};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::types::BlockRegistryResource;
use crate::ecs::TickCounter;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{GameMode, Player, Position};
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::player_life::Dead;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::BlockId;
use crate::world::ecs::{BlockChanged, ChunkData};

pub(crate) mod beacon;
pub(crate) mod conduit;

/// The most looks of one server tick (a safety limit).
const LOOKS_PER_TICK: usize = 64;

/// A loaded beacon or conduit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Power {
    /// The tick of its next look.
    due: u64,
    /// Whether it worked at its last look; `None` before the first one after
    /// its chunk loaded, which makes no sound.
    works: Option<bool>,
    /// The monster a conduit attacks.
    prey: Option<Entity>,
}

/// The beacons and conduits of the loaded chunks.
#[derive(Resource, Debug, Default)]
pub(crate) struct PowerBlocks {
    blocks: HashMap<IVec3, Power>,
    /// The same by the tick of the next look.
    queue: BTreeSet<(u64, [i32; 3])>,
}

impl PowerBlocks {
    fn set(&mut self, pos: IVec3, power: Power) {
        self.remove(pos);
        self.blocks.insert(pos, power);
        self.queue.insert((power.due, pos.to_array()));
    }

    fn remove(&mut self, pos: IVec3) {
        if let Some(power) = self.blocks.remove(&pos) {
            self.queue.remove(&(power.due, pos.to_array()));
        }
    }

    /// Let the block at `pos` look at the next tick.
    fn wake(&mut self, pos: IVec3) {
        if let Some(power) = self.blocks.get(&pos).copied() {
            self.set(pos, Power { due: 0, ..power });
        }
    }

    /// Take out at most [`LOOKS_PER_TICK`] blocks due at `now`.
    fn take_due(&mut self, now: u64) -> Vec<(IVec3, Power)> {
        let mut due = Vec::new();
        while due.len() < LOOKS_PER_TICK
            && let Some(&(at, pos)) = self.queue.first()
            && at <= now
        {
            let pos = IVec3::from_array(pos);
            due.extend(self.blocks.get(&pos).map(|power| (pos, *power)));
            self.remove(pos);
        }
        due
    }
}

/// Add what beacons and conduits need to a server's world.
pub(super) fn install(world: &mut World) {
    world.init_resource::<PowerBlocks>();
    world.add_observer(watch_blocks);
    world.add_observer(watch_chunks);
}

fn gives_power(registry: &BlockRegistry, state: u32) -> bool {
    matches!(
        registry.block_id(state),
        Some(BlockId::BEACON | BlockId::CONDUIT)
    )
}

/// Observer: beacons and conduits placed and broken. A waterlogged change
/// keeps the block and its next look.
fn watch_blocks(
    changed: On<BlockChanged>,
    registry: Option<Res<BlockRegistryResource>>,
    mut powers: ResMut<PowerBlocks>,
) {
    let Some(registry) = registry else {
        return;
    };
    let change = changed.event();
    if registry.0.block_id(change.old_block) == registry.0.block_id(change.new_block) {
        return;
    }
    if gives_power(&registry.0, change.new_block) {
        let placed = Power {
            due: 0,
            works: Some(false),
            prey: None,
        };
        powers.set(change.block_pos, placed);
    } else if gives_power(&registry.0, change.old_block) {
        powers.remove(change.block_pos);
    }
}

/// Observer: the beacons and conduits of a chunk that loads. Only the sections
/// whose palette names one are searched.
fn watch_chunks(
    added: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    registry: Option<Res<BlockRegistryResource>>,
    mut powers: ResMut<PowerBlocks>,
) {
    let (Ok(chunk), Some(registry)) = (chunks.get(added.entity), registry) else {
        return;
    };
    let chunk = &chunk.inner;
    for base in chunk.block_bounds().step_by(16) {
        if !chunk.section_may_contain(base, |state| gives_power(&registry.0, state)) {
            continue;
        }
        for cell in 0..16 * 16 * 16 {
            let (x, y, z) = (cell & 15, base + (cell >> 8), (cell >> 4) & 15);
            if gives_power(&registry.0, chunk.get_block(x as u8, y as i16, z as u8)) {
                let pos = IVec3::new(chunk.x * 16 + x, y, chunk.z * 16 + z);
                let loaded = Power {
                    due: 0,
                    works: None,
                    prey: None,
                };
                powers.set(pos, loaded);
            }
        }
    }
}

/// System (exclusive, `EntityLogicSet`, after the blocks of this tick
/// changed): the beacons and conduits whose time has come look around.
pub(crate) fn tick_power_blocks(world: &mut World) {
    let now = world.resource::<TickCounter>().current;
    let due = world.resource_mut::<PowerBlocks>().take_due(now);
    for (
        pos,
        Power {
            works: worked,
            mut prey,
            ..
        },
    ) in due
    {
        let kind = world
            .block_at(pos)
            .and_then(|state| world.registry().block_id(state));
        let (wait, works, sounds) = match kind {
            Some(BlockId::BEACON) => (beacon::INTERVAL, beacon::look(world, pos), beacon::SOUNDS),
            Some(BlockId::CONDUIT) => (
                conduit::INTERVAL,
                conduit::look(world, pos, &mut prey),
                conduit::SOUNDS,
            ),
            // Its chunk is gone.
            _ => continue,
        };
        let sound = match (worked, works) {
            (Some(false), true) => Some(sounds.starts),
            (Some(true), false) => Some(sounds.ends),
            (_, true) => Some(sounds.works),
            _ => None,
        };
        if let Some(sound) = sound {
            sound_at(world, pos, sound);
        }
        let next = Power {
            due: now + wait,
            works: Some(works),
            prey,
        };
        world.resource_mut::<PowerBlocks>().set(pos, next);
    }
}

/// The sounds of a block that begins, goes on and stops giving power.
struct Sounds {
    starts: &'static str,
    works: &'static str,
    ends: &'static str,
}

fn sound_at(world: &World, pos: IVec3, sound: &str) {
    play_level_sound(world, None, centre(pos), sound, -1);
}

fn centre(pos: IVec3) -> DVec3 {
    pos.as_dvec3() + DVec3::splat(0.5)
}

/// The players that live and take part, with their feet.
fn players(world: &mut World) -> Vec<(Entity, DVec3)> {
    type Alive = (With<Player>, Without<Dead>);
    let mut players = world.query_filtered::<(Entity, &Position, Option<&GameMode>), Alive>();
    players
        .iter(world)
        .filter(|(_, _, mode)| *mode != Some(&GameMode::Spectator))
        .map(|(player, eyes, _)| (player, eyes.0 - DVec3::Y * PLAYER_EYE_HEIGHT))
        .collect()
}
