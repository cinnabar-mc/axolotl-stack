//! Liquids: water and lava flow, sources, mixing and the liquid layer, as
//! BDS 1.26.51 does them, measured tick by tick (`tools/bds-sweep/liquids.py`,
//! evidence in `crates/unastar-data/data/measured/liquids/`; this module's
//! tests replay it).
//!
//! - A liquid is still until something wakes it: a block placed or removed
//!   beside it (any block change), a bucket placing it, or its own spread. A
//!   liquid set by a command stays still (BDS leaves `/setblock` water
//!   standing until a neighbour changes).
//! - A woken liquid ticks [`WATER_DELAY`] (water) or 30 (lava; 10 in the
//!   nether: [`LavaRule::delay`]) game ticks later. A tick
//!   recomputes a flowing liquid's depth from its neighbours, makes a source
//!   between two water sources standing on a solid block or a source, then
//!   flows down if it can, else spreads sideways toward the nearest drop
//!   within [`WATER_SLOPE`] + 1 (water) or [`LAVA_SLOPE`] + 1 (lava) blocks,
//!   or every way when no drop is that near. Depth grows by 1 per block
//!   (lava: 2, in the nether 1: [`LavaRule::step`]) up to 7; falling liquid has depth 8 plus the
//!   depth it fell from. There is no random part (lava recedes on time too).
//! - BDS stores and sends flowing liquid as `minecraft:water` /
//!   `minecraft:lava` with `liquid_depth`, never as `flowing_*`.
//! - Lava touching water (above or beside) turns to obsidian (a source) or
//!   cobblestone; lava flowing down into water turns the water into stone;
//!   lava over soul soil beside blue ice turns to basalt.
//! - Concrete powder with water above or beside it turns to concrete: at once
//!   where it is set or lands, [`POWDER_DELAY`] tick after the water arrived or
//!   another block beside it changed, and in mid-fall in the first water it
//!   crosses that has water above or beside it
//!   (`liquids/liquids_powder_*.json`). The water inside a waterlogged block
//!   does nothing to it; what flows out of the block does.
//! - Blocks in the way: per block the liquid breaks it, fills its liquid
//!   layer (water) or stays out (`unastar_data::liquids`). A block that
//!   holds water keeps the water it is set into in its liquid layer, and that
//!   water spreads out of it (not through a stair's full side).
//! - Ticks are kept per chunk. A tick due in the same game tick as another
//!   runs in the order it was scheduled. BDS has an order of its own that is no
//!   rule: the same scene repeats it at one place and has another elsewhere
//!   (`liquids_order2.json`, the entries of its packets).
//! - A liquid tick scheduled into a chunk whose turn is still to come lands a tick
//!   early ([`super::chunk_work`] has the order of the chunks).
//! - Changes are sent once per tick, batched per subchunk: one change as
//!   `UpdateBlock`, several as `UpdateSubChunkBlocks` ([`live`]).

use std::collections::HashSet;

use bevy_ecs::prelude::Resource;
use glam::IVec3;
use unastar_data::dimensions::LavaRule;
use unastar_data::liquids::{Holds, LiquidBlock, Reaction};

use super::block_update::shape::{CORNERABLE_STAIRS, stair_facing};
use super::block_update::{NEIGHBOURS, Pass, UpdateTarget};
use super::chunk_work::{ChunkWaits, Clock, Column, Due, column_of};
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockId, LiquidKind, MissingBlock, StateValue};
use crate::registry::collision::Side;

pub(crate) mod evaporate;
pub(crate) mod live;
#[cfg(test)]
mod tests;

pub(crate) use live::{
    Poured, drain, first, hold, left, note_change, place_source, resume, send, send_layer,
    soak_powder, soaked_state, stops_falling, take_source, tick_chunk,
};

/// Game ticks from a water wake to its tick.
pub(crate) const WATER_DELAY: u64 = 5;
/// Game ticks from the change beside concrete powder that brought it water to
/// its hardening.
pub(crate) const POWDER_DELAY: u64 = 1;
/// How far past the first block water looks for a drop (it turns toward a
/// drop up to 5 blocks away).
pub(crate) const WATER_SLOPE: i32 = 4;
/// How far past the first block lava looks for a drop (3 blocks away, in the
/// overworld and the nether alike).
pub(crate) const LAVA_SLOPE: i32 = 2;

/// The four horizontal directions in the order a liquid spreads: -x, +x,
/// -z, +z.
const SIDES: [IVec3; 4] = [IVec3::NEG_X, IVec3::X, IVec3::NEG_Z, IVec3::Z];
/// Where water hardens lava and concrete powder from.
const ABOVE_AND_BESIDE: [IVec3; 5] = [IVec3::Y, IVec3::NEG_X, IVec3::X, IVec3::NEG_Z, IVec3::Z];

