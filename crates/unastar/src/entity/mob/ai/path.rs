//! Walk-path requests, target ground resolution and random positions.
//!
//! Paths come from [`crate::entity::navigation::find_weighed_path`]; this module
//! turns a mob's `minecraft:navigation.walk` policy into the per-state
//! permission table it needs and resolves goal targets (random stroll and
//! panic positions, a player's or parent's column) onto walkable ground.
//!
//! Door cells follow BDS's door node classification ([`door_passage`]): a
//! mob without `can_pass_doors` treats every door as a wall; a door-breaking
//! mob (`minecraft:annotation.break_door`) crosses closed wooden doors, and
//! closed iron ones with `can_open_iron_doors`; `can_open_doors` crosses
//! closed doors. Everything else meets a door's collision shape as it is:
//! a closed door is a wall, an open one leaves its doorway free.

use std::cell::Cell;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use parking_lot::Mutex;
use rand::Rng;
use rand::rngs::StdRng;

use crate::entity::components::PhysicsBody;
use crate::entity::mob::components::WalkNavigationConfig;
use crate::entity::mob::components::blocks::NamedBlocks;
use crate::entity::mob::components::village_walks::PreferredPath;
use crate::entity::mob::constants::{
    DOOR_HINGE_STATE, DOOR_OPEN_STATE, FLY_NODE_BUDGET, GRASS_WALK_TARGET_SCORE,
    PATH_DAMAGING_BLOCKS, PATH_ESTIMATE_WEIGHT, PATH_MAX_DROP, PATH_MAX_RANGE, RANDOM_POS_ATTEMPTS,
};
use crate::entity::navigation::swim::{SwimCell, SwimPathRequest, SwimScratch, find_swim_path};
use crate::entity::navigation::{
    NavigationScratch, WalkBlockRole, WalkMovement, WalkNavigation, WalkPathOutcome,
    WalkPathRequest, find_weighed_path,
};
use crate::entity::systems::physics::contact::{lava_feet, standing_top};
use crate::entity::systems::physics::{
    BlockSource, LayeredBlocks, cell_liquid, chunk_layer, collect_block_boxes, collides_with_blocks,
};
use crate::registry::BlockRegistry;
use crate::registry::block::BlockId;
use crate::registry::block::{LiquidKind, StateValue};
use crate::registry::collision::Aabb;
use crate::world::chunk::ChunkRevision;
use crate::world::chunk::blocks::AIR;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords};

/// Retained nodes per path search. A bound on search work, not a behaviour
/// value: a breadth-first search over the whole [`PATH_MAX_RANGE`] square
/// around the mob stays within it on open ground.
const PATH_NODE_BUDGET: usize = 2048;
/// Retained nodes of a search that weighs its blocks, before it is done again
/// without weights. Ways on open ground, hills and stairs take under a tenth.
const WEIGHED_NODE_BUDGET: usize = 512;
/// How far beside the straight way a search looks for a cheaper block.
const ASIDE: i32 = 4;
/// Search nodes all walkers of a tick share, but for what the last search of it
/// goes over: a bound on search work, not a behaviour value.
const WALK_NODES_PER_TICK: usize = 4 * PATH_NODE_BUDGET;
/// Ticks a failed search stands while nothing changes that it is known to
/// depend on.
const FAILED_SEARCH_TICKS: u64 = 100;
/// The same for a mob that has moved within its block since: from there it may
/// fit through where it did not.
const MOVED_SEARCH_TICKS: u64 = 20;
/// Failed searches a mob remembers. A chase makes up to five in a tick.
const FAILED_SEARCHES_KEPT: usize = 8;
/// Chunks to each side of its own that a walk search from anywhere in it reads.
const CHUNKS_ASIDE: i32 = 2;
const CHUNKS_ACROSS: usize = 2 * CHUNKS_ASIDE as usize + 1;

const WATER: u8 = 1;
const DAMAGING: u8 = 2;
const GRASS: u8 = 4;
/// Any door half (wooden, copper or iron).
const DOOR: u8 = 8;
const IRON_DOOR: u8 = 16;
/// A door state that is open. A search asks for the state a door half
/// collides as, which has the whole door's open bit.
const OPEN: u8 = 32;

/// Navigation facts per block runtime state, built once from the registry.
#[derive(Resource, Debug, Clone, Default)]
pub struct PathBlockTable {
    flags: Arc<[u8]>,
}

impl PathBlockTable {
    pub fn new(registry: &BlockRegistry) -> Self {
        let mut flags = Vec::new();
        for entry in registry.iter() {
            let base = if PATH_DAMAGING_BLOCKS.contains(&entry.block_id()) {
                DAMAGING
            } else if entry.block_id() == BlockId::GRASS_BLOCK {
                GRASS
            } else if entry
                .state_value(entry.min_state_id, DOOR_HINGE_STATE)
                .is_some()
            {
                if entry.block_id() == BlockId::IRON_DOOR {
                    DOOR | IRON_DOOR
                } else {
                    DOOR
                }
            } else {
                0
            };
            for id in entry.min_state_id..=entry.max_state_id {
                let index = id as usize;
                if flags.len() <= index {
                    flags.resize(index + 1, 0);
                }
                let liquid = match registry.liquid_state(id).map(|state| state.kind) {
                    Some(LiquidKind::Water) => WATER,
                    Some(LiquidKind::Lava) => DAMAGING,
                    None => 0,
                };
                let open = if base & DOOR != 0
                    && entry.state_value(id, DOOR_OPEN_STATE) == Some(StateValue::Byte(1))
                {
                    OPEN
                } else {
                    0
                };
                flags[index] = base | liquid | open;
            }
        }
        Self {
            flags: flags.into(),
        }
    }

    fn get(&self, runtime_id: u32) -> u8 {
        self.flags.get(runtime_id as usize).copied().unwrap_or(0)
    }

    fn is_water(&self, runtime_id: u32) -> bool {
        self.get(runtime_id) & WATER != 0
    }

    fn is_grass(&self, runtime_id: u32) -> bool {
        self.get(runtime_id) & GRASS != 0
    }

    /// Whether standing in or on `runtime_id` hurts (lava, fire, cactus).
    pub fn is_damaging(&self, runtime_id: u32) -> bool {
        self.get(runtime_id) & DAMAGING != 0
    }

    /// Whether `runtime_id` is a door half (wooden, copper or iron).
    pub fn is_door(&self, runtime_id: u32) -> bool {
        self.get(runtime_id) & DOOR != 0
    }

    /// Whether `runtime_id` is an iron door half.
    pub fn is_iron_door(&self, runtime_id: u32) -> bool {
        self.get(runtime_id) & IRON_DOOR != 0
    }
}

/// The walk policy of one search: which states the body may occupy or stand
/// on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WalkPolicy<'a> {
    pub avoid_water: bool,
    pub avoid_damage_blocks: bool,
    pub can_jump: bool,
    /// Lift of one jump (the apex of the jump impulse under living gravity).
    pub jump_height: f64,
    pub can_pass_doors: bool,
    pub can_open_doors: bool,
    pub can_open_iron_doors: bool,
    /// The mob breaks doors (`minecraft:annotation.break_door`) or opens them
    /// (`minecraft:annotation.open_door`).
    pub door_breaker: bool,
    /// The mob swims toward its goal while in water (`navigation::swim`).
    pub can_swim: bool,
    pub can_breach: bool,
    pub can_walk: bool,
    /// `blocks_to_avoid`: it neither walks through nor onto these.
    pub shuns: Option<&'a NamedBlocks>,
}

