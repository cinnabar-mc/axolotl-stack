//! Fire blocks: where fire stays, how it ages, burns blocks away and spreads,
//! and what lava sets alight.
//!
//! How readily a block catches fire and burns away is measured for every
//! state ([`unastar_data::fire`]). The rules around those odds are the
//! published ones (Minecraft Wiki, "Fire"), compared with a BDS 1.26.51
//! recording (`testdata/bds-fire.json`): eight fires on bare stone, one on
//! netherrack and two beside a column of planks.
//!
//! - **Staying**: fire needs a full top face below it or a neighbour that can
//!   catch fire. Over soul sand or soul soil it is soul fire, which stays
//!   nowhere else, never ages and never spreads. Fire that loses its place
//!   goes out without particles or drops ([`after_update`]).
//! - **A fire's first tick** is the one it is lit in, the next come every
//!   [`TICK_DELAY`] ticks divided by the `randomTickSpeed`, rounded up; at speed
//!   0 none does anything (`measured/technical/fire_ages_3.json`). With `doFireTick`
//!   off it does nothing either. Otherwise rain may put the fire out; it ages one
//!   step in a third of its ticks; with nothing beside it that burns it goes
//!   out once its age is over 3; at age 15 over a block that does not burn it
//!   goes out in a quarter of its ticks. Then it may burn each neighbour
//!   away, leaving fire or air, and light the air around. On netherrack,
//!   magma, and bedrock with `infiniburn_bit` it never ages or goes out.
//! - An age on its own is not sent to clients: BDS sends none, so a client
//!   only learns the age a fire starts with.
//!
//! **Cost.** Every fire waits in [`FireTicks`] once, and a server tick runs
//! at most [`MAX_TICKS`] of them: a burning forest burns slower instead of
//! stalling the server. Fire burns within the simulation distance only: in a
//! chunk that does not tick it sleeps until the chunk ticks again, so a
//! forest fire never outruns the players. A fire's wait is saved with its
//! chunk (`super::waits`); one of a world saved without it waits again after
//! its next random tick ([`random_tick`]).

use std::collections::{BTreeMap, HashMap};
use std::ops::RangeInclusive;
use std::sync::LazyLock;

use bevy_ecs::prelude::*;
use glam::IVec3;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

use super::block_update::support::{Face, face_covered};
use super::block_update::{NEIGHBOURS, world_changed};
use super::blocks::together::together;
use super::blocks::{set_block, write_block};
use super::random_ticks;
use crate::dimension::portal::PortalWork;
use crate::dimension::{self, FireRule};
use crate::ecs::TickCounter;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockId, StateValue};
use crate::world::ecs::{
    BlockChanged, ChunkData, ChunkManager, ChunkStateFlags, by_itself, world_to_chunk_coords,
    world_to_local_coords,
};
use crate::world::weather::{rule_on, sky};

/// Ticks between two ticks of a fire at `randomTickSpeed` 1.
const TICK_DELAY: RangeInclusive<u64> = 30..=39;
/// The most fires one server tick runs (a safety limit, not BDS's); each
/// reads some 200 blocks. About 4400 fires burn at full speed under it.
const MAX_TICKS: usize = 128;
/// What a fire waits for whose chunk does not tick.
const ASLEEP: u64 = u64::MAX;
/// How often the chunks with sleeping fires are looked at.
const WAKE_INTERVAL: u64 = 20;
/// The highest age.
const MAX_AGE: i32 = 15;
/// Fire with nothing to burn stays up to this age.
const LONELY_AGE: i32 = 3;
/// Burning a neighbour is drawn against these: sideways, and up and down.
const BURN_SIDE: i32 = 300;
const BURN_VERTICAL: i32 = 250;
/// The downfall above which a biome is humid (Java Edition's), and what fire's chance
/// to spread is divided by there (Minecraft Wiki, "Fire").
const HUMID_DOWNFALL: f32 = 0.85;
const HUMID_SPREAD: i32 = 2;

/// The states of the blocks fire deals with (vanilla registry ids).
struct Blocks {
    air: u32,
    fire: RangeInclusive<u32>,
    soul_fire: RangeInclusive<u32>,
    /// Fire states by age.
    by_age: Vec<u32>,
}

