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
//! - **In its chunk's turn**, among the other blocks that wait there, the one that
//!   began to wait earlier first (`measured/technical/order_fire.json`,
//!   [`chunk_work`]).
//!
//! **Cost.** Every fire waits in [`FireTicks`] once, and a server tick runs
//! at most [`MAX_TICKS`] of them: a burning forest burns slower instead of
//! stalling the server. Fire burns within the simulation distance only: one whose
//! turn comes in a chunk that does not tick has it when the chunk ticks again, so a
//! forest fire never outruns the players. A fire's wait is saved with its
//! chunk (`super::waits`); one of a world saved without it waits again after
//! its next random tick ([`random_tick`]).

use std::collections::HashMap;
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
use super::chunk_work::{self, ChunkOrder, ChunkWaits, Column, Due, column_of};
use super::random_ticks;
use crate::dimension::portal::PortalWork;
use crate::dimension::{self, FireRule};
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
}

static BLOCKS: LazyLock<Blocks> = LazyLock::new(|| {
    let registry = BlockRegistry::vanilla();
    let states = |id: BlockId| {
        let entry = registry.get(id.0).expect("a vanilla block");
        entry.min_state_id..=entry.max_state_id
    };
    Blocks {
        air: BlockId::AIR.0,
        fire: states(BlockId::FIRE),
        soul_fire: states(BlockId::SOUL_FIRE),
    }
});

/// The fire `state` with the age `age`.
fn with_age(state: u32, age: i32) -> u32 {
    let fire = BlockRegistry::vanilla().get_by_runtime_id(state);
    let age = StateValue::Int(age.clamp(0, MAX_AGE));
    fire.and_then(|fire| fire.with_state_value(state, "age", age))
        .expect("fire has every age")
}

/// The age of the fire `state`; `None` for other blocks (soul fire too).
fn age_of(state: u32) -> Option<i32> {
    if !BLOCKS.fire.contains(&state) {
        return None;
    }
    match BlockRegistry::vanilla()
        .get_by_runtime_id(state)?
        .state_value(state, "age")?
    {
        StateValue::Int(age) => Some(age),
        _ => None,
    }
}

/// Fires waiting for their tick, each position once.
#[derive(Resource, Debug, Default)]
pub(crate) struct FireTicks {
    pub(super) waits: ChunkWaits,
    /// The tick each position in `waits` waits for, by the clock of its chunk. A wait
    /// that says otherwise is left over from a fire that went out.
    waiting: HashMap<IVec3, u64>,
    /// The last tick some ran in, and how many.
    ran: (u64, usize),
}

impl FireTicks {
    fn schedule(&mut self, pos: IVec3, at: u64) {
        if !self.waiting.contains_key(&pos) {
            self.put(pos, at);
        }
    }

    /// A new fire at `pos` has its first tick at `at`, whatever an older one there
    /// still waited for.
    fn light(&mut self, pos: IVec3, at: u64) {
        if self.waiting.get(&pos) != Some(&at) {
            self.put(pos, at);
        }
    }

    fn put(&mut self, pos: IVec3, at: u64) {
        self.waiting.insert(pos, at);
        self.waits.add(pos, at);
    }

    #[cfg(test)]
    pub(crate) fn is_waiting(&self, pos: IVec3) -> bool {
        self.waiting.contains_key(&pos)
    }

    /// The first wait of `chunk` that is over, while the tick `now` has room for more
    /// fires.
    fn first(&self, chunk: Column, now: u64) -> Option<Due> {
        if self.ran.0 == now && self.ran.1 >= MAX_TICKS {
            return None;
        }
        self.waits.first(chunk, now)
    }

    /// Take the first fire of `chunk` whose tick is over by `now` and ends before
    /// `until`.
    fn take(&mut self, chunk: Column, now: u64, until: Due) -> Option<IVec3> {
        loop {
            let (at, _) = self.first(chunk, now)?;
            let pos = self.waits.pop(chunk, now, until)?;
            if self.waiting.get(&pos) == Some(&at) {
                self.waiting.remove(&pos);
                let before = if self.ran.0 == now { self.ran.1 } else { 0 };
                self.ran = (now, before + 1);
                return Some(pos);
            }
        }
    }

    pub(super) fn unloaded(&mut self, chunk: Column) {
        for pos in self.waits.unloaded(chunk) {
            self.waiting.remove(&pos);
        }
    }
}