impl WalkPolicy<'_> {
    pub fn new(
        walk: Option<&WalkNavigationConfig>,
        door_breaker: bool,
        jump_power: f32,
        gravity: f64,
    ) -> Self {
        let walk = walk.copied();
        Self {
            avoid_water: walk.is_some_and(|w| w.avoid_water),
            avoid_damage_blocks: walk.is_some_and(|w| w.avoid_damage_blocks),
            can_jump: walk.is_some_and(|w| w.can_jump),
            jump_height: jump_apex(jump_power, gravity),
            can_pass_doors: walk.is_some_and(|w| w.can_pass_doors),
            can_open_doors: walk.is_some_and(|w| w.can_open_doors),
            can_open_iron_doors: walk.is_some_and(|w| w.can_open_iron_doors),
            door_breaker,
            can_swim: walk.is_some_and(|w| w.can_swim),
            can_breach: walk.is_some_and(|w| w.can_breach),
            can_walk: walk.is_some_and(|w| w.can_walk),
            shuns: None,
        }
    }

    /// This policy but for the blocks it shuns.
    fn without_shuns(self) -> WalkPolicy<'static> {
        WalkPolicy {
            avoid_water: self.avoid_water,
            avoid_damage_blocks: self.avoid_damage_blocks,
            can_jump: self.can_jump,
            jump_height: self.jump_height,
            can_pass_doors: self.can_pass_doors,
            can_open_doors: self.can_open_doors,
            can_open_iron_doors: self.can_open_iron_doors,
            door_breaker: self.door_breaker,
            can_swim: self.can_swim,
            can_breach: self.can_breach,
            can_walk: self.can_walk,
            shuns: None,
        }
    }
}

/// How a path search treats one block state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Passage {
    /// Not a door, or a door met as its collision shape (closed: a wall;
    /// open: its doorway is free).
    Shape,
    /// A door the body crosses as if it were empty (it opens or breaks it).
    Through,
    /// A door cell the body never enters.
    Wall,
}

/// BDS's door node classification for a block state with `flags`. A
/// door-breaking mob (and a door-opening one, which unastar has none of yet)
/// classifies doors itself: none without `can_pass_doors`; open doors by
/// shape; closed iron doors with `can_open_iron_doors`, closed wooden ones
/// with `can_open_doors` or as a breaker. Other mobs cross closed doors with
/// `can_open_doors`, meet them as walls without `can_pass_doors`, and
/// otherwise as their shape.
fn door_passage(policy: &WalkPolicy<'_>, flags: u8) -> Passage {
    if flags & DOOR == 0 {
        return Passage::Shape;
    }
    if !policy.door_breaker {
        return if policy.can_open_doors {
            Passage::Through
        } else if policy.can_pass_doors {
            Passage::Shape
        } else {
            Passage::Wall
        };
    }
    if !policy.can_pass_doors {
        return Passage::Wall;
    }
    if flags & OPEN != 0 {
        return Passage::Shape;
    }
    let crosses = if flags & IRON_DOOR != 0 {
        policy.can_open_iron_doors
    } else {
        policy.can_open_doors || policy.door_breaker
    };
    if crosses {
        Passage::Through
    } else {
        Passage::Wall
    }
}

/// Height gained by a ground jump with initial velocity `power` under the
/// living tick (`move; v = (v - g) * 0.98`).
fn jump_apex(power: f32, gravity: f64) -> f64 {
    use crate::entity::mob::constants::LIVING_VERTICAL_DRAG;
    let mut velocity = f64::from(power);
    let mut height = 0.0;
    while velocity > 0.0 && gravity > 0.0 {
        height += velocity;
        velocity = (velocity - gravity) * LIVING_VERTICAL_DRAG;
    }
    height
}

/// Search a walk path from `start` to `goal` into `out`. Water is never
/// forbidden for a body that is already in it, so a wading mob can leave.
/// With `preferred` a step costs what it is long, what the block it ends on
/// costs and, up a block, the cost of a jump: a mob goes round by the path.
#[allow(clippy::too_many_arguments)]
pub fn find_path(
    blocks: &impl BlockSource,
    table: &PathBlockTable,
    body: &PhysicsBody,
    policy: WalkPolicy<'_>,
    preferred: Option<&PreferredPath>,
    in_water: bool,
    start: DVec3,
    goal: DVec3,
    scratch: &mut NavigationScratch,
    out: &mut WalkNavigation,
) -> bool {
    let request = WalkPathRequest {
        start,
        goal,
        max_range: PATH_MAX_RANGE,
        node_budget: PATH_NODE_BUDGET,
        step_height: body.step_height,
        jump_height: if policy.can_jump {
            policy.jump_height
        } else {
            0.0
        },
        max_drop: preferred.map_or(PATH_MAX_DROP, |path| path.max_fall),
    };
    let forbid = (if policy.avoid_water && !in_water {
        WATER
    } else {
        0
    }) | (if policy.avoid_damage_blocks {
        DAMAGING
    } else {
        0
    });
    let permitted = |id, role: WalkBlockRole| {
        let flags = table.get(id);
        let passage = door_passage(&policy, flags);
        let shunned = role != WalkBlockRole::Collides
            && policy.shuns.is_some_and(|blocks| blocks.contains(id));
        if shunned {
            return false;
        }
        match role {
            WalkBlockRole::Occupied => flags & forbid == 0 && passage != Passage::Wall,
            WalkBlockRole::Support => flags & forbid == 0,
            WalkBlockRole::Collides => passage != Passage::Through,
        }
    };
    scratch.spent = 0;
    if let Some(path) = preferred {
        let cheapest = cheapest_between(blocks, path, start, goal);
        let request = WalkPathRequest {
            node_budget: WEIGHED_NODE_BUDGET,
            ..request
        };
        let outcome = find_weighed_path(
            blocks,
            body,
            request,
            scratch,
            out,
            permitted,
            |feet, movement| {
                let below = (feet - DVec3::Y * 1.0e-3).floor().as_ivec3();
                let block = blocks.block_at(below).map_or(0.0, |state| path.cost(state));
                let jumps = movement == WalkMovement::Jump;
                block + if jumps { path.jump_cost } else { 0.0 }
            },
            |feet, goal| {
                let climb = (goal.y - feet.y).max(0.0) * path.jump_cost;
                PATH_ESTIMATE_WEIGHT * ((1.0 + cheapest) * feet.distance(goal) + climb)
            },
        );
        scratch.spent = scratch.nodes_kept();
        match outcome {
            WalkPathOutcome::Found => return true,
            WalkPathOutcome::Unreachable => return false,
            // Any way is better than none.
            WalkPathOutcome::BudgetExceeded => {}
        }
    }
    let outcome = find_weighed_path(
        blocks,
        body,
        request,
        scratch,
        out,
        permitted,
        |_, _| 0.0,
        |feet, goal| PATH_ESTIMATE_WEIGHT * feet.distance(goal),
    );
    scratch.spent += scratch.nodes_kept();
    outcome == WalkPathOutcome::Found
}