/// Which storage of a block holds a liquid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layer {
    /// The block itself is the liquid.
    Block,
    /// The liquid sits in the block's liquid layer (a waterlogged block).
    Liquid,
}

/// A liquid at a position: kind, `liquid_depth` and where it is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fluid {
    pub kind: LiquidKind,
    pub depth: u8,
    pub layer: Layer,
}

/// A block store the liquid engine can change: the block layer through
/// [`UpdateTarget`], plus the liquid layer and the effects of a liquid
/// breaking a block.
pub(crate) trait LiquidTarget: UpdateTarget {
    /// The liquid-layer block at `pos` (air when empty), `None` when not loaded.
    fn layer_at(&self, pos: IVec3) -> Option<u32>;
    /// Store `state` in the liquid layer at `pos`.
    fn write_layer(&mut self, pos: IVec3, state: u32);
    /// A liquid flowing in breaks the block `state` at `pos` (water drops what
    /// it drops; lava burns it). The block becomes air.
    fn wash(&mut self, pos: IVec3, state: u32, kind: LiquidKind);
    /// Lava at `pos` hardened: it hisses.
    fn hiss(&mut self, pos: IVec3);
}

/// Why the liquid engine cannot run on a block registry.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum LiquidStatesError {
    #[error(transparent)]
    Missing(#[from] MissingBlock),
    #[error("the measured liquid facts name the unknown block `{0}`")]
    UnknownBlock(String),
}

/// The liquid states this engine writes, resolved once when the server
/// loads ([`LiquidStates::resolve`] fails there on a registry without them).
#[derive(Resource, Debug, Clone)]
pub(crate) struct LiquidStates {
    air: u32,
    water: [u32; 16],
    lava: [u32; 16],
    stone: u32,
    cobblestone: u32,
    obsidian: u32,
    basalt: u32,
    /// Block (not state) ids basalt forms between.
    soul_soil: u32,
    blue_ice: u32,
    /// Each state water hardens (concrete powder) and the state it becomes,
    /// sorted.
    hardens: Vec<(u32, u32)>,
}

/// The states water beside them turns into another block, from the measured
/// facts. A block lava turns into the same thing is left out: that is the
/// lit redstone lamp, set without power and going dark at the block update
/// that woke the liquid, which is the redstone circuit's to do.
fn hardening_states(registry: &BlockRegistry) -> Result<Vec<(u32, u32)>, LiquidStatesError> {
    let entry = |name: &str| {
        registry
            .get_by_name(name)
            .ok_or_else(|| LiquidStatesError::UnknownBlock(name.to_owned()))
    };
    let mut states = Vec::new();
    for (name, facts) in unastar_data::liquids::blocks() {
        let Reaction::Becomes(hardened) = &facts.water else {
            continue;
        };
        if facts.lava == facts.water {
            continue;
        }
        let from = entry(name)?;
        let into = entry(&format!("minecraft:{hardened}"))?.default_state_id;
        states.extend((from.min_state_id..=from.max_state_id).map(|state| (state, into)));
    }
    states.sort_unstable();
    Ok(states)
}

impl LiquidStates {
    pub(crate) fn resolve(registry: &BlockRegistry) -> Result<Self, LiquidStatesError> {
        let id = |block| registry.require(block).map(|entry| entry.default_state_id);
        let depths = |block| -> Result<[u32; 16], MissingBlock> {
            let mut states = [0; 16];
            for (depth, state) in (0..).zip(&mut states) {
                *state = registry.require_state(block, "liquid_depth", StateValue::Int(depth))?;
            }
            Ok(states)
        };
        Ok(Self {
            air: id(BlockId::AIR)?,
            water: depths(BlockId::WATER)?,
            lava: depths(BlockId::LAVA)?,
            stone: id(BlockId::STONE)?,
            cobblestone: id(BlockId::COBBLESTONE)?,
            obsidian: id(BlockId::OBSIDIAN)?,
            basalt: registry.require_state(BlockId::BASALT, "pillar_axis", StateValue::Str("y"))?,
            soul_soil: registry.require(BlockId::SOUL_SOIL)?.id,
            blue_ice: registry.require(BlockId::BLUE_ICE)?.id,
            hardens: hardening_states(registry)?,
        })
    }

    /// What water touching the block `state` turns it into, if anything.
    fn hardened(&self, state: u32) -> Option<u32> {
        let index = self
            .hardens
            .binary_search_by_key(&state, |(from, _)| *from)
            .ok()?;
        Some(self.hardens[index].1)
    }

