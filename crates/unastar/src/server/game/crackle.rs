//! Lit campfires and furnaces crackle.
//!
//! Recorded from BDS 1.26.51 (`tools/bds-sweep/technical/scenarios`):
//!
//! - A lit campfire, with or without food on it: `block.campfire.crackle` 0.2 blocks
//!   over its corner's height in the middle of the block, at random, on average every
//!   52 ticks (`order_campfire`: 600 crackles of 37 campfires, one tick to 233 ticks
//!   between two). That is a chance of one in 50 a tick.
//! - A lit furnace: `block.furnace.lit` in its middle, 21 to 97 ticks after the last
//!   (`distance`, `away`: 60 waits), never sooner: every 20 to 100 ticks.
//!
//! Provisional: a soul campfire crackles as a campfire. Whether a blast furnace and a
//! smoker sound by themselves is not recorded; they are silent.
//!
//! The fires of a chunk are looked for once a second, among its blocks: one that a
//! command or a structure set has no block actor here. A tick costs no more than the
//! fires there are, [`MOST`] in a chunk.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

use crate::ecs::TickCounter;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::world::ecs::{ChunkData, ChunkManager, ChunkStateFlags, ChunkViewers};

/// Ticks between two looks for the fires of a chunk.
const LOOK_TICKS: u64 = 20;
/// A campfire crackles in one of this many ticks.
const CAMPFIRE_ONE_IN: u32 = 50;
/// The ticks between two crackles of a furnace.
const FURNACE_WAIT: std::ops::RangeInclusive<u64> = 20..=100;

/// The most fires of a chunk that are heard: a limit of ours.
const MOST: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fire {
    Campfire,
    /// A furnace, and the tick it is heard next.
    Furnace(u64),
}

/// The fires of the chunks somebody sees. It has random numbers of its own: nothing
/// in the game depends on them.
#[derive(Resource)]
pub(super) struct Fires {
    random: StdRng,
    /// By chunk, in the order the random numbers are drawn.
    burning: BTreeMap<(i32, i32), Vec<(IVec3, Fire)>>,
}

impl Default for Fires {
    fn default() -> Self {
        Self {
            random: StdRng::from_entropy(),
            burning: BTreeMap::new(),
        }
    }
}

impl Fires {
    pub(super) fn seeded(seed: u64) -> Self {
        Self {
            random: StdRng::seed_from_u64(seed),
            burning: BTreeMap::new(),
        }
    }
}

/// The fire at `pos`, if one burns there.
fn fire_at(world: &World, pos: IVec3) -> Option<Fire> {
    fire_of(world.registry(), world.block_at(pos)?)
}

/// The fire a block of `state` is.
fn fire_of(registry: &BlockRegistry, state: u32) -> Option<Fire> {
    let block = registry.get_by_runtime_id(state)?;
    match block.string_id.as_str() {
        "minecraft:lit_furnace" => Some(Fire::Furnace(0)),
        "minecraft:campfire" | "minecraft:soul_campfire" => {
            let out = block.state_value(state, "extinguished") == Some(StateValue::Byte(1));
            (!out).then_some(Fire::Campfire)
        }
        _ => None,
    }
}

/// System (exclusive): the fires of this tick are heard.
pub(super) fn crackle(world: &mut World) {
    world.get_resource_or_init::<Fires>();
    world.resource_scope(|world, mut fires: Mut<Fires>| burn(world, &mut fires));
}