/// What the cheapest block costs that a walk from `start` to `goal` may take:
/// one at most [`ASIDE`] blocks beside the straight line and a block above or
/// below it. Without a path there the search must not look for one everywhere.
fn cheapest_between(
    blocks: &impl BlockSource,
    path: &PreferredPath,
    start: DVec3,
    goal: DVec3,
) -> f64 {
    let way = goal - start;
    let steps = way.x.abs().max(way.z.abs()).min(PATH_MAX_RANGE).ceil() as i32;
    let across = if way.x.abs() > way.z.abs() {
        IVec3::Z
    } else {
        IVec3::X
    };
    let mut cheapest = f64::INFINITY;
    for step in 0..=steps {
        let on = start + way * (f64::from(step) / f64::from(steps.max(1)));
        let ground = (on - DVec3::Y * 0.5).floor().as_ivec3();
        for aside in -ASIDE..=ASIDE {
            for up in -1..=1 {
                let block = ground + across * aside + IVec3::Y * up;
                let state = blocks.block_at(block);
                if let Some(state) = state.filter(|state| *state != *AIR) {
                    cheapest = cheapest.min(path.cost(state));
                }
            }
        }
        if cheapest <= 0.0 {
            return 0.0;
        }
    }
    if cheapest.is_finite() { cheapest } else { 0.0 }
}

/// Search buffers the mobs of a dimension share, as they think one after another.
#[derive(Debug, Default)]
pub struct PathfinderScratch {
    pub(super) walk: NavigationScratch,
    pub(super) swim: SwimScratch,
}

fn loaded_chunk(world: &World, (x, z): (i32, i32)) -> Option<&ChunkData> {
    let chunk = world.get_resource::<ChunkManager>()?.get_by_coords(x, z)?;
    world.get(chunk)
}

/// The blocks of `world` as one walk search reads them: it looks up each chunk
/// once, and which it read is known afterwards.
pub(super) struct SearchedBlocks<'w> {
    world: &'w World,
    registry: &'w BlockRegistry,
    corner: (i32, i32),
    /// By x, then z, from `corner`: `None` until read.
    chunks: [Cell<Option<Option<&'w ChunkData>>>; CHUNKS_ACROSS * CHUNKS_ACROSS],
    /// Whether it read a block outside of them.
    strayed: Cell<bool>,
}

impl<'w> SearchedBlocks<'w> {
    pub(super) fn around(world: &'w World, start: DVec3) -> Self {
        let block = start.floor().as_ivec3();
        let (x, z) = world_to_chunk_coords(block.x, block.z);
        Self {
            world,
            registry: world.registry(),
            corner: (x - CHUNKS_ASIDE, z - CHUNKS_ASIDE),
            chunks: Default::default(),
            strayed: Cell::new(false),
        }
    }

    fn chunk(&self, at: (i32, i32)) -> Option<&'w ChunkData> {
        let across = 0..CHUNKS_ACROSS as i32;
        let (x, z) = (at.0 - self.corner.0, at.1 - self.corner.1);
        if !across.contains(&x) || !across.contains(&z) {
            self.strayed.set(true);
            return loaded_chunk(self.world, at);
        }
        let slot = &self.chunks[x as usize * CHUNKS_ACROSS + z as usize];
        slot.get().unwrap_or_else(|| {
            let chunk = loaded_chunk(self.world, at);
            slot.set(Some(chunk));
            chunk
        })
    }

    /// The chunks it read and what they held.
    fn read(&self) -> impl Iterator<Item = ((i32, i32), Option<ChunkRevision>)> {
        self.chunks.iter().enumerate().filter_map(|(slot, chunk)| {
            let x = self.corner.0 + (slot / CHUNKS_ACROSS) as i32;
            let z = self.corner.1 + (slot % CHUNKS_ACROSS) as i32;
            Some(((x, z), chunk.get()?.map(|chunk| chunk.inner.revision())))
        })
    }
}

impl BlockSource for SearchedBlocks<'_> {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        let chunk = self.chunk(world_to_chunk_coords(pos.x, pos.z))?;
        Some(chunk_layer(chunk, pos, 0))
    }

    fn registry(&self) -> &BlockRegistry {
        self.registry
    }

    fn brightness_at(&self, pos: IVec3) -> Option<u8> {
        self.world.brightness_at(pos)
    }

    fn build_range(&self) -> Range<i32> {
        self.world.build_range()
    }
}

/// What a walk search goes by besides its ends and the blocks. What it shuns and
/// prefers comes from the mob's definition ([`FailedSearches::forget`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Walker {
    body: PhysicsBody,
    policy: WalkPolicy<'static>,
    in_water: bool,
}

/// The walk searches of a mob that found no way. A stuck one asks for the same
/// place on every tick, and each search that fails looks everywhere.
#[derive(Debug, Default)]
pub(super) struct FailedSearches {
    walker: Option<Walker>,
    searches: Vec<FailedSearch>,
}

#[derive(Debug)]
struct FailedSearch {
    tick: u64,
    start: DVec3,
    goal: DVec3,
    /// It got away from its start: what it found holds for the whole block.
    left_start: bool,
    /// The chunks it read.
    chunks: Vec<((i32, i32), Option<ChunkRevision>)>,
}

impl FailedSearch {
    fn holds(&self, world: &World, tick: u64, start: DVec3) -> bool {
        let stands = if start == self.start {
            FAILED_SEARCH_TICKS
        } else if self.left_start && self.starts_in_block_of(start) && start.y == self.start.y {
            MOVED_SEARCH_TICKS
        } else {
            return false;
        };
        let unchanged = |&(at, revision): &((i32, i32), Option<ChunkRevision>)| {
            loaded_chunk(world, at).map(|chunk| chunk.inner.revision()) == revision
        };
        tick.saturating_sub(self.tick) < stands && self.chunks.iter().all(unchanged)
    }

    fn starts_in_block_of(&self, start: DVec3) -> bool {
        self.start.floor() == start.floor()
    }
}

impl FailedSearches {
    /// The mob's definition changed.
    pub(super) fn forget(&mut self) {
        self.searches.clear();
    }

    /// The next searches are of such a walker: what another could not do says
    /// nothing about it.
    pub(super) fn walk_as(&mut self, body: &PhysicsBody, policy: WalkPolicy<'_>, in_water: bool) {
        let walker = Walker {
            body: *body,
            policy: policy.without_shuns(),
            in_water,
        };
        if self.walker != Some(walker) {
            self.walker = Some(walker);
            self.searches.clear();
        }
    }

    /// Whether a search from `start` to `goal` in `tick` is known to fail.
    pub(super) fn knows(&self, world: &World, tick: u64, start: DVec3, goal: DVec3) -> bool {
        let mut searches = self.searches.iter();
        searches.any(|known| known.goal == goal && known.holds(world, tick, start))
    }