    fn fluid(&self, kind: LiquidKind, depth: u8) -> u32 {
        match kind {
            LiquidKind::Water => self.water[usize::from(depth & 15)],
            LiquidKind::Lava => self.lava[usize::from(depth & 15)],
        }
    }
}

/// What a liquid of some kind meets at a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meets {
    Air,
    Fluid(Fluid),
    /// The liquid breaks the block and takes its place.
    Breaks(u32),
    /// Water enters the block's (empty) liquid layer.
    Fills,
    /// The liquid stays out.
    Blocked,
}

/// What a liquid that looks for a drop finds at a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cell {
    /// The liquid cannot go there, or is there as a source.
    Closed,
    /// It could go on down from there.
    Drop,
    /// It could go on sideways only.
    Flat,
}

/// The cells of a search for a drop along each axis: as far as water looks both ways.
const SEARCHED: usize = 2 * (WATER_SLOPE as usize + 1) + 1;

/// The search of a liquid at `from` for the nearest drop. Its ways cross, on flat ground
/// some hundred times: each cell is asked for once.
struct DropSearch<'a, T: ?Sized> {
    target: &'a T,
    kind: LiquidKind,
    slope: i32,
    from: IVec3,
    cells: [Option<Cell>; SEARCHED * SEARCHED],
}

impl<T: LiquidTarget + ?Sized> DropSearch<'_, T> {
    /// What is at `pos`, on the level of `from`.
    fn cell(&mut self, pos: IVec3) -> Cell {
        let at = pos - self.from + IVec3::splat(WATER_SLOPE + 1);
        let index = at.z as usize * SEARCHED + at.x as usize;
        if let Some(cell) = self.cells[index] {
            return cell;
        }
        let (target, kind) = (self.target, self.kind);
        let cell =
            if Liquids::blocks_flow(target, pos, kind) || Liquids::is_source(target, pos, kind) {
                Cell::Closed
            } else if Liquids::blocks_flow(target, pos + IVec3::NEG_Y, kind) {
                Cell::Flat
            } else {
                Cell::Drop
            };
        self.cells[index] = Some(cell);
        cell
    }

    /// The cheapest way to a drop from `pos` (Beta-era flow cost), reached by side
    /// `came`: the number of steps past the first block, or 1000 when none is within
    /// `slope`.
    fn cost(&mut self, pos: IVec3, steps: i32, came: usize) -> i32 {
        let mut cost = 1000;
        for (i, offset) in SIDES.iter().enumerate() {
            if i == came ^ 1 {
                continue;
            }
            let next = pos + *offset;
            match self.cell(next) {
                Cell::Closed => {}
                Cell::Drop => return steps,
                Cell::Flat if steps < self.slope => {
                    cost = cost.min(self.cost(next, steps + 1, i));
                }
                Cell::Flat => {}
            }
        }
        cost
    }
}

/// What a rewritten block still has to do to the blocks around it, kept on a
/// stack instead of the call stack: in a sheet of powder or lava under water
/// every block that hardens wakes the next one, 32,761 deep after one `/fill`.
enum Work {
    /// Wake the neighbours of `pos` from `NEIGHBOURS[next]` on.
    Wake { pos: IVec3, next: usize },
    /// Run block updates; each block they change wakes its neighbours before
    /// the updates go on.
    Update(Pass),
}

impl Work {
    fn wake(pos: IVec3) -> Self {
        Self::Wake { pos, next: 0 }
    }

    /// After the engine rewrote `pos`: wake the liquids beside it, then run
    /// the block updates of the change (the last one is done first).
    fn rewrote(pos: IVec3) -> [Self; 2] {
        [Self::Update(Pass::of_change(pos)), Self::wake(pos)]
    }
}

/// The liquid engine: pending ticks per chunk and the time in each.
#[derive(Resource)]
pub(crate) struct Liquids {
    clock: Clock,
    pub(super) waits: ChunkWaits,
    /// Positions with a pending tick.
    pending: HashSet<IVec3>,
    /// The chunk order of a test, which has no world to ask.
    #[cfg(test)]
    order: super::chunk_work::ChunkOrder,
    /// How lava flows in this dimension.
    pub lava: LavaRule,
    states: LiquidStates,
}

impl Liquids {
    /// An engine writing `states`; its lava is the Overworld's.
    pub(crate) fn new(states: LiquidStates) -> Self {
        Self {
            clock: Clock::default(),
            waits: ChunkWaits::default(),
            pending: HashSet::new(),
            #[cfg(test)]
            order: super::chunk_work::ChunkOrder::seeded(0),
            lava: unastar_data::dimensions::vanilla().overworld.lava,
            states,
        }
    }