static BLOCKS: LazyLock<Blocks> = LazyLock::new(|| {
    let registry = BlockRegistry::vanilla();
    let states = |id: BlockId| {
        let entry = registry.get(id.0).expect("a vanilla block");
        entry.min_state_id..=entry.max_state_id
    };
    let fire = registry.get(BlockId::FIRE.0).expect("a vanilla block");
    Blocks {
        air: BlockId::AIR.0,
        fire: states(BlockId::FIRE),
        soul_fire: states(BlockId::SOUL_FIRE),
        by_age: (0..=MAX_AGE)
            .map(|age| {
                fire.with_state_value(fire.default_state_id, "age", StateValue::Int(age))
                    .expect("fire has an age")
            })
            .collect(),
    }
});

impl Blocks {
    fn with_age(&self, age: i32) -> u32 {
        self.by_age[age.clamp(0, MAX_AGE) as usize]
    }
}

/// The age of the fire `state`; `None` for other blocks (soul fire too).
fn age_of(state: u32) -> Option<i32> {
    if !BLOCKS.fire.contains(&state) {
        return None;
    }
    let age = BLOCKS.by_age.iter().position(|fire| *fire == state)?;
    i32::try_from(age).ok()
}

/// Fires waiting for their tick, each position once.
#[derive(Resource, Debug, Default)]
pub(crate) struct FireTicks {
    due: BTreeMap<u64, Vec<IVec3>>,
    /// Fires whose tick came while their chunk did not tick, by chunk.
    asleep: BTreeMap<(i32, i32), Vec<IVec3>>,
    /// The tick each position in `due` waits for, [`ASLEEP`] for one in `asleep`.
    /// An entry there that says otherwise is left over from a fire that went out.
    waiting: HashMap<IVec3, u64>,
}

impl FireTicks {
    fn schedule(&mut self, pos: IVec3, at: u64) {
        if !self.waiting.contains_key(&pos) {
            self.put(pos, at);
        }
    }

    /// A new fire at `pos` has its first tick `now`, whatever an older one there
    /// still waited for.
    fn light(&mut self, pos: IVec3, now: u64) {
        if self.waiting.get(&pos) != Some(&now) {
            self.put(pos, now);
        }
    }

    fn put(&mut self, pos: IVec3, at: u64) {
        self.waiting.insert(pos, at);
        self.due.entry(at).or_default().push(pos);
    }

    #[cfg(test)]
    pub(crate) fn is_waiting(&self, pos: IVec3) -> bool {
        self.waiting.contains_key(&pos)
    }

    /// Take at most `limit` of the positions due at `now`, longest due first.
    fn take(&mut self, now: u64, limit: usize) -> Vec<IVec3> {
        let mut taken = Vec::new();
        while taken.len() < limit
            && let Some(mut first) = self.due.first_entry()
            && *first.key() <= now
        {
            let at = *first.key();
            let positions = first.get_mut();
            let count = positions.len().min(limit - taken.len());
            for pos in positions.drain(..count) {
                if self.waiting.get(&pos) == Some(&at) {
                    self.waiting.remove(&pos);
                    taken.push(pos);
                }
            }
            if positions.is_empty() {
                first.remove();
            }
        }
        taken
    }
}

/// The fires that wait for their tick, and the ticks until it (`super::waits`). The
/// queues also have the turns of fires that went out, so each block is asked for the
/// one that counts.
pub(super) fn left(world: &World) -> Vec<(IVec3, u64)> {
    let (Some(ticks), Some(now)) = (
        world.get_resource::<FireTicks>(),
        world.get_resource::<TickCounter>(),
    ) else {
        return Vec::new();
    };
    let burns = |pos: IVec3| {
        world
            .block_at(pos)
            .is_some_and(|state| BLOCKS.fire.contains(&state))
    };
    ticks
        .waiting
        .iter()
        .filter(|(pos, _)| burns(**pos))
        .map(|(pos, &at)| match at {
            ASLEEP => (*pos, 1),
            at => (*pos, at.saturating_sub(now.current)),
        })
        .collect()
}

/// Have the fires of a chunk that loaded tick once those ticks are over.
pub(super) fn resume(world: &mut World, waiting: &[(IVec3, u64)]) {
    let Some(now) = world.get_resource::<TickCounter>().map(|now| now.current) else {
        return;
    };
    if let Some(mut fires) = world.get_resource_mut::<FireTicks>() {
        for &(pos, ticks) in waiting {
            fires.schedule(pos, now + ticks);
        }
    }
}