    /// Remember that the search over `blocks` failed after it kept `nodes`.
    pub(super) fn note(
        &mut self,
        blocks: &SearchedBlocks<'_>,
        tick: u64,
        (start, goal): (DVec3, DVec3),
        nodes: usize,
    ) {
        if blocks.strayed.get() {
            return;
        }
        let same = |known: &FailedSearch| known.goal == goal && known.starts_in_block_of(start);
        let slot = if let Some(slot) = self.searches.iter().position(same) {
            slot
        } else if self.searches.len() < FAILED_SEARCHES_KEPT {
            self.searches.push(FailedSearch {
                tick,
                start,
                goal,
                left_start: false,
                chunks: Vec::new(),
            });
            self.searches.len() - 1
        } else {
            let oldest = self.searches.iter().enumerate();
            oldest
                .min_by_key(|(_, known)| known.tick)
                .map_or(0, |(slot, _)| slot)
        };
        let known = &mut self.searches[slot];
        known.tick = tick;
        known.start = start;
        known.goal = goal;
        known.left_start = nodes > 1;
        known.chunks.clear();
        known.chunks.extend(blocks.read());
    }
}

/// The search nodes the walkers of a tick have kept.
///
/// They share [`WALK_NODES_PER_TICK`], in the order they think in. That order
/// starts each tick at the first one that got none in the last
/// ([`Self::order`]), so that everybody's turn comes round however
/// many search.
#[derive(Resource, Debug)]
pub struct WalkBudget {
    /// The nodes of a tick.
    nodes: usize,
    tick: AtomicU64,
    kept: AtomicUsize,
    first_refused: Mutex<Option<Entity>>,
}

impl Default for WalkBudget {
    fn default() -> Self {
        Self::of(WALK_NODES_PER_TICK)
    }
}

impl WalkBudget {
    /// One with `nodes` a tick.
    pub(in crate::entity::mob) fn of(nodes: usize) -> Self {
        Self {
            nodes,
            tick: AtomicU64::default(),
            kept: AtomicUsize::default(),
            first_refused: Mutex::default(),
        }
    }

    /// Whether another search fits into `tick`. If not, `mob` is remembered, unless
    /// it searched in this tick already: one that asks for several places has had
    /// its turn then, and would hold all others up if it began the next tick.
    pub(super) fn allows(&self, tick: u64, mob: Entity, turn: &mut SearchTurn) -> bool {
        if self.tick.swap(tick, Ordering::Relaxed) != tick {
            self.kept.store(0, Ordering::Relaxed);
        }
        let allows = self.kept.load(Ordering::Relaxed) < self.nodes;
        if allows {
            turn.searched = Some(tick);
        } else if turn.searched != Some(tick) {
            turn.refused = Some(tick);
            self.first_refused.lock().get_or_insert(mob);
        }
        allows
    }

    /// The nodes kept in the last tick somebody searched in (tests).
    #[cfg(test)]
    pub(in crate::entity::mob) fn kept(&self) -> usize {
        self.kept.load(Ordering::Relaxed)
    }

    pub(super) fn keep(&self, nodes: usize) {
        self.kept.fetch_add(nodes, Ordering::Relaxed);
    }

    /// Start `mobs`, in the order they think in, at the first that got no search
    /// since the last call.
    pub(super) fn order<T>(&self, mobs: &mut [T], entity: impl Fn(&T) -> Entity) {
        let first = self.first_refused.lock().take();
        if let Some(at) = first.and_then(|first| mobs.iter().position(|mob| entity(mob) == first)) {
            mobs.rotate_left(at);
        }
    }
}

/// When a mob last searched, and when it last got no search at all.
#[derive(Debug, Default)]
pub struct SearchTurn {
    searched: Option<u64>,
    refused: Option<u64>,
}

impl SearchTurn {
    /// Whether the mob asked in `tick` and got no search.
    pub(super) fn refused_in(&self, tick: u64) -> bool {
        self.refused == Some(tick)
    }
}

/// Search a swim path from `start` to the target's feet `goal` into `out`
/// (`navigation::swim`): lava and damaging blocks count as solid, and water
/// that a block keeps (kelp, seagrass) as water. A mob that `starts_dry` may
/// step down banks on its way.
#[allow(clippy::too_many_arguments)]
pub fn find_swim(
    blocks: &impl LayeredBlocks,
    table: &PathBlockTable,
    body: &PhysicsBody,
    policy: WalkPolicy<'_>,
    start: DVec3,
    goal: DVec3,
    starts_dry: bool,
    scratch: &mut SwimScratch,
    out: &mut WalkNavigation,
) -> bool {
    let request = SwimPathRequest {
        start,
        goal,
        starts_dry,
        width: body.width,
        height: body.height,
        max_range: PATH_MAX_RANGE as i32,
        node_budget: PATH_NODE_BUDGET,
        can_breach: policy.can_breach,
        can_walk: policy.can_walk,
    };
    let outcome = find_swim_path(request, scratch, out, |pos| {
        let Some(state) = blocks.block_at(pos) else {
            return SwimCell::Solid;
        };
        if table.get(state) & DAMAGING != 0 || solid(blocks, pos) {
            SwimCell::Solid
        } else if cell_liquid(blocks, pos).is_some_and(|liquid| liquid.kind == LiquidKind::Water) {
            SwimCell::Water
        } else {
            SwimCell::Air
        }
    });
    // A partial route still brings the mob as close as the water lets it.
    !out.waypoints.is_empty() && outcome != WalkPathOutcome::BudgetExceeded
}

/// Whether a flyer with `policy` passes through the cell `pos`: loaded, with
/// nothing in it that collides, nor a door it may not use, and nothing its
/// navigation avoids (water never holds back one that is `in_water`).
pub(super) fn air_cell(
    blocks: &impl LayeredBlocks,
    table: &PathBlockTable,
    policy: &WalkPolicy<'_>,
    in_water: bool,
    pos: IVec3,
) -> bool {
    let Some(state) = blocks.block_at(pos) else {
        return false;
    };
    let flags = table.get(state);
    let avoided = policy.avoid_damage_blocks && flags & DAMAGING != 0
        || !policy.can_pass_doors && flags & DOOR != 0
        || policy.avoid_water
            && !in_water
            && cell_liquid(blocks, pos).is_some_and(|liquid| liquid.kind == LiquidKind::Water);
    !avoided && !solid(blocks, pos)
}

/// Search a flight from the first of `ends` to the second into `out`, through
/// the cells `open` accepts: the search of `navigation::swim` with the air as
/// its water. A route that only comes closer counts too.
pub(super) fn find_flight(
    body: &PhysicsBody,
    ends: (DVec3, DVec3),
    scratch: &mut SwimScratch,
    out: &mut WalkNavigation,
    open: impl Fn(IVec3) -> bool,
) -> bool {
    let request = SwimPathRequest {
        start: ends.0,
        goal: ends.1,
        starts_dry: false,
        width: body.width,
        height: body.height,
        max_range: PATH_MAX_RANGE as i32,
        node_budget: FLY_NODE_BUDGET,
        can_breach: false,
        can_walk: false,
    };
    find_swim_path(request, scratch, out, |cell| {
        if open(cell) {
            SwimCell::Water
        } else {
            SwimCell::Solid
        }
    });
    for waypoint in &mut out.waypoints {
        waypoint.movement = WalkMovement::Fly;
    }
    !out.waypoints.is_empty()
}