    /// An engine whose chunk order draws come from `seed`.
    #[cfg(test)]
    pub(crate) fn seeded(seed: u64, states: LiquidStates) -> Self {
        Self {
            order: super::chunk_work::ChunkOrder::seeded(seed),
            ..Self::new(states)
        }
    }

    fn delay(&self, kind: LiquidKind) -> u64 {
        match kind {
            LiquidKind::Water => WATER_DELAY,
            LiquidKind::Lava => self.lava.delay,
        }
    }

    /// Schedule a tick of the liquid at `pos` `delay` ticks from now, by the clock
    /// of its chunk ([`Clock`]). A position with a pending tick keeps it.
    fn schedule(&mut self, pos: IVec3, delay: u64) {
        if self.pending.insert(pos) {
            let now = self.clock.of(column_of(pos));
            self.waits.add(pos, now + delay);
        }
    }

    pub(super) fn unloaded(&mut self, chunk: Column) {
        for pos in self.waits.unloaded(chunk) {
            self.pending.remove(&pos);
        }
    }

    /// The liquid at `pos`: the block itself, water in its liquid layer, or the
    /// water a plant of an old world stands in ([`Self::plant_in_water`]).
    fn fluid<T: LiquidTarget + ?Sized>(target: &T, pos: IVec3) -> Option<Fluid> {
        let registry = target.registry();
        let state = target.block_at(pos)?;
        if let Some(liquid) = registry.liquid_state(state) {
            return Some(Fluid {
                kind: liquid.kind,
                depth: liquid.depth,
                layer: Layer::Block,
            });
        }
        if let Some(liquid) = registry.liquid_state(target.layer_at(pos)?) {
            return Some(Fluid {
                kind: liquid.kind,
                depth: liquid.depth,
                layer: Layer::Liquid,
            });
        }
        Self::plant_in_water(target, pos, state).then_some(Fluid {
            kind: LiquidKind::Water,
            depth: 0,
            layer: Layer::Liquid,
        })
    }

    /// Whether the plant `state` at `pos` stands in water though its liquid
    /// layer is empty: a live coral plant or a small dripleaf where still water
    /// would stand without it, under a source or between two. The Bedrock-style
    /// generator wrote them so, and water that comes to a dry one breaks it
    /// (`liquids/blocks.json`): one change would wash a whole reef away.
    fn plant_in_water<T: LiquidTarget + ?Sized>(target: &T, pos: IVec3, state: u32) -> bool {
        let registry = target.registry();
        let is_plant = matches!(
            registry.block_id(state),
            Some(
                BlockId::TUBE_CORAL
                    | BlockId::BRAIN_CORAL
                    | BlockId::BUBBLE_CORAL
                    | BlockId::FIRE_CORAL
                    | BlockId::HORN_CORAL
                    | BlockId::SMALL_DRIPLEAF_BLOCK
            )
        );
        let still = |at: IVec3| {
            [target.block_at(at), target.layer_at(at)]
                .into_iter()
                .flatten()
                .filter_map(|state| registry.liquid_state(state))
                .any(|liquid| liquid.kind == LiquidKind::Water && liquid.depth == 0)
        };
        is_plant
            && (still(pos + IVec3::Y)
                || SIDES.iter().filter(|side| still(pos + **side)).count() >= 2)
    }

    /// What a liquid of `kind` meets at `pos`.
    fn meets<T: LiquidTarget + ?Sized>(target: &T, pos: IVec3, kind: LiquidKind) -> Meets {
        let Some(state) = target.block_at(pos) else {
            return Meets::Blocked;
        };
        if let Some(fluid) = Self::fluid(target, pos) {
            return Meets::Fluid(fluid);
        }
        if state == *crate::world::chunk::blocks::AIR {
            return Meets::Air;
        }
        match reaction(target.registry(), state, kind) {
            Some(Reaction::Breaks(_)) => Meets::Breaks(state),
            Some(Reaction::Fills) if kind == LiquidKind::Water => Meets::Fills,
            _ => Meets::Blocked,
        }
    }

    /// Whether `pos` stops a liquid of `kind`: a block it neither breaks nor
    /// fills (a liquid or air does not).
    fn blocks_flow<T: LiquidTarget + ?Sized>(target: &T, pos: IVec3, kind: LiquidKind) -> bool {
        matches!(Self::meets(target, pos, kind), Meets::Blocked)
    }

    /// Whether a liquid of `kind` can flow into `pos`.
    fn can_enter<T: LiquidTarget + ?Sized>(target: &T, pos: IVec3, kind: LiquidKind) -> bool {
        matches!(
            Self::meets(target, pos, kind),
            Meets::Air | Meets::Breaks(_) | Meets::Fills
        )
    }