/// Whether the chunk `column` ticks; `None` when it is not loaded.
fn chunk_ticks(world: &World, (x, z): (i32, i32)) -> Option<bool> {
    let chunk = world.get_resource::<ChunkManager>()?.get_by_coords(x, z)?;
    let flags = world.get::<ChunkStateFlags>(chunk);
    Some(flags.is_some_and(ChunkStateFlags::is_ticking))
}

/// Wake the fires of the chunks that tick again and forget those of chunks
/// that were unloaded (a random tick finds them when they come back).
fn wake_sleepers(world: &mut World) {
    let columns: Vec<_> = world
        .resource::<FireTicks>()
        .asleep
        .keys()
        .copied()
        .filter(|column| chunk_ticks(world, *column) != Some(false))
        .collect();
    for column in columns {
        let mut ticks = world.resource_mut::<FireTicks>();
        let mut fires = ticks.asleep.remove(&column).unwrap_or_default();
        fires.retain(|pos| {
            let asleep = ticks.waiting.get(pos) == Some(&ASLEEP);
            if asleep {
                ticks.waiting.remove(pos);
            }
            asleep
        });
        if chunk_ticks(world, column) == Some(true) {
            for pos in fires {
                wait(world, pos);
            }
        }
    }
}

/// The random source of fire, its own: draws must not move those other
/// systems compare with captures.
#[derive(Resource)]
pub(crate) struct FireRandom(pub(crate) StdRng);

impl Default for FireRandom {
    fn default() -> Self {
        Self(StdRng::from_entropy())
    }
}

/// Observer: every way a fire comes to be (flint, commands, explosions,
/// other fire) starts its ticks, and may light a portal
/// ([`crate::dimension::portal`]).
pub(crate) fn note_fire(
    changed: On<BlockChanged>,
    tick: Res<TickCounter>,
    mut ticks: ResMut<FireTicks>,
    mut portals: ResMut<PortalWork>,
) {
    let event = changed.event();
    if BLOCKS.fire.contains(&event.new_block) {
        if BLOCKS.fire.contains(&event.old_block) {
            ticks.schedule(event.block_pos, tick.current);
        } else {
            ticks.light(event.block_pos, tick.current);
        }
        portals.lit(event.block_pos);
    }
}

/// Have the fire at `pos` tick after a fresh delay, unless it already waits.
fn wait(world: &mut World, pos: IVec3) {
    let now = world.resource::<TickCounter>().current;
    let speed = u64::from(random_ticks::tick_speed(world)).max(1);
    let delay = world.resource_mut::<FireRandom>().0.gen_range(TICK_DELAY);
    let delay = delay.div_ceil(speed);
    world.resource_mut::<FireTicks>().schedule(pos, now + delay);
}

fn block_id(blocks: &impl BlockSource, pos: IVec3) -> Option<BlockId> {
    blocks.registry().block_id(blocks.block_at(pos)?)
}

fn catch(blocks: &impl BlockSource, pos: IVec3) -> i32 {
    blocks
        .block_at(pos)
        .map_or(0, |state| i32::from(unastar_data::fire::of(state).catch))
}

fn beside_fuel(blocks: &impl BlockSource, pos: IVec3) -> bool {
    NEIGHBOURS.iter().any(|side| catch(blocks, pos + *side) > 0)
}

fn on_full_top(blocks: &impl BlockSource, pos: IVec3) -> bool {
    blocks
        .block_at(pos - IVec3::Y)
        .is_some_and(|below| face_covered(below, Face::Up, [0.0, 1.0, 0.0, 1.0]))
}

fn on_soul(blocks: &impl BlockSource, pos: IVec3) -> bool {
    matches!(
        block_id(blocks, pos - IVec3::Y),
        Some(BlockId::SOUL_SAND | BlockId::SOUL_SOIL)
    )
}

/// The state a fire of `age` has at `pos`: soul fire on its blocks, else
/// fire; `None` where fire cannot stay.
fn fire_at(blocks: &impl BlockSource, pos: IVec3, age: i32) -> Option<u32> {
    // Above and below the build range the world reads as air.
    if !blocks.build_range().contains(&pos.y) {
        return None;
    }
    if on_soul(blocks, pos) {
        Some(*BLOCKS.soul_fire.start())
    } else {
        (on_full_top(blocks, pos) || beside_fuel(blocks, pos)).then(|| BLOCKS.with_age(age))
    }
}