pub(super) fn solid(blocks: &impl BlockSource, pos: IVec3) -> bool {
    let min = pos.as_dvec3();
    collides_with_blocks(blocks, Aabb::new(min, min + DVec3::ONE))
}

/// Feet height on the column of block `column` (x/z) starting at block
/// `start_y`: move up out of solid blocks, then down onto the first block
/// with collision, within `[min_y, max_y]`. Returns the centre of the column
/// at the top of that block's collision shape.
pub fn settle(
    blocks: &impl BlockSource,
    column: IVec3,
    start_y: i32,
    min_y: i32,
    max_y: i32,
    boxes: &mut Vec<Aabb>,
) -> Option<DVec3> {
    let mut pos = IVec3::new(column.x, start_y.clamp(min_y, max_y), column.z);
    while solid(blocks, pos) {
        if pos.y >= max_y {
            return None;
        }
        pos.y += 1;
    }
    while !solid(blocks, pos - IVec3::Y) {
        if pos.y <= min_y {
            return None;
        }
        pos.y -= 1;
    }
    let centre = DVec3::new(
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    );
    boxes.clear();
    collect_block_boxes(
        blocks,
        Aabb::new(
            centre - DVec3::new(1.0e-4, 1.0, 1.0e-4),
            centre + DVec3::new(1.0e-4, -1.0e-4, 1.0e-4),
        ),
        boxes,
    );
    let top = boxes
        .iter()
        .map(|b| b.max.y)
        .fold(f64::NEG_INFINITY, f64::max);
    top.is_finite().then(|| DVec3::new(centre.x, top, centre.z))
}

/// [`settle`] for `body`: lava that carries it is ground.
fn settle_body(
    blocks: &impl BlockSource,
    body: &PhysicsBody,
    column: IVec3,
    start_y: i32,
    (min_y, max_y): (i32, i32),
    boxes: &mut Vec<Aabb>,
) -> Option<DVec3> {
    let on_lava = |cell: IVec3| {
        let feet = lava_feet(blocks, body, cell)?;
        Some(DVec3::new(
            f64::from(cell.x) + 0.5,
            feet,
            f64::from(cell.z) + 0.5,
        ))
    };
    if body.blocks.lava_depth.is_some() {
        // Down through the air to the lava, or up from inside it.
        let start = start_y.clamp(min_y, max_y);
        let lava = (min_y..=start)
            .rev()
            .map(|y| column.with_y(y))
            .take_while(|cell| !solid(blocks, *cell))
            .find_map(on_lava);
        if lava.is_some() {
            return lava;
        }
    }
    let ground = settle(blocks, column, start_y, min_y, max_y, boxes)?;
    Some(on_lava(ground.floor().as_ivec3()).unwrap_or(ground))
}

/// The walkable column below `point` (a player's or mob's feet): its block
/// column, settled within a few blocks, or the top of a block under it that
/// carries `body` without a collision shape (scaffolding).
pub fn ground_below(
    blocks: &impl BlockSource,
    body: &PhysicsBody,
    point: DVec3,
    boxes: &mut Vec<Aabb>,
) -> Option<DVec3> {
    let block = (point + DVec3::Y * 1.0e-3).floor().as_ivec3();
    let below = block - IVec3::Y;
    if let Some(top) = blocks
        .block_at(below)
        .and_then(|state| standing_top(blocks, below, state, body))
    {
        return Some(below.as_dvec3() + DVec3::new(0.5, top, 0.5));
    }
    let depth = PATH_MAX_DROP as i32 + 1;
    let reach = (block.y - depth, block.y + 1);
    settle_body(blocks, body, block, block.y, reach, boxes)
}