    fn is_source<T: LiquidTarget + ?Sized>(target: &T, pos: IVec3, kind: LiquidKind) -> bool {
        Self::fluid(target, pos).is_some_and(|f| f.kind == kind && f.depth == 0)
    }

    /// The sides a liquid in a block's liquid layer may leave through:
    /// every side, except a stair's full side.
    fn exits<T: LiquidTarget + ?Sized>(target: &T, pos: IVec3, fluid: Fluid) -> [bool; 4] {
        if fluid.layer == Layer::Block {
            return [true; 4];
        }
        let registry = target.registry();
        let Some((entry, state)) = target
            .block_at(pos)
            .and_then(|state| Some((registry.get_by_runtime_id(state)?, state)))
        else {
            return [true; 4];
        };
        // Stairs were measured in their first palette state (facing east:
        // the full side is +x); the other facings by symmetry.
        if entry.has_tag(CORNERABLE_STAIRS)
            && let Some((facing, _)) = stair_facing(entry, state)
        {
            let mut out = [true; 4];
            out[side_index(facing)] = false;
            return out;
        }
        match facts(registry, state).map(|facts| facts.holds) {
            Some(Holds::Sides(sides)) => sides,
            _ => [true; 4],
        }
    }

    /// Store `fluid` (or nothing) at `pos` in the layer it belongs to.
    fn put<T: LiquidTarget + ?Sized>(
        &mut self,
        target: &mut T,
        pos: IVec3,
        kind: LiquidKind,
        depth: Option<u8>,
        layer: Layer,
    ) {
        let states = &self.states;
        let state = depth.map_or(states.air, |depth| states.fluid(kind, depth));
        match layer {
            Layer::Block => target.write(pos, state),
            Layer::Liquid => target.write_layer(pos, state),
        }
    }

    /// Wake what is at `pos`: lava that touches water hardens at once, any
    /// other liquid ticks after its delay, and so does concrete powder with
    /// water beside it. Whether it hardened (its [`Work::rewrote`] is the
    /// caller's to do).
    fn wake<T: LiquidTarget>(&mut self, target: &mut T, pos: IVec3) -> bool {
        let Some(fluid) = Self::fluid(target, pos) else {
            if self.soaked(target, pos).is_some() {
                self.schedule(pos, POWDER_DELAY);
            }
            return false;
        };
        if fluid.kind == LiquidKind::Lava
            && let Some(next) = self.hardened(target, pos, fluid)
        {
            target.write(pos, next);
            target.hiss(pos);
            return true;
        }
        let delay = self.delay(fluid.kind);
        self.schedule(pos, delay);
        false
    }

    /// Do `work`, the last entry first, and all that comes of it: what a
    /// block causes is done before the rest of what caused it.
    fn work<T: LiquidTarget>(&mut self, target: &mut T, mut work: Vec<Work>) {
        while let Some(next) = work.pop() {
            match next {
                Work::Wake { pos, next } => {
                    let Some(offset) = NEIGHBOURS.get(next) else {
                        continue;
                    };
                    work.push(Work::Wake {
                        pos,
                        next: next + 1,
                    });
                    let beside = pos + *offset;
                    if self.wake(target, beside) {
                        work.extend(Work::rewrote(beside));
                    }
                }
                Work::Update(mut pass) => {
                    if let Some(at) = pass.next_change(target) {
                        work.extend([Work::Update(pass), Work::wake(at)]);
                    }
                }
            }
        }
    }

    /// A liquid was placed at `pos` (by its own spread or a bucket): lava
    /// touching water hardens at once, else it ticks after its delay.
    pub(crate) fn placed<T: LiquidTarget>(&mut self, target: &mut T, pos: IVec3) {
        if self.wake(target, pos) {
            self.rewrote(target, pos);
        }
    }

    /// The block at `pos` changed: wake the liquids beside it.
    pub(crate) fn changed<T: LiquidTarget>(&mut self, target: &mut T, pos: IVec3) {
        self.work(target, vec![Work::wake(pos)]);
    }

    /// After the engine rewrote `pos`: wake the liquids beside it and run
    /// the block updates of the change for the other blocks around it.
    fn rewrote<T: LiquidTarget>(&mut self, target: &mut T, pos: IVec3) {
        self.work(target, Work::rewrote(pos).into());
    }

    /// Whether water is above or beside `pos`.
    fn touches_water<T: LiquidTarget + ?Sized>(target: &T, pos: IVec3) -> bool {
        ABOVE_AND_BESIDE.iter().any(|offset| {
            Self::fluid(target, pos + *offset).is_some_and(|f| f.kind == LiquidKind::Water)
        })
    }