fn burn(world: &World, fires: &mut Fires) {
    let now = world.resource::<TickCounter>().current;
    let chunks = world.resource::<ChunkManager>();
    let registry = world.registry();
    fires
        .burning
        .retain(|(x, z), _| chunks.contains_coords(*x, *z));
    let turn = |x, z| (i64::from(x) * 7 + i64::from(z)).rem_euclid(LOOK_TICKS as i64) as u64;
    let due = chunks
        .iter()
        .filter(|((x, z), _)| now % LOOK_TICKS == turn(*x, *z));
    let mut due: Vec<_> = due.collect();
    due.sort_unstable_by_key(|(column, _)| *column);
    for ((x, z), chunk) in due {
        let ticks = world
            .get::<ChunkStateFlags>(chunk)
            .is_some_and(ChunkStateFlags::is_ticking);
        let seen = world
            .get::<ChunkViewers>(chunk)
            .is_some_and(|viewers| viewers.iter().next().is_some());
        let data = world.get::<ChunkData>(chunk).filter(|_| ticks && seen);
        let known = fires.burning.remove(&(x, z)).unwrap_or_default();
        let mut found = Vec::new();
        let mut take = |pos: IVec3, state: u32| {
            let Some(fire) = fire_of(registry, state).filter(|_| found.len() < MOST) else {
                return;
            };
            // One that burned already keeps its wait.
            let old = known.iter().find(|(at, _)| *at == pos).map(|(_, old)| *old);
            found.push((
                pos,
                match (fire, old) {
                    (Fire::Campfire, _) => fire,
                    (Fire::Furnace(_), Some(old @ Fire::Furnace(_))) => old,
                    (Fire::Furnace(_), _) => {
                        Fire::Furnace(now + fires.random.gen_range(FURNACE_WAIT))
                    }
                },
            ));
        };
        if let Some(data) = data {
            data.inner
                .for_each_block(|state| fire_of(registry, state).is_some(), &mut take);
        }
        if !found.is_empty() {
            fires.burning.insert((x, z), found);
        }
    }
    let Fires { random, burning } = fires;
    for (pos, fire) in burning.values_mut().flatten() {
        let (sound, height) = match fire {
            Fire::Campfire if random.gen_range(0..CAMPFIRE_ONE_IN) == 0 => {
                ("block.campfire.crackle", 0.2)
            }
            Fire::Furnace(next) if *next <= now => {
                *next = now + random.gen_range(FURNACE_WAIT);
                ("block.furnace.lit", 0.5)
            }
            _ => continue,
        };
        // Put out since the last look.
        if fire_at(world, *pos).is_some() {
            let at = pos.as_dvec3() + DVec3::new(0.5, height, 0.5);
            play_level_sound(world, None, at, sound, -1);
        }
    }
}

#[cfg(test)]
mod tests {
    use jolyne::valentine::McpePacketData;

    use super::*;
    use crate::server::game::capture_replay::Replay;

    /// The ticks in which `sound` was heard at `at`, of `ticks`.
    fn heard(h: &mut Replay, ticks: u64, sound: &str, at: [f32; 3]) -> Vec<u64> {
        let mut heard = Vec::new();
        for tick in 0..ticks {
            h.tick();
            for packet in h.drain() {
                if let McpePacketData::LevelSoundEventPacket(packet) = packet
                    && packet.sound_event == sound
                {
                    let place = packet.position;
                    assert_eq!([place.x, place.y, place.z], at);
                    assert_eq!(packet.data, -1);
                    heard.push(tick);
                }
            }
        }
        heard
    }

    #[test]
    fn a_lit_campfire_crackles_at_random_and_one_put_out_does_not() {
        for block in ["minecraft:campfire", "minecraft:soul_campfire"] {
            let mut h = Replay::new();
            h.world().insert_resource(Fires::seeded(5));
            let at = IVec3::new(4, -60, 0);
            h.set(at, block);
            let sound = "block.campfire.crackle";
            let place = [4.5, -59.8, 0.5];
            let lit = heard(&mut h, 2_000, sound, place).len();
            assert!((20..=65).contains(&lit), "{block}: {lit} crackles");
            let campfire = h.world().registry().get_by_name(block);
            let campfire = campfire.unwrap();
            let out = campfire
                .with_state_value(
                    campfire.default_state_id,
                    "extinguished",
                    StateValue::Byte(1),
                )
                .unwrap();
            crate::server::game::blocks::set_block(h.world(), at, out, false);
            assert!(heard(&mut h, 400, sound, place).is_empty());
        }
    }

    #[test]
    fn a_lit_furnace_is_heard_every_20_to_100_ticks() {
        let mut h = Replay::new();
        let pos = IVec3::new(4, -60, 0);
        h.set(pos, "minecraft:lit_furnace");
        let mut heard = Vec::new();
        for tick in 0..1_000 {
            // Nothing burns in it, so it would go out.
            let state = h.world().registry().get_by_name("minecraft:lit_furnace");
            let state = state.unwrap().default_state_id;
            if !matches!(fire_at(h.world(), pos), Some(Fire::Furnace(_))) {
                crate::server::game::blocks::set_block(h.world(), pos, state, false);
            }
            h.world().resource_mut::<TickCounter>().current += 1;
            crackle(h.world());
            heard.extend(h.drain().into_iter().filter_map(|packet| match packet {
                McpePacketData::LevelSoundEventPacket(packet)
                    if packet.sound_event == "block.furnace.lit" =>
                {
                    Some(tick)
                }
                _ => None,
            }));
        }
        assert!(heard.len() >= 9, "{heard:?}");
        for two in heard.windows(2) {
            let wait: u64 = two[1] - two[0];
            assert!(FURNACE_WAIT.contains(&wait), "{heard:?}");
        }
    }
}