/// Up to [`RANDOM_POS_ATTEMPTS`] random walkable targets within `±xz`
/// horizontally and `±y` vertically of `feet`, best walk-target score first
/// (ties keep generation order). With `away`, offsets pointing toward it are
/// rejected. Candidates in water are rejected when the policy avoids water.
#[allow(clippy::too_many_arguments)]
pub fn random_targets(
    blocks: &impl BlockSource,
    table: &PathBlockTable,
    body: &PhysicsBody,
    rng: &mut StdRng,
    feet: DVec3,
    xz: i32,
    y: i32,
    away: Option<DVec3>,
    avoid_water: bool,
    boxes: &mut Vec<Aabb>,
    out: &mut Vec<(f32, DVec3)>,
) {
    out.clear();
    let origin = feet.floor().as_ivec3();
    let away = away.map(|from| DVec3::new(feet.x - from.x, 0.0, feet.z - from.z));
    for _ in 0..RANDOM_POS_ATTEMPTS {
        let dx = rng.gen_range(-xz..=xz);
        let dy = rng.gen_range(-y..=y);
        let dz = rng.gen_range(-xz..=xz);
        if let Some(direction) = away
            && f64::from(dx) * direction.x + f64::from(dz) * direction.z < 0.0
        {
            continue;
        }
        let column = origin + IVec3::new(dx, 0, dz);
        let reach = (origin.y - y, origin.y + y);
        let Some(target) = settle_body(blocks, body, column, origin.y + dy, reach, boxes) else {
            continue;
        };
        let feet_block = target.floor().as_ivec3();
        if avoid_water
            && blocks
                .block_at(feet_block)
                .is_some_and(|id| table.is_water(id))
        {
            continue;
        }
        let below = (target - DVec3::Y * 1.0e-3).floor().as_ivec3();
        let score = if blocks.block_at(below).is_some_and(|id| table.is_grass(id)) {
            GRASS_WALK_TARGET_SCORE
        } else {
            0.0
        };
        out.push((score, target));
    }
    // Stable: equal scores keep generation order.
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::mob::components::blocks::ShunnedBlocks;
    use crate::entity::systems::physics::tests::TestBlocks;
    use crate::server::game::types::BlockRegistryResource;
    use crate::world::WorldConfig;
    use crate::world::chunk::Chunk;
    use crate::world::ecs::{ChunkPosition, world_to_local_coords};

    fn policy(
        door_breaker: bool,
        can_pass_doors: bool,
        can_open_doors: bool,
        can_open_iron_doors: bool,
    ) -> WalkPolicy<'static> {
        WalkPolicy {
            avoid_water: false,
            avoid_damage_blocks: false,
            can_jump: true,
            jump_height: jump_apex(0.42, 0.08),
            can_pass_doors,
            can_open_doors,
            can_open_iron_doors,
            door_breaker,
            can_swim: false,
            can_breach: false,
            can_walk: true,
            shuns: None,
        }
    }

    /// A door half of `name` whose closed panel stands across the x axis.
    fn door_state(name: &str, upper: bool, open: bool) -> u32 {
        let entry = BlockRegistry::vanilla().get_by_name(name).unwrap();
        let set = |state, property, value| entry.with_state_value(state, property, value).unwrap();
        let mut boxes = Vec::new();
        let facing = ["north", "south", "east", "west"]
            .into_iter()
            .map(|direction| {
                set(
                    entry.default_state_id,
                    "minecraft:cardinal_direction",
                    StateValue::Str(direction),
                )
            })
            .find(|&state| {
                boxes.clear();
                crate::registry::collision::block_collision_boxes(
                    set(state, "open_bit", StateValue::Byte(0)),
                    &mut boxes,
                );
                boxes[0].max.x - boxes[0].min.x < 0.5
            })
            .unwrap();
        let state = set(facing, "upper_block_bit", StateValue::Byte(u8::from(upper)));
        set(state, "open_bit", StateValue::Byte(u8::from(open)))
    }

    /// A stone floor at y = 0 split by a two-high stone wall at x = 1 whose
    /// only gap at z = 0 holds a door of `name`.
    fn walled(name: &str, open: bool) -> TestBlocks {
        let mut blocks = TestBlocks::floor("minecraft:stone", 0);
        for z in -4..=4 {
            for y in 1..=2 {
                blocks.set(IVec3::new(1, y, z), "minecraft:stone");
            }
        }
        blocks.set_state(IVec3::new(1, 1, 0), door_state(name, false, open));
        blocks.set_state(IVec3::new(1, 2, 0), door_state(name, true, open));
        blocks
    }

    fn crosses(blocks: &TestBlocks, policy: WalkPolicy<'_>) -> bool {
        let table = PathBlockTable::new(BlockRegistry::vanilla());
        let mut out = WalkNavigation::default();
        find_path(
            blocks,
            &table,
            &PhysicsBody::living(0.6, 1.9),
            policy,
            None,
            false,
            DVec3::new(-1.5, 1.0, 0.5),
            DVec3::new(3.5, 1.0, 0.5),
            &mut NavigationScratch::default(),
            &mut out,
        )
    }

    /// `blocks_to_avoid`: a row of trapdoors on the floor is a wall to a breeze
    /// and powder snow in it one to a goat, whose own navigations say so.
    #[test]
    fn blocks_to_avoid_are_neither_walked_on_nor_through() {
        for (mob, avoided) in [
            ("minecraft:breeze", "minecraft:trapdoor"),
            ("minecraft:breeze", "minecraft:copper_trapdoor"),
            ("minecraft:goat", "minecraft:powder_snow"),
        ] {
            let source = unastar_data::actor_definitions::get(mob).unwrap();
            let walk = &source.components["minecraft:navigation.walk"];
            let shunned = ShunnedBlocks::of(&serde_json::from_value(walk.clone()).unwrap())
                .unwrap()
                .expect(mob);
            let mut blocks = TestBlocks::floor("minecraft:stone", 0);
            for z in -4..=4 {
                for x in 0..=2 {
                    blocks.set(IVec3::new(x, 0, z), "minecraft:stone");
                    blocks.set(IVec3::new(x, 1, z), avoided);
                }
            }
            let free = policy(false, true, false, false);
            let careful = WalkPolicy {
                shuns: Some(&shunned.0),
                ..free
            };
            assert!(crosses(&blocks, free), "{mob}: {avoided} is a wall anyway");
            assert!(!crosses(&blocks, careful), "{mob} walks over {avoided}");
        }
    }

    #[test]
    fn table_marks_wooden_and_iron_door_halves() {
        let table = PathBlockTable::new(BlockRegistry::vanilla());
        for upper in [false, true] {
            let oak = door_state("minecraft:wooden_door", upper, false);
            let iron = door_state("minecraft:iron_door", upper, false);
            assert!(table.is_door(oak) && !table.is_iron_door(oak));
            assert!(table.is_door(iron) && table.is_iron_door(iron));
        }
        let trapdoor = BlockRegistry::vanilla()
            .default_state_id_by_name("minecraft:trapdoor")
            .unwrap();
        assert!(!table.is_door(trapdoor));
    }

    #[test]
    fn breakers_path_through_closed_wooden_doors_only_with_can_pass_doors() {
        let oak = walled("minecraft:wooden_door", false);
        assert!(crosses(&oak, policy(true, true, false, false)));
        assert!(!crosses(&oak, policy(true, false, false, false)));
    }

    #[test]
    fn closed_doors_are_walls_for_mobs_that_neither_break_nor_open_them() {
        let oak = walled("minecraft:wooden_door", false);
        assert!(!crosses(&oak, policy(false, true, false, false)));
        assert!(!crosses(&oak, policy(false, false, false, false)));
    }

    #[test]
    fn openers_cross_closed_doors() {
        let oak = walled("minecraft:wooden_door", false);
        assert!(crosses(&oak, policy(false, true, true, false)));
        let iron = walled("minecraft:iron_door", false);
        assert!(crosses(&iron, policy(false, true, true, false)));
    }

    #[test]
    fn breakers_cross_closed_iron_doors_only_with_can_open_iron_doors() {
        let iron = walled("minecraft:iron_door", false);
        assert!(!crosses(&iron, policy(true, true, false, false)));
        assert!(!crosses(&iron, policy(true, true, true, false)));
        assert!(crosses(&iron, policy(true, true, false, true)));
    }

    #[test]
    fn open_doors_need_can_pass_doors() {
        let open = walled("minecraft:wooden_door", true);
        assert!(crosses(&open, policy(false, true, false, false)));
        assert!(crosses(&open, policy(true, true, false, false)));
        assert!(!crosses(&open, policy(false, false, false, false)));
    }

    /// A door opened by hand or by redstone has only its lower half's
    /// `open_bit` set: the path leads through it as through a door with both
    /// set, also for the mobs that classify doors by that bit.
    #[test]
    fn a_door_with_only_its_lower_half_open_is_open() {
        for name in ["minecraft:wooden_door", "minecraft:iron_door"] {
            let mut blocks = walled(name, true);
            blocks.set_state(IVec3::new(1, 2, 0), door_state(name, true, false));
            for breaker in [false, true] {
                assert!(
                    crosses(&blocks, policy(breaker, true, false, false)),
                    "{name}, breaker {breaker}"
                );
            }
            // And the other way round: closed, with a stale upper half.
            let mut blocks = walled(name, false);
            blocks.set_state(IVec3::new(1, 2, 0), door_state(name, true, true));
            assert!(
                !crosses(&blocks, policy(false, true, false, false)),
                "{name}"
            );
        }
    }

    #[test]
    fn door_passage_follows_the_native_classification() {
        let wooden = DOOR;
        let iron = DOOR | IRON_DOOR;
        let breaker = policy(true, true, false, false);
        assert_eq!(door_passage(&breaker, 0), Passage::Shape);
        assert_eq!(door_passage(&breaker, wooden), Passage::Through);
        assert_eq!(door_passage(&breaker, wooden | OPEN), Passage::Shape);
        assert_eq!(door_passage(&breaker, iron), Passage::Wall);
        let walker = policy(false, true, false, false);
        assert_eq!(door_passage(&walker, wooden), Passage::Shape);
        assert_eq!(door_passage(&walker, iron | OPEN), Passage::Shape);
        let blind = policy(false, false, false, false);
        assert_eq!(door_passage(&blind, wooden | OPEN), Passage::Wall);
    }

    /// `minecraft:preferred_path`: a villager goes round by the path rather than
    /// across the grass, and round a block rather than over it; another mob goes
    /// straight.
    #[test]
    fn a_villager_takes_the_path_and_goes_round_a_step() {
        let table = PathBlockTable::new(BlockRegistry::vanilla());
        let ground = || {
            let mut blocks = TestBlocks::floor("minecraft:grass_block", 0);
            for x in -9..=9 {
                for z in -9..=9 {
                    blocks.set(IVec3::new(x, 0, z), "minecraft:grass_block");
                }
            }
            blocks
        };
        let mut blocks = ground();
        // A path beside the straight line, two blocks to the south.
        for x in -5..=5 {
            blocks.set(IVec3::new(x, 0, 2), "minecraft:grass_path");
        }
        let preferred = PreferredPath::test(3.0, 20.0, &[("minecraft:grass_path", 0.0)]);
        let widest = |preferred: Option<&PreferredPath>, blocks: &TestBlocks| {
            let mut out = WalkNavigation::default();
            assert!(find_path(
                blocks,
                &table,
                &PhysicsBody::living(0.6, 1.9),
                policy(false, true, false, false),
                preferred,
                false,
                DVec3::new(-4.5, 1.0, 0.5),
                DVec3::new(4.5, 1.0, 0.5),
                &mut NavigationScratch::default(),
                &mut out,
            ));
            let feet = out.waypoints.iter().map(|point| point.feet);
            feet.fold((0.0f64, 1.0f64), |(z, y), feet| {
                (z.max(feet.z), y.max(feet.y))
            })
        };
        assert_eq!(widest(None, &blocks), (0.5, 1.0));
        assert_eq!(widest(Some(&preferred), &blocks).0, 2.5);

        let mut blocks = ground();
        for z in -1..=1 {
            blocks.set(IVec3::new(0, 1, z), "minecraft:stone");
        }
        assert_eq!(widest(None, &blocks).1, 2.0);
        assert_eq!(widest(Some(&preferred), &blocks), (2.5, 1.0));
    }

    /// Weights must not make a search grow: a 12-block way over grass, hills, a
    /// slope of one block in two and a stair keeps about as many nodes with them
    /// as without, and nothing is searched twice.
    #[test]
    fn weights_do_not_make_a_search_grow() {
        let table = PathBlockTable::new(BlockRegistry::vanilla());
        let preferred = PreferredPath::test(3.0, 20.0, &[("minecraft:grass_path", 0.0)]);
        let hill = |x: i32, z: i32| {
            let (x, z) = (f64::from(x), f64::from(z));
            (1.5 * (x * 0.9).sin() * (z * 0.7).cos()).round() as i32
        };
        type Ground<'a> = (&'a str, &'a dyn Fn(i32, i32) -> i32);
        let grounds: [Ground; 4] = [
            ("grass", &|_, _| 0),
            ("hills", &hill),
            ("a slope", &|x, _| x.div_euclid(2)),
            ("a stair", &|x, _| x),
        ];
        for (name, height) in grounds {
            let mut blocks = TestBlocks::floor("minecraft:grass_block", -24);
            for x in -18..=30 {
                for z in -18..=18 {
                    let top = height(x, z);
                    for y in top - 4..=top {
                        blocks.set(IVec3::new(x, y, z), "minecraft:grass_block");
                    }
                }
            }
            let nodes = |preferred: Option<&PreferredPath>| {
                let mut scratch = NavigationScratch::default();
                let feet =
                    |x: i32| DVec3::new(f64::from(x) + 0.5, f64::from(height(x, 0)) + 1.0, 0.5);
                let found = find_path(
                    &blocks,
                    &table,
                    &PhysicsBody::living(0.6, 1.9),
                    policy(false, true, false, false),
                    preferred,
                    false,
                    feet(0),
                    feet(12),
                    &mut scratch,
                    &mut WalkNavigation::default(),
                );
                assert!(found, "{name}");
                scratch.spent
            };
            let (plain, weighed) = (nodes(None), nodes(Some(&preferred)));
            assert!(weighed <= 3 * plain.max(40), "{name}: {plain}, {weighed}");
        }
    }

    fn put(world: &mut World, pos: IVec3, name: &str) {
        let state = BlockRegistry::vanilla().default_state_id_by_name(name);
        let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
        let manager = world.resource::<ChunkManager>();
        let chunk = manager.get_by_coords(cx, cz).unwrap();
        let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
        let mut chunk = world.get_mut::<ChunkData>(chunk).unwrap();
        chunk.inner.set_block(x, y, z, state.unwrap());
    }

    fn load(world: &mut World, x: i32, z: i32) {
        let chunk = world.spawn(ChunkData::new(Chunk::new(x, z))).id();
        let mut manager = world.resource_mut::<ChunkManager>();
        manager.insert(ChunkPosition::new(x, z), chunk);
    }

    /// A walker shut in where four chunks meet, on either side of the axes, and
    /// a goal outside: its failed search is not made again, until a block of a
    /// chunk it read changes, a chunk loads, it leaves its block or the goal
    /// does, or its time is up.
    #[test]
    fn a_failed_search_stands_until_something_it_went_by_changes() {
        let table = PathBlockTable::new(BlockRegistry::vanilla());
        let body = PhysicsBody::living(0.6, 1.9);
        let walk = policy(false, true, false, false);
        for corner in [
            IVec3::ZERO,
            IVec3::new(-48, 0, 32),
            IVec3::new(-16, 0, -160),
        ] {
            let mut world = World::new();
            world.insert_resource(BlockRegistryResource(BlockRegistry::shared_vanilla()));
            world.insert_resource(ChunkManager::new(WorldConfig::void_spawn_platform(1)));
            let own = world_to_chunk_coords(corner.x, corner.z);
            for x in own.0 - 3..=own.0 + 3 {
                for z in own.1 - 1..=own.1 {
                    load(&mut world, x, z);
                }
            }
            for x in -3..=9 {
                for z in -3..=3 {
                    put(&mut world, corner + IVec3::new(x, 60, z), "minecraft:stone");
                    if x.abs().max(z.abs()) == 3 {
                        for y in 61..=63 {
                            put(&mut world, corner + IVec3::new(x, y, z), "minecraft:stone");
                        }
                    }
                }
            }
            let start = corner.as_dvec3() + DVec3::new(-0.5, 61.0, -0.5);
            let goal = corner.as_dvec3() + DVec3::new(6.5, 61.0, 0.5);
            let mut scratch = PathfinderScratch::default();
            let mut search = |world: &World, failed: &mut FailedSearches, tick| {
                failed.walk_as(&body, walk, false);
                let blocks = SearchedBlocks::around(world, start);
                let mut out = WalkNavigation::default();
                let walk_scratch = &mut scratch.walk;
                let found = find_path(
                    &blocks,
                    &table,
                    &body,
                    walk,
                    None,
                    false,
                    start,
                    goal,
                    walk_scratch,
                    &mut out,
                );
                if !found {
                    failed.note(&blocks, tick, (start, goal), walk_scratch.nodes_kept());
                }
                found
            };
            let mut failed = FailedSearches::default();
            assert!(!failed.knows(&world, 10, start, goal));
            assert!(!search(&world, &mut failed, 10));
            assert!(failed.knows(&world, 10, start, goal));
            assert!(failed.knows(&world, 9 + FAILED_SEARCH_TICKS, start, goal));
            assert!(!failed.knows(&world, 10 + FAILED_SEARCH_TICKS, start, goal));

            // It is pushed about its block, out of it, and up.
            let pushed = start + DVec3::new(0.2, 0.0, -0.1);
            assert!(failed.knows(&world, 9 + MOVED_SEARCH_TICKS, pushed, goal));
            assert!(!failed.knows(&world, 10 + MOVED_SEARCH_TICKS, pushed, goal));
            assert!(!failed.knows(&world, 11, start + DVec3::X, goal));
            assert!(!failed.knows(&world, 11, start + DVec3::Y * 0.25, goal));
            assert!(!failed.knows(&world, 11, start, goal + DVec3::Z));

            // Far from what it read a block changes nothing, near it does, whichever
            // of the four chunks it is in.
            put(
                &mut world,
                corner + IVec3::new(-40, 60, 0),
                "minecraft:stone",
            );
            assert!(failed.knows(&world, 11, start, goal));
            for (x, z) in [(-1, -1), (-1, 0), (0, -1), (0, 0)] {
                assert!(!search(&world, &mut failed, 11));
                put(&mut world, corner + IVec3::new(x, 70, z), "minecraft:stone");
                assert!(!failed.knows(&world, 11, start, goal), "{corner}: {x}, {z}");
            }
            // The wall opens: the way out is found.
            assert!(!search(&world, &mut failed, 11));
            for y in 61..=62 {
                put(&mut world, corner + IVec3::new(3, y, 0), "minecraft:air");
            }
            assert!(!failed.knows(&world, 11, start, goal));
            assert!(search(&world, &mut failed, 11));

            // Another body, policy or medium is another search.
            put(&mut world, corner + IVec3::new(3, 61, 0), "minecraft:stone");
            put(&mut world, corner + IVec3::new(3, 62, 0), "minecraft:stone");
            let dry = WalkPolicy {
                avoid_water: true,
                ..walk
            };
            let small = PhysicsBody::living(0.3, 0.9);
            for (body, policy, in_water) in [
                (&small, walk, false),
                (&body, dry, false),
                (&body, walk, true),
            ] {
                assert!(!search(&world, &mut failed, 12));
                failed.walk_as(body, policy, in_water);
                assert!(!failed.knows(&world, 12, start, goal));
            }
        }
    }

    /// A search that ran into the end of the loaded world is made again when it
    /// goes on there.
    #[test]
    fn a_failed_search_does_not_outlast_a_chunk_that_was_missing() {
        let table = PathBlockTable::new(BlockRegistry::vanilla());
        let body = PhysicsBody::living(0.6, 1.9);
        let mut world = World::new();
        world.insert_resource(BlockRegistryResource(BlockRegistry::shared_vanilla()));
        world.insert_resource(ChunkManager::new(WorldConfig::void_spawn_platform(1)));
        load(&mut world, -1, -1);
        for x in -8..0 {
            put(&mut world, IVec3::new(x, 60, -8), "minecraft:stone");
        }
        let (start, goal) = (DVec3::new(-6.5, 61.0, -7.5), DVec3::new(4.5, 61.0, -7.5));
        let blocks = SearchedBlocks::around(&world, start);
        let walk = policy(false, true, false, false);
        let mut scratch = PathfinderScratch::default();
        let mut out = WalkNavigation::default();
        assert!(!find_path(
            &blocks,
            &table,
            &body,
            walk,
            None,
            false,
            start,
            goal,
            &mut scratch.walk,
            &mut out,
        ));
        let mut failed = FailedSearches::default();
        failed.walk_as(&body, walk, false);
        failed.note(&blocks, 0, (start, goal), scratch.walk.nodes_kept());
        assert!(failed.knows(&world, 1, start, goal));
        load(&mut world, 0, -1);
        assert!(!failed.knows(&world, 1, start, goal));
    }

    /// 300 mobs that search on every tick, each time in vain, and one at their end
    /// that asks every 100 ticks: all of the 300 get as many searches as the others,
    /// and the one gets its own before the next is due.
    #[test]
    fn walkers_take_turns_at_the_nodes_of_a_tick() {
        const TICKS: u64 = 1_500;
        let budget = WalkBudget::default();
        let mobs: Vec<Entity> = (1..=301)
            .map(|index| Entity::from_raw_u32(index).unwrap())
            .collect();
        let rare = mobs[300];
        let mut served = std::collections::HashMap::new();
        let mut asks_since = None;
        for tick in 0..TICKS {
            // The world lists them the same way each time.
            let mut order = mobs.clone();
            budget.order(&mut order, |mob| *mob);
            if tick % 100 == 0 {
                assert_eq!(asks_since, None, "it still waits for the last one");
                asks_since = Some(tick);
            }
            let mut searches = 0;
            for mob in order {
                if mob == rare && asks_since.is_none() {
                    continue;
                }
                if budget.allows(tick, mob, &mut SearchTurn::default()) {
                    budget.keep(PATH_NODE_BUDGET);
                    searches += 1;
                    *served.entry(mob).or_insert(0) += 1;
                    if mob == rare {
                        asks_since = None;
                    }
                }
            }
            assert_eq!(searches, 4, "tick {tick}");
        }
        assert_eq!(served.remove(&rare), Some(15));
        let (least, most) = (served.values().min(), served.values().max());
        assert_eq!(served.len(), 300);
        assert!(most.unwrap() - least.unwrap() <= 1, "{least:?} to {most:?}");
    }

    /// A mob that asks for five places, none of which it can reach, uses up a tick.
    /// It has had its turn: it rests like one that knows there is no way, and
    /// neither then nor when it asks on every tick does it keep the others waiting.
    #[test]
    fn a_mob_with_many_goals_does_not_hold_the_others_up() {
        const REST: u64 = 40;
        for rests in [true, false] {
            let budget = WalkBudget::default();
            let mobs: Vec<Entity> = (1..=21)
                .map(|index| Entity::from_raw_u32(index).unwrap())
                .collect();
            let greedy = mobs[0];
            let mut turns: Vec<SearchTurn> = mobs.iter().map(|_| SearchTurn::default()).collect();
            let mut served = [0; 21];
            let mut asks_at = 0;
            for tick in 0..400 {
                let mut order: Vec<usize> = (0..mobs.len()).collect();
                budget.order(&mut order, |index| mobs[*index]);
                for index in order {
                    let is_greedy = mobs[index] == greedy;
                    if is_greedy && tick < asks_at {
                        continue;
                    }
                    let turn = &mut turns[index];
                    for _ in 0..if is_greedy { 5 } else { 1 } {
                        if budget.allows(tick, mobs[index], turn) {
                            budget.keep(PATH_NODE_BUDGET);
                            served[index] += 1;
                        }
                    }
                    if is_greedy && rests && !turn.refused_in(tick) {
                        asks_at = tick + REST;
                    }
                }
            }
            let least = served[1..].iter().min().unwrap();
            assert!(*least >= 60, "rests: {rests}: {served:?}");
        }
    }
}