/// What the fire or soul fire `state` at `pos` becomes when something beside
/// it changed: itself, the other fire, or air. `None` for any other block.
pub(crate) fn after_update(blocks: &impl BlockSource, pos: IVec3, state: u32) -> Option<u32> {
    if let Some(age) = age_of(state) {
        return Some(fire_at(blocks, pos, age).unwrap_or(BLOCKS.air));
    }
    BLOCKS.soul_fire.contains(&state).then(|| {
        if on_soul(blocks, pos) {
            state
        } else {
            BLOCKS.air
        }
    })
}

/// Light a new fire in the air at `pos` if fire can stay there.
pub(crate) fn light(world: &mut World, pos: IVec3) {
    if world.block_at(pos) == Some(BLOCKS.air)
        && let Some(fire) = fire_at(world, pos, 0)
    {
        set_block(world, pos, fire, false);
    }
}

/// A player hit the face `face` of the block at `pos`: fire beyond that face
/// goes out with a hiss (BDS 1.26.51, `punch_*` in the recording).
pub(crate) fn punch(world: &mut World, pos: IVec3, face: i32) {
    let Some(side) = usize::try_from(face)
        .ok()
        .and_then(|face| NEIGHBOURS.get(face))
    else {
        return;
    };
    let at = pos + *side;
    let burning = world
        .block_at(at)
        .is_some_and(|state| BLOCKS.fire.contains(&state) || BLOCKS.soul_fire.contains(&state));
    if burning {
        let centre = at.as_dvec3() + glam::DVec3::splat(0.5);
        crate::entity::mob::net::sound::play_level_sound(
            world,
            None,
            centre,
            "extinguish.fire",
            -1,
        );
        set_block(world, at, BLOCKS.air, false);
    }
}

/// System (exclusive: edits chunks): run the fires whose tick has come.
pub(crate) fn tick_fires(world: &mut World) {
    by_itself(world, |world| together(world, run_due_fires));
}

fn run_due_fires(world: &mut World) {
    let now = world.resource::<TickCounter>().current;
    if now.is_multiple_of(WAKE_INTERVAL) {
        wake_sleepers(world);
    }
    let due = world.resource_mut::<FireTicks>().take(now, MAX_TICKS);
    if due.is_empty() {
        return;
    }
    let burns = rule_on(world, "doFireTick") && random_ticks::tick_speed(world) > 0;
    let difficulty = world
        .get_resource::<crate::world::rules::Difficulty>()
        .copied()
        .unwrap_or_default()
        .wire() as i32;
    // Its own for this tick: the fires lit meanwhile draw from the resource.
    let mut rng = StdRng::seed_from_u64(world.resource_mut::<FireRandom>().0.r#gen());
    for pos in due {
        // Gone, or not loaded: a random tick wakes the fire later.
        let Some(age) = world.block_at(pos).and_then(age_of) else {
            continue;
        };
        let column = world_to_chunk_coords(pos.x, pos.z);
        if chunk_ticks(world, column) != Some(true) {
            let mut ticks = world.resource_mut::<FireTicks>();
            ticks.waiting.insert(pos, ASLEEP);
            ticks.asleep.entry(column).or_default().push(pos);
            continue;
        }
        wait(world, pos);
        if burns {
            tick_fire(world, pos, age, difficulty, &mut rng);
        }
    }
}

/// Whether the fire at `pos` never goes out by itself: on netherrack, magma
/// and what the packs mark, and everywhere in the End (`DimensionRules::fire`).
fn burns_forever(world: &World, pos: IVec3) -> bool {
    if dimension::rules(world).fire == FireRule::BurnsOn {
        return true;
    }
    let Some(below) = world.block_at(pos - IVec3::Y) else {
        return false;
    };
    let Some(entry) = world.registry().get_by_runtime_id(below) else {
        return false;
    };
    matches!(entry.block_id(), BlockId::NETHERRACK | BlockId::MAGMA)
        || entry.state_value(below, "infiniburn_bit") == Some(StateValue::Byte(1))
}

/// Whether rain falls on the fire at `pos` or beside it.
fn rained_on(world: &World, pos: IVec3) -> bool {
    [IVec3::ZERO, IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z]
        .iter()
        .any(|side| sky::rains_on(world, pos + *side))
}

fn tick_fire(world: &mut World, pos: IVec3, old_age: i32, difficulty: i32, rng: &mut impl Rng) {
    let out = |world: &mut World| set_block(world, pos, BLOCKS.air, false);
    if fire_at(world, pos, old_age).is_none() {
        out(world);
        return;
    }
    let forever = burns_forever(world, pos);
    if !forever && rained_on(world, pos) && rng.r#gen::<f32>() < 0.2 + old_age as f32 * 0.03 {
        out(world);
        return;
    }
    let mut age = old_age;
    if !forever {
        age = (age + rng.gen_range(0..3) / 2).min(MAX_AGE);
        if age != old_age {
            store_age(world, pos, BLOCKS.with_age(age));
        }
        if !beside_fuel(world, pos) {
            if age > LONELY_AGE || !on_full_top(world, pos) {
                out(world);
            }
            return;
        }
        if age == MAX_AGE && rng.gen_range(0..4) == 0 && catch(world, pos - IVec3::Y) == 0 {
            out(world);
            return;
        }
    }
    for (side, bound) in [
        (IVec3::X, BURN_SIDE),
        (IVec3::NEG_X, BURN_SIDE),
        (IVec3::NEG_Y, BURN_VERTICAL),
        (IVec3::Y, BURN_VERTICAL),
        (IVec3::NEG_Z, BURN_SIDE),
        (IVec3::Z, BURN_SIDE),
    ] {
        burn(world, pos + side, bound, age, rng);
    }
    spread(world, pos, age, difficulty, rng);
}