/// The fires that wait for their tick, and the ticks until it (`super::waits`). The
/// queues also have the turns of fires that went out, so each block is asked for the
/// one that counts.
pub(super) fn left(world: &World) -> Vec<(IVec3, u64)> {
    let Some(ticks) = world.get_resource::<FireTicks>() else {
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
        .map(|(pos, at)| (*pos, at.saturating_sub(chunk_work::time_at(world, *pos))))
        .collect()
}

/// Whether `state` is a fire that has turns: not soul fire, which only stays.
pub(super) fn is_fire(state: u32) -> bool {
    BLOCKS.fire.contains(&state)
}

/// Have the fires of a chunk that loaded tick once those ticks are over.
pub(super) fn resume(world: &mut World, waiting: &[(IVec3, u64)]) {
    for &(pos, ticks) in waiting {
        let now = chunk_work::time_at(world, pos);
        if let Some(mut fires) = world.get_resource_mut::<FireTicks>() {
            fires.schedule(pos, now + ticks);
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

#[cfg(test)]
impl FireRandom {
    pub(crate) fn seeded(seed: u64) -> Self {
        Self(StdRng::seed_from_u64(seed))
    }
}

/// Observer: every way a fire comes to be (flint, commands, explosions,
/// other fire) starts its ticks, and may light a portal
/// ([`crate::dimension::portal`]).
pub(crate) fn note_fire(
    changed: On<BlockChanged>,
    order: Option<Res<ChunkOrder>>,
    mut ticks: ResMut<FireTicks>,
    mut portals: ResMut<PortalWork>,
) {
    let event = changed.event();
    if BLOCKS.fire.contains(&event.new_block) {
        // In the turn of its own chunk what begins to wait waits a tick at least: a
        // forest does not burn down in one.
        let at = order.map_or(0, |order| {
            let (clock, chunk) = (order.clock(), column_of(event.block_pos));
            clock.of(chunk) + u64::from(clock.works(chunk))
        });
        if BLOCKS.fire.contains(&event.old_block) {
            ticks.schedule(event.block_pos, at);
        } else {
            ticks.light(event.block_pos, at);
        }
        portals.lit(event.block_pos);
    }
}

/// Have the fire at `pos` tick after a fresh delay, unless it already waits.
fn wait(world: &mut World, pos: IVec3) {
    let now = chunk_work::time_at(world, pos);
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
        (on_full_top(blocks, pos) || beside_fuel(blocks, pos))
            .then(|| clinging(blocks, pos, with_age(*BLOCKS.fire.start(), age)))
    }
}

/// `fire` as it burns at `pos`: with no floor and no fuel under it, it hangs on the fuel
/// beside and above it (`minecraft:connection_<side>`, in the state since 1.26.60). Measured
/// on BDS 1.26.71 for wool beside it (`docs/research/changes-bds-1.26.71.md`); fuel above
/// it is as in Java Edition.
pub(crate) fn clinging(blocks: &impl BlockSource, pos: IVec3, fire: u32) -> u32 {
    let stands = on_full_top(blocks, pos) || catch(blocks, pos - IVec3::Y) > 0;
    let entry = BlockRegistry::vanilla().get_by_runtime_id(fire);
    let entry = entry.expect("a vanilla block");
    [
        ("minecraft:connection_north", IVec3::NEG_Z),
        ("minecraft:connection_south", IVec3::Z),
        ("minecraft:connection_west", IVec3::NEG_X),
        ("minecraft:connection_east", IVec3::X),
        ("minecraft:connection_up", IVec3::Y),
    ]
    .into_iter()
    .fold(fire, |state, (name, side)| {
        let hangs = !stands && catch(blocks, pos + side) > 0;
        let fuel = StateValue::Byte(u8::from(hangs));
        entry.with_state_value(state, name, fuel).unwrap_or(state)
    })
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

/// The first fire of `chunk` whose tick has come.
pub(super) fn first(world: &World, chunk: Column, now: u64) -> Option<Due> {
    world.get_resource::<FireTicks>()?.first(chunk, now)
}

/// Run the fires of `chunk` whose tick has come before `until`.
pub(super) fn tick_chunk(world: &mut World, chunk: Column, now: u64, until: Due) {
    if first(world, chunk, now).is_none_or(|due| due >= until) {
        return;
    }
    by_itself(world, |world| {
        together(world, |world| run_due_fires(world, chunk, now, until));
    });
}

fn run_due_fires(world: &mut World, chunk: Column, now: u64, until: Due) {
    let burns = rule_on(world, "doFireTick") && random_ticks::tick_speed(world) > 0;
    let difficulty = world
        .get_resource::<crate::world::rules::Difficulty>()
        .copied()
        .unwrap_or_default()
        .wire() as i32;
    // Its own for this turn: the fires lit meanwhile draw from the resource.
    let mut rng = StdRng::seed_from_u64(world.resource_mut::<FireRandom>().0.r#gen());
    while let Some(pos) = world.resource_mut::<FireTicks>().take(chunk, now, until) {
        // Gone, or not loaded: a random tick wakes the fire later.
        let Some(age) = world.block_at(pos).and_then(age_of) else {
            continue;
        };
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
            // It hangs on what it hung on.
            if let Some(fire) = world.block_at(pos).filter(|state| age_of(*state).is_some()) {
                store_age(world, pos, with_age(fire, age));
            }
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