    /// Whether the block at `pos` is water itself, not a block that holds it.
    fn open_water<T: LiquidTarget + ?Sized>(target: &T, pos: IVec3) -> bool {
        target
            .block_at(pos)
            .and_then(|state| target.registry().liquid_state(state))
            .is_some_and(|liquid| liquid.kind == LiquidKind::Water)
    }

    /// What `state` becomes at `pos` when it is concrete powder with water
    /// above or beside it.
    fn soaks<T: LiquidTarget + ?Sized>(&self, target: &T, pos: IVec3, state: u32) -> Option<u32> {
        let next = self.states.hardened(state)?;
        ABOVE_AND_BESIDE
            .iter()
            .any(|offset| Self::open_water(target, pos + *offset))
            .then_some(next)
    }

    /// What the falling block `state` becomes in the water at `pos` when it is
    /// concrete powder that stops there: the water has more above or beside it
    /// (BDS 1.26.51 `liquids_powder_sink.json`).
    pub(crate) fn stops_in<T: LiquidTarget + ?Sized>(
        &self,
        target: &T,
        pos: IVec3,
        state: u32,
    ) -> Option<u32> {
        let next = self.soaks(target, pos, state)?;
        Self::open_water(target, pos).then_some(next)
    }

    /// Concrete powder at `pos` touching water becomes concrete. Whether it
    /// did.
    pub(crate) fn soak<T: LiquidTarget>(&mut self, target: &mut T, pos: IVec3) -> bool {
        let Some(next) = self.soaked(target, pos) else {
            return false;
        };
        target.write(pos, next);
        self.rewrote(target, pos);
        true
    }

    /// What the block at `pos` becomes when it is concrete powder touching
    /// water.
    fn soaked<T: LiquidTarget + ?Sized>(&self, target: &T, pos: IVec3) -> Option<u32> {
        self.soaks(target, pos, target.block_at(pos)?)
    }

    /// What the lava `fluid` at `pos` becomes: touching water above or
    /// beside, obsidian (a source) or cobblestone; over soul soil beside
    /// blue ice, basalt.
    fn hardened<T: LiquidTarget + ?Sized>(
        &self,
        target: &T,
        pos: IVec3,
        fluid: Fluid,
    ) -> Option<u32> {
        let states = &self.states;
        if Self::touches_water(target, pos) {
            return Some(if fluid.depth == 0 {
                states.obsidian
            } else {
                states.cobblestone
            });
        }
        let block = |at: IVec3| {
            target
                .block_at(at)
                .and_then(|state| target.registry().get_by_runtime_id(state))
                .map(|entry| entry.id)
        };
        (block(pos + IVec3::NEG_Y) == Some(states.soul_soil)
            && SIDES
                .iter()
                .any(|offset| block(pos + *offset) == Some(states.blue_ice)))
        .then_some(states.basalt)
    }

    /// The sides a liquid at `pos` spreads to: those with the cheapest way
    /// to a drop.
    fn directions<T: LiquidTarget + ?Sized>(target: &T, pos: IVec3, kind: LiquidKind) -> [bool; 4] {
        let slope = match kind {
            LiquidKind::Water => WATER_SLOPE,
            LiquidKind::Lava => LAVA_SLOPE,
        };
        let mut search = DropSearch {
            target,
            kind,
            slope,
            from: pos,
            cells: [None; SEARCHED * SEARCHED],
        };
        let costs: [i32; 4] = std::array::from_fn(|i| match search.cell(pos + SIDES[i]) {
            Cell::Closed => 1000,
            Cell::Drop => 0,
            Cell::Flat => search.cost(pos + SIDES[i], 1, i),
        });
        let low = *costs.iter().min().unwrap_or(&1000);
        costs.map(|cost| cost == low)
    }

    /// A liquid of `kind` at `depth` flows into `pos` (if it can): it takes
    /// the place of air or a block it breaks, or fills a liquid layer.
    fn flow_into<T: LiquidTarget>(
        &mut self,
        target: &mut T,
        pos: IVec3,
        kind: LiquidKind,
        depth: u8,
    ) {
        let layer = match Self::meets(target, pos, kind) {
            Meets::Air => Layer::Block,
            Meets::Breaks(state) => {
                target.wash(pos, state, kind);
                Layer::Block
            }
            Meets::Fills => Layer::Liquid,
            Meets::Fluid(_) | Meets::Blocked => return,
        };
        self.put(target, pos, kind, Some(depth), layer);
        self.placed(target, pos);
        self.rewrote(target, pos);
    }