/// Store an age without telling clients or block observers.
fn store_age(world: &mut World, pos: IVec3, state: u32) {
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    let Some(chunk) = world
        .get_resource::<ChunkManager>()
        .and_then(|chunks| chunks.get_by_coords(cx, cz))
    else {
        return;
    };
    let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
    if let Some(mut data) = world.get_mut::<ChunkData>(chunk) {
        data.inner.set_block(x, y, z, state);
    }
    if let Some(mut flags) = world.get_mut::<ChunkStateFlags>(chunk) {
        flags.mark_changed_by_itself();
        flags.mark_needs_rebroadcast();
    }
}

/// Whether the biome at `pos` is humid, where fire spreads half as often: it says so
/// itself (`minecraft:humidity`), or it has more than [`HUMID_DOWNFALL`] of rain.
fn is_humid(world: &World, pos: IVec3) -> bool {
    let Some(biome) = sky::biome_at(world, pos) else {
        return false;
    };
    let says = biome
        .components
        .get("minecraft:humidity")
        .and_then(|humidity| humidity.get("is_humid")?.as_bool());
    says.unwrap_or_else(|| {
        biome
            .climate
            .is_some_and(|climate| climate.downfall > HUMID_DOWNFALL)
    })
}

/// Fire of `age` beside `pos` may burn the block there away, leaving fire a
/// little older or air. TNT is primed instead, and stays while `tntExplodes`
/// is off. Campfires are left alone.
fn burn(world: &mut World, pos: IVec3, bound: i32, age: i32, rng: &mut impl Rng) {
    let Some(state) = world.block_at(pos) else {
        return;
    };
    let odds = i32::from(unastar_data::fire::of(state).burn);
    if odds == 0 || rng.gen_range(0..bound) >= odds {
        return;
    }
    match world.registry().block_id(state) {
        Some(BlockId::CAMPFIRE | BlockId::SOUL_CAMPFIRE) => return,
        Some(BlockId::TNT | BlockId::UNDERWATER_TNT) => {
            if super::explosion::tnt_explodes(world) {
                write_block(world, pos, BLOCKS.air, false);
                super::explosion::prime_tnt(world, pos, None);
                world_changed(world, pos, false);
            }
            return;
        }
        _ => {}
    }
    let leaves_fire = rng.gen_range(0..age + 10) < 5 && !sky::rains_on(world, pos);
    let next_age = age + rng.gen_range(0..5) / 4;
    let broken = super::containers::breaking(world, pos);
    let held = super::utility::breaking(world, pos);
    set_block(world, pos, BLOCKS.air, false);
    if leaves_fire && let Some(fire) = fire_at(world, pos, next_age) {
        set_block(world, pos, fire, false);
    }
    if let Some(broken) = broken {
        super::containers::drop_contents(world, pos, broken);
    }
    held.spill(world, pos);
}