    /// One tick of the liquid, or of the concrete powder, at `pos`.
    fn tick<T: LiquidTarget>(&mut self, target: &mut T, pos: IVec3) {
        let Some(fluid) = Self::fluid(target, pos) else {
            self.soak(target, pos);
            return;
        };
        let kind = fluid.kind;
        let step: i32 = match kind {
            LiquidKind::Lava => i32::from(self.lava.step),
            LiquidKind::Water => 1,
        };
        let mut level = i32::from(fluid.depth);
        if level > 0 {
            let mut low = -1;
            let mut sources = 0;
            for offset in SIDES {
                let Some(next) = Self::fluid(target, pos + offset) else {
                    continue;
                };
                if next.kind != kind {
                    continue;
                }
                let mut depth = i32::from(next.depth);
                if depth == 0 {
                    sources += 1;
                }
                if depth >= 8 {
                    depth = 0;
                }
                if low < 0 || depth < low {
                    low = depth;
                }
            }
            let mut new = low + step;
            if new >= 8 || low < 0 {
                new = -1;
            }
            if let Some(above) = Self::fluid(target, pos + IVec3::Y)
                && above.kind == kind
            {
                let above = i32::from(above.depth);
                new = if above >= 8 { above } else { above + 8 };
            }
            if sources >= 2 && kind == LiquidKind::Water {
                let below = pos + IVec3::NEG_Y;
                if Self::blocks_flow(target, below, kind) || Self::is_source(target, below, kind) {
                    new = 0;
                }
            }
            if new != level {
                level = new;
                let depth = u8::try_from(new).ok();
                self.put(target, pos, kind, depth, fluid.layer);
                if depth.is_some() {
                    let delay = self.delay(kind);
                    self.schedule(pos, delay);
                }
                self.rewrote(target, pos);
            }
        }
        if level < 0 {
            return;
        }
        let below = pos + IVec3::NEG_Y;
        // Still water beside powder hardens it once woken (BDS), though the
        // water itself does not change. Water inside a block does not: powder
        // that other water reached in this tick waits for its own.
        if kind == LiquidKind::Water && fluid.layer == Layer::Block {
            self.soak(target, below);
            for offset in SIDES {
                self.soak(target, pos + offset);
            }
        }
        if kind == LiquidKind::Lava
            && Self::fluid(target, below).is_some_and(|f| f.kind == LiquidKind::Water)
        {
            target.write(below, self.states.stone);
            target.hiss(below);
            self.rewrote(target, below);
            return;
        }
        if Self::can_enter(target, below, kind) {
            let depth = if level >= 8 { level } else { level + 8 };
            self.flow_into(target, below, kind, depth as u8);
        } else if level == 0 || Self::blocks_flow(target, below, kind) {
            let next = if level >= 8 { 1 } else { level + step };
            if next >= 8 {
                return;
            }
            let ways = Self::directions(target, pos, kind);
            let exits = Self::exits(target, pos, fluid);
            for (i, offset) in SIDES.iter().enumerate() {
                if ways[i] && exits[i] {
                    self.flow_into(target, pos + *offset, kind, next as u8);
                }
            }
        }
    }

    /// The turn of `chunk`: its ticks due before `until`, in the order they were
    /// scheduled.
    fn tick_chunk<T: LiquidTarget>(&mut self, target: &mut T, chunk: Column, until: Due) {
        let now = self.clock.of(chunk);
        while let Some(pos) = self.waits.pop(chunk, now, until) {
            self.pending.remove(&pos);
            self.tick(target, pos);
        }
    }

    /// Run one game tick beside a player: the chunks around those with ticks take
    /// their turns, in an order of the engine's own.
    #[cfg(test)]
    pub(crate) fn step<T: LiquidTarget>(&mut self, target: &mut T) {
        let mut ticking: HashSet<Column> = self.order.order().iter().copied().collect();
        for (x, z) in self.waits.chunks() {
            if !ticking.contains(&(x, z)) {
                ticking.extend((-3..=3).flat_map(|dx| (-3..=3).map(move |dz| (x + dx, z + dz))));
            }
        }
        let mut ticking: Vec<Column> = ticking.into_iter().collect();
        ticking.sort_unstable();
        self.order.next(ticking, true);
        for (chunk, place) in self.order.order().to_vec().into_iter().zip(0..) {
            self.order.turn(Some(place));
            self.clock = self.order.clock().clone();
            self.tick_chunk(target, chunk, (u64::MAX, u64::MAX));
        }
        self.order.turn(None);
        self.clock = self.order.clock().clone();
    }
}