/// The box fire spreads into, from the fire's position.
const LOW: IVec3 = IVec3::new(-1, -1, -1);
const HIGH: IVec3 = IVec3::new(1, 4, 1);

/// Fire of `age` at `pos` may light the air of the box around it, the more
/// readily the better the blocks beside that air catch fire.
fn spread(world: &mut World, pos: IVec3, age: i32, difficulty: i32, rng: &mut impl Rng) {
    // Each block of the box and its rim once: its catch odds, and whether it
    // is air.
    const WIDE: IVec3 = IVec3::new(5, 8, 5);
    let index = |at: IVec3| {
        let from = at - LOW + IVec3::ONE;
        ((from.y * WIDE.z + from.z) * WIDE.x + from.x) as usize
    };
    let mut cells = [(0i32, false); (WIDE.x * WIDE.y * WIDE.z) as usize];
    for y in LOW.y - 1..=HIGH.y + 1 {
        for z in LOW.z - 1..=HIGH.z + 1 {
            for x in LOW.x - 1..=HIGH.x + 1 {
                let at = IVec3::new(x, y, z);
                if let Some(state) = world.block_at(pos + at) {
                    let catch = i32::from(unastar_data::fire::of(state).catch);
                    cells[index(at)] = (catch, state == BLOCKS.air);
                }
            }
        }
    }
    let slower = if is_humid(world, pos) {
        HUMID_SPREAD
    } else {
        1
    };
    for x in LOW.x..=HIGH.x {
        for z in LOW.z..=HIGH.z {
            for y in LOW.y..=HIGH.y {
                let at = IVec3::new(x, y, z);
                let catch = NEIGHBOURS
                    .iter()
                    .map(|side| cells[index(at + *side)].0)
                    .max()
                    .unwrap_or(0);
                if !cells[index(at)].1 || catch == 0 {
                    continue;
                }
                let chance = (catch + 40 + difficulty * 7) / (age + 30) / slower;
                let bound = if y > 1 { y * 100 } else { 100 };
                if chance == 0 || rng.gen_range(0..bound) > chance || rained_on(world, pos + at) {
                    continue;
                }
                let next_age = age + rng.gen_range(0..5) / 4;
                if let Some(fire) = fire_at(world, pos + at, next_age) {
                    set_block(world, pos + at, fire, false);
                }
            }
        }
    }
}

/// A random tick on fire: one that lost its tick (its chunk was away) gets
/// a new one.
pub(crate) fn random_tick(world: &mut World, pos: IVec3) {
    wait(world, pos);
}

fn aside(up: i32, rng: &mut impl Rng) -> IVec3 {
    IVec3::new(rng.gen_range(-1..=1), up, rng.gen_range(-1..=1))
}

/// A random tick on lava sets fire to what lava ignites: it climbs up to two
/// blocks, a random step sideways each, and lights the first air beside such
/// a block; or it lights the air on top of one beside it. Provisional: Java
/// Edition's rule with BDS's measured table of what lava ignites.
pub(crate) fn lava_random_tick(world: &mut World, pos: IVec3, rng: &mut impl Rng) {
    if !rule_on(world, "doFireTick") {
        return;
    }
    let ignites = |world: &World, at: IVec3| {
        world
            .block_at(at)
            .is_some_and(|state| unastar_data::fire::of(state).lava)
    };
    let climb = rng.gen_range(0..3);
    if climb == 0 {
        for _ in 0..3 {
            let at = pos + aside(0, rng);
            if ignites(world, at) {
                light(world, at + IVec3::Y);
            }
        }
        return;
    }
    let mut at = pos;
    for _ in 0..climb {
        at += aside(1, rng);
        let Some(state) = world.block_at(at) else {
            return;
        };
        if state == BLOCKS.air {
            if NEIGHBOURS.iter().any(|side| ignites(world, at + *side)) {
                light(world, at);
                return;
            }
        } else if world
            .registry()
            .get_by_runtime_id(state)
            .is_none_or(|entry| entry.data.blocks_motion)
        {
            return;
        }
    }
}

#[cfg(test)]
mod tests;