/// Which storage a block set at a position keeps for the water there: a
/// block that holds water keeps a water source in its liquid layer; air
/// set over a block holding water leaves that water as the block; a block that
/// brings its own water ([`brings_water`]) has a source wherever it is set;
/// anything else clears the liquid layer. Returns `(block, liquid layer)`.
///
/// The water a block brings is called `flowing_water`, as BDS 1.26.51 tells its clients
/// of kelp and seagrass set into air (`measured/liquids/liquids_logged.json`,
/// `self_watered`); what it is set into keeps its name, and so does the water of all
/// 10,700 such blocks in 902 sections of worlds BDS generated. In the first layer
/// BDS never has it: left alone, or to another block, it is `water` again.
pub(crate) fn stored(
    registry: &BlockRegistry,
    old_block: u32,
    old_layer: u32,
    new_block: u32,
) -> (u32, u32) {
    let air = *crate::world::chunk::blocks::AIR;
    let source = |state: u32| {
        registry
            .liquid_state(state)
            .is_some_and(|l| l.kind == LiquidKind::Water && l.depth == 0)
    };
    let held = if registry.liquid_state(old_layer).is_some() {
        Some(old_layer)
    } else if stood_in_water(registry, old_block, new_block) {
        Some(*crate::world::chunk::blocks::WATER)
    } else {
        None
    };
    let water = held.or_else(|| source(old_block).then_some(old_block));
    let own = *crate::world::chunk::blocks::FLOWING_WATER;
    let Some(water) = water else {
        let brought = if !brings_water(registry, new_block) {
            air
        } else if registry.liquid_state(old_block).is_some() {
            // Set into water that runs, it makes a source of it.
            *crate::world::chunk::blocks::WATER
        } else {
            own
        };
        return (new_block, brought);
    };
    // Only the plant that brought it has it by that name.
    let water = if water == own && !brings_water(registry, new_block) {
        *crate::world::chunk::blocks::WATER
    } else {
        water
    };
    if new_block == air && held.is_some() {
        return (water, air);
    }
    if holds_water(registry, new_block) {
        return (new_block, water);
    }
    (new_block, air)
}

/// Whether BDS 1.26.51 puts a water source into the block `state` when it is
/// set into the open: live coral fans, kelp, seagrass and live sea pickles, the
/// blocks that leave water behind when they go (`block_updates/support.json`;
/// the layer itself is in the packets of `liquids/liquids_logged.json`). A
/// player's click never sets one out of water.
pub(crate) fn brings_water(registry: &BlockRegistry, state: u32) -> bool {
    let Some(entry) = registry.get_by_runtime_id(state) else {
        return false;
    };
    match entry.block_id() {
        BlockId::KELP | BlockId::SEAGRASS => true,
        BlockId::SEA_PICKLE => entry.state_value(state, "dead_bit") == Some(StateValue::Byte(0)),
        _ => {
            let id = entry.string_id.as_str();
            (id.ends_with("_coral_fan") || id.ends_with("_coral_wall_fan"))
                && !id.starts_with("minecraft:dead_")
        }
    }
}

/// Whether the block `old`, whose liquid layer is empty, stood in water that
/// the block `new` finds. Worlds from the Bedrock-style generator have no liquid
/// layer under their water plants. Kelp and seagrass never stand dry; a fan or a
/// pickle does once a bucket took its water, so that is given back only when
/// nothing takes its place.
fn stood_in_water(registry: &BlockRegistry, old: u32, new: u32) -> bool {
    registry.is(old, BlockId::KELP)
        || registry.is(old, BlockId::SEAGRASS)
        || new == *crate::world::chunk::blocks::AIR && brings_water(registry, old)
}

/// The measured liquid facts of the block `state` (`liquids/blocks.json`).
fn facts(registry: &BlockRegistry, state: u32) -> Option<&'static LiquidBlock> {
    let entry = registry.get_by_runtime_id(state)?;
    unastar_data::liquids::blocks().get(&entry.string_id)
}

/// What a liquid of `kind` spreading beside it does to the block `state`.
pub(crate) fn reaction(
    registry: &BlockRegistry,
    state: u32,
    kind: LiquidKind,
) -> Option<&'static Reaction> {
    facts(registry, state).map(|facts| match kind {
        LiquidKind::Water => &facts.water,
        LiquidKind::Lava => &facts.lava,
    })
}

/// Whether the block `state` keeps water set into it (`liquid_holders`), or
/// takes in spreading water (`liquid_blocks_water`). A bubble column keeps the
/// water it was made of (`docs/quirks/bds.md`, teleport and fill).
pub(crate) fn holds_water(registry: &BlockRegistry, state: u32) -> bool {
    registry.is(state, BlockId::BUBBLE_COLUMN)
        || facts(registry, state)
            .is_some_and(|facts| facts.holds_water() || facts.water == Reaction::Fills)
}

/// Index of `side` in [`SIDES`].
fn side_index(side: Side) -> usize {
    match side {
        Side::West => 0,
        Side::East => 1,
        Side::North => 2,
        Side::South => 3,
    }
}
