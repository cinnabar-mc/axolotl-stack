//! Block-aware entity physics.
//!
//! Every entity with `Position`, `Velocity`, `OnGround` and a [`PhysicsBody`]
//! is moved once per tick against the collision boxes of the blocks around it
//! (see [`crate::registry::collision`]). The move clips the Y component
//! first, then X, then Z against every box in the swept volume (the order
//! dragonfly's `entity.MovementComputer` uses), tries a step-up when walking
//! into a ledge, sets `OnGround` when a downward move was stopped, and zeroes
//! the velocity of every blocked axis.
//!
//! Positions are feet positions (bottom-centre of the box). Chunks that are
//! not loaded count as solid so entities never fall through unloaded terrain.
//!
//! Living bodies are also held, slowed and carried by the blocks they are in
//! or on (cobwebs, powder snow, ladders, honey, ...): see [`contact`].

mod bubbles;
pub mod contact;

use std::cell::Cell;
use std::ops::Range;

use bevy_ecs::prelude::*;
use bevy_ecs::system::SystemParam;
use glam::{DVec3, IVec3};

use self::contact::BlockContact;

use crate::entity::components::*;
use crate::entity::effects::{EffectPhysics, LEVITATION_ACCELERATION, SLOW_FALLING_GRAVITY};
use crate::entity::riding::Riding;
use crate::entity::vehicle::Vehicle;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockId, LiquidKind, LiquidState};
use crate::registry::collision::{Aabb, block_collision_aabbs, collision_state, piston_head};
use crate::server::game::types::BlockRegistryResource;
use crate::world::Chunk;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};

/// Read access to block states in loaded chunks.
pub trait BlockSource {
    /// Runtime ID of the block at `pos`. `None` if the chunk is not loaded.
    /// Positions above or below the world height are air.
    fn block_at(&self, pos: IVec3) -> Option<u32>;

    /// Registry used to resolve runtime IDs.
    fn registry(&self) -> &BlockRegistry;

    /// The light at `pos` by day: the brighter of the block light and the
    /// undarkened sky light. `None` for a source that has no light.
    fn brightness_at(&self, _pos: IVec3) -> Option<u8> {
        None
    }

    /// The heights blocks can be at, which a dimension decides.
    fn build_range(&self) -> Range<i32> {
        Chunk::STORAGE
    }
}

/// Block sources that also read the second block layer, where a
/// waterlogged block keeps its water (seagrass, kelp, waterlogged stairs).
pub trait LayeredBlocks: BlockSource {
    /// Runtime ID of the second-layer block at `pos`; `None` if the chunk
    /// is not loaded.
    fn second_layer_at(&self, pos: IVec3) -> Option<u32>;
}

/// The block in `layer` (0, or 1 for a waterlogged block's water) at `pos`
/// of a loaded chunk; air above and below the world.
pub fn chunk_layer(chunk: &ChunkData, pos: IVec3, layer: u8) -> u32 {
    if !Chunk::STORAGE.contains(&pos.y) {
        return *crate::world::chunk::blocks::AIR;
    }
    let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
    chunk.inner.get_block_layer(x, y, z, layer)
}

/// [`BlockSource`] for systems: the chunk manager plus chunk data components.
#[derive(SystemParam)]
pub struct WorldBlocks<'w, 's> {
    manager: Res<'w, ChunkManager>,
    chunks: Query<'w, 's, &'static ChunkData>,
    registry: Res<'w, BlockRegistryResource>,
}

#[cfg(test)]
thread_local! {
    static CHUNK_LOOKUPS: Cell<usize> = const { Cell::new(0) };
}

impl WorldBlocks<'_, '_> {
    /// Resolve a loaded column, including the ECS lookup.
    fn chunk(&self, (cx, cz): (i32, i32)) -> Option<&ChunkData> {
        #[cfg(test)]
        CHUNK_LOOKUPS.set(CHUNK_LOOKUPS.get() + 1);
        self.chunks.get(self.manager.get_by_coords(cx, cz)?).ok()
    }

    fn layer_at(&self, pos: IVec3, layer: u8) -> Option<u32> {
        let chunk = self.chunk(world_to_chunk_coords(pos.x, pos.z))?;
        Some(chunk_layer(chunk, pos, layer))
    }
}

impl BlockSource for WorldBlocks<'_, '_> {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        self.layer_at(pos, 0)
    }

    fn registry(&self) -> &BlockRegistry {
        &self.registry.0
    }

    fn build_range(&self) -> Range<i32> {
        self.manager.build_range()
    }
}

impl LayeredBlocks for WorldBlocks<'_, '_> {
    fn second_layer_at(&self, pos: IVec3) -> Option<u32> {
        self.layer_at(pos, 1)
    }
}

type ColumnSlot<'a> = Cell<Option<((i32, i32), Option<&'a ChunkData>)>>;

/// One slot per corner so straddling a chunk boundary does not evict the other side.
struct PhysicsBlocks<'a, 'w, 's> {
    source: &'a WorldBlocks<'w, 's>,
    columns: [ColumnSlot<'a>; 4],
}

impl PhysicsBlocks<'_, '_, '_> {
    /// Both layers share hits and misses for this read-only pass.
    fn layer_at(&self, pos: IVec3, layer: u8) -> Option<u32> {
        let at = world_to_chunk_coords(pos.x, pos.z);
        let slot = &self.columns[((at.0 & 1) * 2 + (at.1 & 1)) as usize];
        let chunk = match slot.get() {
            Some((key, chunk)) if key == at => chunk,
            _ => {
                let chunk = self.source.chunk(at);
                slot.set(Some((at, chunk)));
                chunk
            }
        };
        Some(chunk_layer(chunk?, pos, layer))
    }
}

impl BlockSource for PhysicsBlocks<'_, '_, '_> {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        self.layer_at(pos, 0)
    }

    fn registry(&self) -> &BlockRegistry {
        self.source.registry()
    }

    fn build_range(&self) -> Range<i32> {
        self.source.build_range()
    }
}

impl LayeredBlocks for PhysicsBlocks<'_, '_, '_> {
    fn second_layer_at(&self, pos: IVec3) -> Option<u32> {
        self.layer_at(pos, 1)
    }
}

/// The loaded chunk of `world` holding `pos`.
pub(crate) fn world_chunk(world: &World, pos: IVec3) -> Option<&ChunkData> {
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    let entity = world
        .get_resource::<ChunkManager>()?
        .get_by_coords(cx, cz)?;
    world.get::<ChunkData>(entity)
}

impl BlockSource for World {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        Some(chunk_layer(world_chunk(self, pos)?, pos, 0))
    }

    fn registry(&self) -> &BlockRegistry {
        &self.resource::<BlockRegistryResource>().0
    }

    fn brightness_at(&self, pos: IVec3) -> Option<u8> {
        use crate::world::light::{WorldLight, brightness_with_darken};
        self.contains_resource::<WorldLight>()
            .then(|| brightness_with_darken(self, pos, 0))
    }

    fn build_range(&self) -> Range<i32> {
        crate::dimension::build_range(self)
    }
}

impl LayeredBlocks for World {
    fn second_layer_at(&self, pos: IVec3) -> Option<u32> {
        Some(chunk_layer(world_chunk(self, pos)?, pos, 1))
    }
}

/// Append the world-space collision boxes of every block overlapping `area`.
/// Unloaded chunks contribute full cubes. Fences, walls, panes and bars use
/// the connections their neighbours give them, and a door half is part of the
/// whole door ([`crate::registry::collision::collision_state`]). The heads of pistons are
/// not among them: they stop only what moves ([`collect_obstacles`]).
pub fn collect_block_boxes(blocks: &impl BlockSource, area: Aabb, out: &mut Vec<Aabb>) {
    any_block_box(blocks, area, false, |aabb| {
        out.push(aabb);
        false
    });
}

/// What stops a body that moves in `area`: the boxes of the blocks, and the heads of
/// pistons that are out ([`piston_head`]). The simulation of players adds the heads itself,
/// in the same shape (`unastar_rules::movement::beside_blocks`).
fn collect_obstacles(blocks: &impl BlockSource, area: Aabb, out: &mut Vec<Aabb>) {
    any_block_box(blocks, area, true, |aabb| {
        out.push(aabb);
        false
    });
}

/// Visit intersecting native geometry, with `heads` also that of piston heads, without a
/// per-query local-box buffer.
/// Returning true from `accept` stops immediately.
fn any_block_box(
    blocks: &impl BlockSource,
    area: Aabb,
    heads: bool,
    mut accept: impl FnMut(Aabb) -> bool,
) -> bool {
    let min = area.min.floor().as_ivec3();
    let max = area.max.floor().as_ivec3();
    let registry = blocks.registry();
    // One extra layer below: fences and walls reach 0.5 into the block above.
    for y in (min.y - 1)..=max.y {
        for x in min.x..=max.x {
            for z in min.z..=max.z {
                let pos = IVec3::new(x, y, z);
                let origin = pos.as_dvec3();
                match blocks.block_at(pos) {
                    None => {
                        let aabb = Aabb::new(origin, origin + DVec3::ONE);
                        if aabb.intersects(&area) && accept(aabb) {
                            return true;
                        }
                    }
                    Some(runtime_id) => {
                        if heads && let Some(parts) = piston_head(runtime_id) {
                            for aabb in parts.iter().map(|part| part.offset(origin)) {
                                if aabb.intersects(&area) && accept(aabb) {
                                    return true;
                                }
                            }
                        } else if registry.get_by_runtime_id(runtime_id).is_some() {
                            let state =
                                collision_state(registry, pos, runtime_id, |p| blocks.block_at(p));
                            for aabb in block_collision_aabbs(state).map(|b| b.offset(origin)) {
                                if aabb.intersects(&area) && accept(aabb) {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    false
}

/// Whether any block collision box intersects `area`.
pub fn collides_with_blocks(blocks: &impl BlockSource, area: Aabb) -> bool {
    any_block_box(blocks, area, false, |_| true)
}

/// Outcome of one collision-resolved move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveResult {
    /// Box after the move.
    pub aabb: Aabb,
    /// Distance actually travelled.
    pub moved: DVec3,
    /// A downward move was stopped by a block.
    pub on_ground: bool,
}

fn clip_sequence(boxes: &[Aabb], mut aabb: Aabb, delta: DVec3) -> (Aabb, DVec3) {
    let mut dy = delta.y;
    for b in boxes {
        dy = b.clip_y(&aabb, dy);
    }
    aabb = aabb.offset(DVec3::new(0.0, dy, 0.0));
    let mut dx = delta.x;
    for b in boxes {
        dx = b.clip_x(&aabb, dx);
    }
    aabb = aabb.offset(DVec3::new(dx, 0.0, 0.0));
    let mut dz = delta.z;
    for b in boxes {
        dz = b.clip_z(&aabb, dz);
    }
    aabb = aabb.offset(DVec3::new(0.0, 0.0, dz));
    (aabb, DVec3::new(dx, dy, dz))
}

/// Move `aabb` by `delta`, stopping at block collision boxes, with a step-up
/// of at most `step_height` when the entity was on the ground and walked into
/// an obstacle (kept only if it travels further horizontally).
pub fn move_aabb(
    blocks: &impl BlockSource,
    aabb: Aabb,
    delta: DVec3,
    step_height: f64,
    was_on_ground: bool,
) -> MoveResult {
    move_aabb_with(
        blocks,
        aabb,
        delta,
        step_height,
        was_on_ground,
        &mut Vec::new(),
        |_, _| {},
    )
}

/// [`move_aabb`] without a step up, also stopping at the boxes `others`.
pub(crate) fn move_aabb_among(
    blocks: &impl BlockSource,
    aabb: Aabb,
    delta: DVec3,
    others: &[Aabb],
) -> MoveResult {
    move_aabb_with(
        blocks,
        aabb,
        delta,
        0.0,
        false,
        &mut Vec::new(),
        |_, boxes| {
            boxes.extend_from_slice(others);
        },
    )
}

/// [`move_aabb`], also stopping at the boxes `carry` adds for the swept
/// volume: blocks whose shape depends on the body.
fn move_aabb_with(
    blocks: &impl BlockSource,
    aabb: Aabb,
    delta: DVec3,
    step_height: f64,
    was_on_ground: bool,
    boxes: &mut Vec<Aabb>,
    carry: impl FnOnce(Aabb, &mut Vec<Aabb>),
) -> MoveResult {
    boxes.clear();
    let swept = aabb
        .expand_towards(delta)
        .expand_towards(DVec3::new(0.0, step_height, 0.0));
    collect_obstacles(blocks, swept, boxes);
    carry(swept, boxes);

    let (mut moved_box, mut moved) = clip_sequence(boxes, aabb, delta);
    let stopped_falling = delta.y < 0.0 && moved.y != delta.y;
    let blocked_horizontally = moved.x != delta.x || moved.z != delta.z;

    if step_height > 0.0 && (was_on_ground || stopped_falling) && blocked_horizontally {
        let (up_box, up) = clip_sequence(boxes, aabb, DVec3::new(delta.x, step_height, delta.z));
        // Settle back down onto whatever the stepped box now stands on.
        let mut down = -up.y;
        for b in boxes.iter() {
            down = b.clip_y(&up_box, down);
        }
        let stepped_box = up_box.offset(DVec3::new(0.0, down, 0.0));
        let stepped = DVec3::new(up.x, up.y + down, up.z);
        if stepped.x * stepped.x + stepped.z * stepped.z > moved.x * moved.x + moved.z * moved.z {
            moved_box = stepped_box;
            moved = stepped;
        }
    }

    MoveResult {
        aabb: moved_box,
        moved,
        on_ground: delta.y < 0.0 && moved.y != delta.y,
    }
}

/// Friction of the sampled support block (`floor(y)-1`). A missing sample
/// uses BDS's default 0.6 in the grounded drag path, not airborne drag.
fn supporting_friction(blocks: &impl BlockSource, feet: DVec3) -> Option<f64> {
    let pos = IVec3::new(
        feet.x.floor() as i32,
        feet.y.floor() as i32 - 1,
        feet.z.floor() as i32,
    );
    let runtime_id = blocks.block_at(pos)?;
    if runtime_id == *crate::world::chunk::blocks::AIR {
        return None;
    }
    blocks
        .registry()
        .get_by_runtime_id(runtime_id)
        .map(|entry| f64::from(entry.data.friction))
}

fn liquid_at(blocks: &impl BlockSource, pos: IVec3) -> Option<LiquidState> {
    blocks.registry().liquid_state(blocks.block_at(pos)?)
}

fn blocks_liquid_flow(blocks: &impl BlockSource, pos: IVec3) -> bool {
    match blocks.block_at(pos) {
        None => true,
        Some(state) => {
            blocks
                .registry()
                .get_by_runtime_id(state)
                .expect("registered block state")
                .data
                .blocks_motion
        }
    }
}

/// Flow is applied before item flotation. The native controls distinguish an
/// open falling liquid from one beside a wall, and cardinal/diagonal currents.
/// A player's current has its own copy of the horizontal rule, in the
/// Bevy-free movement simulation (`unastar_rules::movement`, `water_flow`,
/// which says where the two differ and why).
fn liquid_flow(blocks: &impl BlockSource, pos: IVec3, state: LiquidState) -> DVec3 {
    let effective_depth = |depth: u8| if depth >= 8 { 0 } else { i32::from(depth) };
    let depth = effective_depth(state.depth);
    let mut flow = DVec3::ZERO;
    let mut down_wall = false;
    for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
        let neighbour = pos + side;
        let difference = match liquid_at(blocks, neighbour) {
            Some(other) if other.kind == state.kind => Some(effective_depth(other.depth) - depth),
            _ if !blocks_liquid_flow(blocks, neighbour) => liquid_at(blocks, neighbour - IVec3::Y)
                .filter(|other| other.kind == state.kind)
                .map(|other| effective_depth(other.depth) - (depth - 8)),
            _ => None,
        };
        if let Some(difference) = difference {
            flow += side.as_dvec3() * f64::from(difference);
        }
        if state.depth >= 8 && !down_wall {
            down_wall = blocks_liquid_flow(blocks, neighbour)
                || blocks_liquid_flow(blocks, neighbour + IVec3::Y);
        }
    }
    if down_wall {
        flow = flow.normalize_or_zero() - DVec3::Y * 6.0;
    }
    flow.normalize_or_zero()
}

/// What the liquids that `aabb` touches push along what floats in them, in
/// blocks per tick each tick: a dropped item's share.
pub(crate) fn liquid_current(blocks: &impl BlockSource, aabb: Aabb) -> DVec3 {
    let foot = aabb.feet().floor().as_ivec3();
    item_current(blocks, aabb, foot, liquid_at(blocks, foot)).0
}

fn item_current(
    blocks: &impl BlockSource,
    aabb: Aabb,
    foot_pos: IVec3,
    foot_state: Option<LiquidState>,
) -> (DVec3, bool) {
    let min = aabb.min.floor().as_ivec3();
    let max = aabb.max.ceil().as_ivec3();
    let mut flows = [DVec3::ZERO; 2];
    let mut counts = [0usize; 2];
    for y in min.y..max.y {
        for x in min.x..max.x {
            for z in min.z..max.z {
                let pos = IVec3::new(x, y, z);
                let state = if pos == foot_pos {
                    foot_state
                } else {
                    liquid_at(blocks, pos)
                };
                if let Some(state) = state {
                    let index = match state.kind {
                        LiquidKind::Water => 0,
                        LiquidKind::Lava => 1,
                    };
                    flows[index] += liquid_flow(blocks, pos, state);
                    counts[index] += 1;
                }
            }
        }
    }
    let mut current = DVec3::ZERO;
    for (index, acceleration) in [0.014, 0.0035].into_iter().enumerate() {
        if counts[index] != 0 {
            let direction = if counts[index] == 1 {
                flows[index]
            } else {
                flows[index].normalize_or_zero()
            };
            current += direction * acceleration;
        }
    }
    (current, counts[0] != 0)
}

fn item_flotation(
    blocks: &impl BlockSource,
    body: &PhysicsBody,
    position: DVec3,
    foot_pos: IVec3,
    foot_state: Option<LiquidState>,
) -> Option<LiquidKind> {
    let wire_pos = (position + DVec3::Y * body.network_y_offset)
        .floor()
        .as_ivec3();
    let wire_state = if wire_pos == foot_pos {
        foot_state
    } else {
        liquid_at(blocks, wire_pos)
    };
    let below_pos = wire_pos - IVec3::Y;
    let below_state = if below_pos == foot_pos {
        foot_state
    } else {
        liquid_at(blocks, below_pos)
    };
    // A falling layer at the wire voxel or below disables flotation even
    // in a normal source layer above. Open/walled controls distinguish this
    // from downward-current suppression; the above-layer capture is at y=1.1.
    if wire_state.is_some_and(|state| state.depth >= 8)
        || below_state.is_some_and(|state| state.depth >= 8)
    {
        return None;
    }
    // BDS samples water above the wire position by the collision height;
    // lava samples the wire position itself. Stacked shallow-fluid controls
    // distinguish this from either a feet-block or contact-flag check.
    let water_point = position + DVec3::Y * (body.network_y_offset + body.height);
    let water_pos = water_point.floor().as_ivec3();
    let water_state = if water_pos == foot_pos {
        foot_state
    } else if water_pos == wire_pos {
        wire_state
    } else {
        liquid_at(blocks, water_pos)
    };
    if let Some(state) = water_state
        && state.kind == LiquidKind::Water
        && water_point.y < f64::from(water_pos.y) + 1.0 - f64::from(state.depth) / 9.0
    {
        return Some(LiquidKind::Water);
    }
    wire_state
        .filter(|state| state.kind == LiquidKind::Lava && state.depth < 8)
        .map(|_| LiquidKind::Lava)
}

/// Plants that stand only in water. BDS keeps their water in the second
/// block layer; worlds the Bedrock-style generator made before it did so too
/// have them without it, so they count as water themselves.
const WATER_PLANTS: [BlockId; 2] = [BlockId::KELP, BlockId::SEAGRASS];

/// The liquid that fills the cell at `pos` for a living body: the block
/// itself, the water it keeps in the second layer (waterlogged blocks, kelp,
/// seagrass, bubble columns), or the still water of a plant stored without
/// it. No capture has a mob in a block that keeps water, so counting it is
/// provisional; the `is_underwater` filter does not (`mob::events`).
pub fn cell_liquid(blocks: &impl LayeredBlocks, pos: IVec3) -> Option<LiquidState> {
    let state = blocks.block_at(pos)?;
    let registry = blocks.registry();
    if let Some(liquid) = registry.liquid_state(state) {
        return Some(liquid);
    }
    if state == *crate::world::chunk::blocks::AIR {
        return None;
    }
    if let Some(kept) = blocks
        .second_layer_at(pos)
        .and_then(|kept| registry.liquid_state(kept))
    {
        return Some(kept);
    }
    registry
        .get_by_runtime_id(state)
        .is_some_and(|entry| WATER_PLANTS.contains(&entry.block_id()))
        .then_some(LiquidState {
            kind: LiquidKind::Water,
            depth: 0,
        })
}

/// The liquid a living body is in: any water (else lava) volume overlapping
/// its box shrunk by 0.001, the water a block keeps included
/// ([`cell_liquid`]). A liquid block's surface is `1 - depth/9` above its
/// base; falling liquid fills the block.
pub fn living_liquid(blocks: &impl LayeredBlocks, aabb: Aabb) -> Option<LiquidKind> {
    let inner = Aabb::new(
        aabb.min + DVec3::splat(0.001),
        aabb.max - DVec3::splat(0.001),
    );
    let min = inner.min.floor().as_ivec3();
    let max = inner.max.floor().as_ivec3();
    let mut lava = false;
    for y in min.y..=max.y {
        for x in min.x..=max.x {
            for z in min.z..=max.z {
                let Some(state) = cell_liquid(blocks, IVec3::new(x, y, z)) else {
                    continue;
                };
                let surface = if state.depth >= 8 {
                    f64::from(y) + 1.0
                } else {
                    f64::from(y) + 1.0 - f64::from(state.depth) / 9.0
                };
                if inner.min.y >= surface {
                    continue;
                }
                match state.kind {
                    LiquidKind::Water => return Some(LiquidKind::Water),
                    LiquidKind::Lava => lava = true,
                }
            }
        }
    }
    lava.then_some(LiquidKind::Lava)
}

/// Block friction under a living body: the block at `feet.y - 0.1`, with air
/// (or an unloaded/unknown block) counting as the default 0.6.
pub fn living_block_friction(blocks: &impl BlockSource, feet: DVec3) -> f64 {
    use crate::entity::mob::constants::{DEFAULT_BLOCK_FRICTION, FRICTION_SAMPLE_DEPTH};
    let pos = DVec3::new(feet.x, feet.y - FRICTION_SAMPLE_DEPTH, feet.z)
        .floor()
        .as_ivec3();
    blocks
        .block_at(pos)
        .filter(|id| *id != *crate::world::chunk::blocks::AIR)
        .and_then(|id| blocks.registry().get_by_runtime_id(id))
        .map_or(DEFAULT_BLOCK_FRICTION, |entry| {
            f64::from(entry.data.friction)
        })
}

/// A living body swimming toward a waypoint this tick (set by the mob AI):
/// water gives it no gravity (BDS 1.26.51: a hunting drowned rises along
/// the line to its target's feet with no downward pull, while an idle one
/// sinks 0.02 a tick before drag).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[component(storage = "SparseSet")]
pub struct Swimming;

/// Post-move gravity, drag and friction of a living body. In water the
/// vertical step is `v.y * 0.8 - 0.02`, in lava `(v.y - 0.02) * drag`, and
/// both horizontal axes use the liquid's drag; otherwise gravity and drag apply as on land, with the
/// support block's friction × 0.91 on the ground and 0.91 in the air.
/// Ground and support block are those of `feet` and `on_ground` *before*
/// the move, as BDS decides them: a mob knocked off the ground still gets
/// ground friction after its first (rising) move, and one that lands gets
/// air friction after its landing move (BDS 1.26.51 knockback captures).
/// Horizontal components at most 1e-7 in magnitude are zeroed. A body with
/// wing-flap drag that travels through air then scales a negative vertical
/// velocity by `1 - drag` (last, after friction, as BDS orders its drags).
/// Out of liquids, levitation replaces gravity with a pull toward its speed
/// (`v + (speed − v) × 0.2`) and slow falling lowers gravity to 0.01 (BDS
/// 1.26.51 effects capture: a levitation II cow rises 0.0196, 0.0350, ...
/// toward 0.0907 per tick; a slow falling cow falls 0.0098, 0.0194, ...).
#[allow(clippy::too_many_arguments)]
fn apply_living_drag(
    blocks: &impl BlockSource,
    body: &PhysicsBody,
    feet: DVec3,
    on_ground: bool,
    liquid: Option<LiquidKind>,
    effects: EffectPhysics,
    swimming: bool,
    velocity: &mut DVec3,
) {
    use crate::entity::mob::constants::{LAVA_DRAG, LIQUID_GRAVITY, WATER_DRAG};
    let liquid_drag = liquid.map(|kind| match kind {
        LiquidKind::Water => WATER_DRAG,
        LiquidKind::Lava => LAVA_DRAG,
    });
    let horizontal = if let Some(drag) = liquid_drag {
        let gravity = if body.gravity > 0.0 && !swimming {
            LIQUID_GRAVITY
        } else {
            0.0
        };
        velocity.y = match liquid {
            // BDS 1.26.51: an idle drowned sinks `v = 0.8 v − 0.02`
            // (0.0866, 0.0893, 0.0914, ... toward 0.1 a tick).
            Some(LiquidKind::Water) => velocity.y * drag - gravity,
            _ => (velocity.y - gravity) * drag,
        };
        match (liquid, body.water_drag) {
            (Some(LiquidKind::Water), Some(water)) => water,
            _ => drag,
        }
    } else {
        // More than the 1e-5 a body spawned in mid-air starts with.
        let fell = velocity.y < -1.0e-4;
        velocity.y = match effects.levitation {
            Some(speed) => velocity.y + (speed - velocity.y) * LEVITATION_ACCELERATION,
            None if effects.slow_falling && body.gravity > 0.0 && velocity.y <= 0.0 => {
                velocity.y - SLOW_FALLING_GRAVITY
            }
            None => velocity.y - body.gravity,
        } * body.motion.through_air(body.vertical_drag);
        if let Some(flap) = body.wing_flap_drag
            && velocity.y < 0.0
            && (fell || !flap.once_falling)
        {
            velocity.y *= 1.0 - flap.drag;
        }
        let air = body.motion.through_air(body.horizontal_drag);
        if on_ground {
            air * body.motion.on_ground(living_block_friction(blocks, feet))
        } else {
            air
        }
    };
    for axis in [&mut velocity.x, &mut velocity.z] {
        *axis *= horizontal;
        if axis.abs() <= 1.0e-7 {
            *axis = 0.0;
        }
    }
}

/// Advance one entity by one tick at its current (pre-lifecycle-update) age.
/// Returns the new feet position.
pub fn step_body(
    blocks: &impl LayeredBlocks,
    body: &PhysicsBody,
    position: DVec3,
    velocity: &mut DVec3,
    on_ground: &mut bool,
    age: u64,
) -> DVec3 {
    step_body_sensed(blocks, body, position, velocity, on_ground, age).0
}

/// [`step_body`], also returning the liquid a living body travelled in
/// (sensed before the move; `None` for other models).
pub fn step_body_sensed(
    blocks: &impl LayeredBlocks,
    body: &PhysicsBody,
    position: DVec3,
    velocity: &mut DVec3,
    on_ground: &mut bool,
    age: u64,
) -> (DVec3, Option<LiquidKind>) {
    step_body_with_effects(
        blocks,
        body,
        position,
        velocity,
        on_ground,
        age,
        EffectPhysics::default(),
        None,
        false,
    )
}

/// [`step_body_sensed`] for a living body under levitation or slow falling,
/// or [`Swimming`], and, with `climbing`, a wall climber's climbing state
/// (see [`WallClimbing`]): when its move is blocked horizontally while it
/// was already climbing, the body leaves the move rising at
/// [`CLIMB_SPEED`](crate::entity::mob::constants::CLIMB_SPEED) in place of
/// gravity and drag (a BDS 1.26.51 spider rises 0.2 a tick up a wall from
/// the second tick it walks into it, and leaves the top at
/// `(0.2 - 0.08) × 0.98`). Out of liquids only.
#[allow(clippy::too_many_arguments)]
pub fn step_body_with_effects(
    blocks: &impl LayeredBlocks,
    body: &PhysicsBody,
    position: DVec3,
    velocity: &mut DVec3,
    on_ground: &mut bool,
    age: u64,
    effects: EffectPhysics,
    climbing: Option<&mut WallClimbing>,
    swimming: bool,
) -> (DVec3, Option<LiquidKind>) {
    let step = LivingStep {
        boxes: &mut Vec::new(),
        effects,
        climbing,
        swimming,
        fallen: 0.0,
    };
    let moved = step_living(blocks, body, position, velocity, on_ground, age, step);
    (moved.feet, moved.liquid)
}

/// What a living body's step depends on besides the body and the blocks.
struct LivingStep<'a> {
    boxes: &'a mut Vec<Aabb>,
    effects: EffectPhysics,
    /// A wall climber's climbing state ([`step_body_with_effects`]).
    climbing: Option<&'a mut WallClimbing>,
    /// See [`Swimming`].
    swimming: bool,
    /// How far the body has fallen before this step.
    fallen: f64,
}

/// Where a step took a body.
struct Moved {
    feet: DVec3,
    /// The liquid a living body travelled in, sensed before the move.
    liquid: Option<LiquidKind>,
    /// The blocks a living body was in before the move.
    contact: BlockContact,
}

/// [`step_body_with_effects`] with everything a mob's step depends on. Out
/// of liquids the blocks a living body is in hold, slow and carry it
/// ([`contact`]): a body in a ladder or vines with `minecraft:can_climb`
/// falls at most
/// [`CLIMB_SPEED`](crate::entity::mob::constants::CLIMB_SPEED), and when its
/// move is blocked horizontally there it leaves the move rising at that
/// speed, with no gravity or drag that tick.
fn step_living(
    blocks: &impl LayeredBlocks,
    body: &PhysicsBody,
    position: DVec3,
    velocity: &mut DVec3,
    on_ground: &mut bool,
    age: u64,
    step: LivingStep<'_>,
) -> Moved {
    use crate::entity::mob::constants::CLIMB_SPEED;
    let LivingStep {
        boxes,
        effects,
        climbing,
        swimming,
        fallen,
    } = step;
    let at = |feet: DVec3| Moved {
        feet,
        liquid: None,
        contact: BlockContact::default(),
    };
    let aabb = Aabb::from_feet(position, body.width, body.height);
    let item = body.model == PhysicsModel::Item;
    let flotation = if item || body.model == PhysicsModel::Orb {
        let foot_pos = position.floor().as_ivec3();
        let foot_state = liquid_at(blocks, foot_pos);
        let (current, in_water) = item_current(blocks, aabb, foot_pos, foot_state);
        *velocity += current;
        // An orb's `liquid_blocks` are water alone.
        let flotation = item_flotation(blocks, body, position, foot_pos, foot_state)
            .filter(|kind| item || *kind == LiquidKind::Water);
        if let Some(kind) = flotation {
            velocity.y = (velocity.y + 0.0005) * 0.99 + 0.0006;
            let viscosity = match kind {
                LiquidKind::Water => 0.99,
                LiquidKind::Lava => 0.95,
            };
            velocity.x *= viscosity;
            velocity.z *= viscosity;
        }
        // Native wet-ground captures apply current/flotation before this gate.
        // Water contact bypasses it even when the water is too shallow to float.
        // Skipped lava ticks retain those forces, but do not move or apply drag.
        if item
            && *on_ground
            && velocity.length_squared() <= 0.0001
            && !in_water
            && !age.is_multiple_of(4)
        {
            return at(position);
        }
        flotation
    } else {
        None
    };
    let living_liquid = if body.model == PhysicsModel::Living {
        living_liquid(blocks, aabb)
    } else {
        None
    };
    if body.gravity_stage == GravityStage::BeforeMove && flotation.is_none() {
        velocity.y -= body.gravity;
    }

    // A living body's friction is decided by where it stood before the move.
    let started_on_ground = *on_ground;
    if !body.collides {
        // No collision: the whole move goes through blocks, and the body
        // never stands on anything.
        *on_ground = false;
        let feet = position + *velocity;
        if body.model == PhysicsModel::Living {
            apply_living_drag(
                blocks,
                body,
                position,
                false,
                living_liquid,
                effects,
                swimming,
                velocity,
            );
        }
        return Moved {
            liquid: living_liquid,
            ..at(feet)
        };
    }
    let living = body.model == PhysicsModel::Living;
    let mut contact = if living {
        BlockContact::of(blocks, aabb)
    } else {
        BlockContact::default()
    };
    let on_land = living && living_liquid.is_none();
    if on_land && body.blocks.climbs && contact.climbable {
        velocity.y = velocity.y.max(-CLIMB_SPEED);
    }
    let hold = on_land
        .then(|| contact.hold(body.blocks.slowdown_immunity))
        .flatten();
    // Items hang in cobwebs too (public reference).
    let hold = hold.or_else(|| item.then(|| contact::cobweb_hold(blocks, aabb)).flatten());
    if let Some(hold) = hold {
        *velocity *= hold;
    }
    let result = move_aabb_with(
        blocks,
        aabb,
        *velocity,
        body.step_height,
        *on_ground,
        boxes,
        |area, boxes| {
            if living {
                contact::standing_boxes(blocks, body, position.y, fallen, area, boxes);
            }
        },
    );
    contact.pricked = contact.pricks(result.moved);
    let blocked_horizontally = result.moved.x != velocity.x || result.moved.z != velocity.z;
    if result.moved.x != velocity.x {
        velocity.x = body.motion.rebound(velocity.x);
    }
    if result.moved.y != velocity.y {
        velocity.y = if living && contact::bounces(blocks, result.aabb.feet(), velocity.y) {
            -velocity.y
        } else {
            body.motion.rebound(velocity.y)
        };
    }
    if result.moved.z != velocity.z {
        velocity.z = body.motion.rebound(velocity.z);
    }
    if hold.is_some() {
        // The block that holds a body stops it after every move.
        *velocity = DVec3::ZERO;
    }
    *on_ground = result.on_ground;
    let feet = result.aabb.feet();
    if body.model == PhysicsModel::FallingBlock && *on_ground {
        *velocity = DVec3::ZERO;
        return at(feet);
    }

    if living {
        apply_living_drag(
            blocks,
            body,
            position,
            started_on_ground,
            living_liquid,
            effects,
            swimming,
            velocity,
        );
        if let Some(climbing) = climbing
            && body.wall_climber
        {
            if climbing.0 && blocked_horizontally && living_liquid.is_none() {
                velocity.y = CLIMB_SPEED;
            }
            climbing.0 = blocked_horizontally;
        }
        if on_land {
            if blocked_horizontally
                && body.blocks.climbs
                && contact::feet_in_climbable(blocks, feet)
            {
                velocity.y = CLIMB_SPEED;
            }
            contact::slow_by_sticky_blocks(blocks, body, feet, *on_ground, velocity);
        } else {
            // Columns keep water, so a body on land is in none.
            let reached = Aabb::from_feet(feet, body.width, body.height);
            bubbles::push(blocks, reached, velocity);
        }
        return Moved {
            feet,
            liquid: living_liquid,
            contact,
        };
    }

    let mut horizontal = body.horizontal_drag;
    if *on_ground {
        match body.ground_friction {
            GroundFriction::None => {}
            GroundFriction::Block => {
                horizontal *= supporting_friction(blocks, feet).unwrap_or(0.6);
            }
        }
    }
    match body.gravity_stage {
        GravityStage::BeforeMove => velocity.y *= body.vertical_drag,
        GravityStage::AfterMove => velocity.y = (velocity.y - body.gravity) * body.vertical_drag,
        GravityStage::AfterDrag => velocity.y = velocity.y * body.vertical_drag - body.gravity,
    }
    if item && *on_ground && contact::on_honey(blocks, feet) {
        horizontal *= contact::HONEY_ITEM_KEEP;
    }
    velocity.x *= horizontal;
    velocity.z *= horizontal;
    if item || body.model == PhysicsModel::Orb {
        bubbles::push(blocks, result.aabb, velocity);
    }
    at(feet)
}

/// System: move every physics body one tick against block collision.
///
/// Bodies whose own chunk is not loaded are frozen until it loads, and a
/// rider goes where its mount goes (`entity::riding::seats`), and boats and
/// minecarts move by their own rules (`entity::vehicle`). Bodies
/// with a [`FallDistance`] accumulate the distance they fall: while airborne
/// every downward move adds to it and any other move resets it, travelling
/// in water or in a block that breaks falls resets it, and touching the
/// ground records it as `landed`. Mobs keep the blocks they were in as their
/// [`BlockContact`].
#[allow(clippy::type_complexity)]
pub fn tick_physics(
    blocks: WorldBlocks,
    mut boxes: Local<Vec<Aabb>>,
    mut query: Query<
        (
            &mut Position,
            &mut Velocity,
            &mut OnGround,
            &PhysicsBody,
            &Age,
            Option<&mut FallDistance>,
            Option<&EffectPhysics>,
            Option<&mut WallClimbing>,
            Has<Swimming>,
            Option<&mut BlockContact>,
        ),
        (Without<Riding>, Without<Vehicle>),
    >,
) {
    let blocks = PhysicsBlocks {
        source: &blocks,
        columns: Default::default(),
    };
    for (
        mut position,
        mut velocity,
        mut on_ground,
        body,
        age,
        fall,
        effects,
        climbing,
        swimming,
        touching,
    ) in query.iter_mut()
    {
        if blocks.block_at(position.0.floor().as_ivec3()).is_none() {
            continue;
        }
        let mut vel = velocity.0;
        let mut grounded = on_ground.0;
        let mut climb = climbing.as_deref().copied().filter(|_| body.wall_climber);
        let Moved {
            feet,
            liquid,
            contact,
        } = step_living(
            &blocks,
            body,
            position.0,
            &mut vel,
            &mut grounded,
            age.0,
            LivingStep {
                boxes: &mut boxes,
                effects: effects.copied().unwrap_or_default(),
                climbing: climb.as_mut(),
                swimming,
                fallen: fall.as_ref().map_or(0.0, |fall| fall.distance),
            },
        );
        if let Some(mut touching) = touching {
            touching.set_if_neq(contact);
        }
        if let (Some(mut climbing), Some(climb)) = (climbing, climb) {
            climbing.set_if_neq(climb);
        }
        if let Some(mut fall) = fall {
            let mut next = fall.after_move(feet.y - position.0.y, grounded, liquid);
            // A slow-falling body counts no fall (BDS 1.26.51: a cow slow
            // falling 20 blocks lands unhurt), nor does one in a block that
            // breaks falls or on lava that carries it.
            if effects.is_some_and(|effects| effects.slow_falling)
                || contact.breaks_fall(&body.blocks)
                || contact::lands_on_lava(&blocks, body, feet)
            {
                next = FallDistance::default();
            }
            if *fall != next {
                *fall = next;
            }
        }
        if position.0 != feet {
            position.0 = feet;
        }
        if velocity.0 != vel {
            velocity.0 = vel;
        }
        if on_ground.0 != grounded {
            on_ground.0 = grounded;
        }
    }
}

#[cfg(test)]
mod bds_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;

    /// In-memory block source for deterministic physics tests.
    #[derive(Default)]
    pub(crate) struct TestBlocks {
        pub blocks: HashMap<IVec3, u32>,
        pub second_layer: HashMap<IVec3, u32>,
        pub unloaded_below: Option<i32>,
    }

    impl TestBlocks {
        pub fn set(&mut self, pos: IVec3, name: &str) {
            let id = BlockRegistry::vanilla()
                .default_state_id_by_name(name)
                .expect(name);
            self.blocks.insert(pos, id);
        }

        pub fn set_state(&mut self, pos: IVec3, runtime_id: u32) {
            self.blocks.insert(pos, runtime_id);
        }

        pub fn floor(name: &str, y: i32) -> Self {
            let mut blocks = Self::default();
            for x in -4..=4 {
                for z in -4..=4 {
                    blocks.set(IVec3::new(x, y, z), name);
                }
            }
            blocks
        }
    }

    impl BlockSource for TestBlocks {
        fn block_at(&self, pos: IVec3) -> Option<u32> {
            if self.unloaded_below.is_some_and(|y| pos.y < y) {
                return None;
            }
            Some(
                self.blocks
                    .get(&pos)
                    .copied()
                    .unwrap_or(*crate::world::chunk::blocks::AIR),
            )
        }

        fn registry(&self) -> &BlockRegistry {
            BlockRegistry::vanilla()
        }
    }

    impl LayeredBlocks for TestBlocks {
        fn second_layer_at(&self, pos: IVec3) -> Option<u32> {
            self.block_at(pos)?;
            Some(
                self.second_layer
                    .get(&pos)
                    .copied()
                    .unwrap_or(*crate::world::chunk::blocks::AIR),
            )
        }
    }

    fn run(
        blocks: &TestBlocks,
        body: PhysicsBody,
        mut pos: DVec3,
        mut vel: DVec3,
        ticks: usize,
    ) -> (DVec3, DVec3, bool) {
        let mut on_ground = false;
        for age in 0..ticks {
            pos = step_body(blocks, &body, pos, &mut vel, &mut on_ground, age as u64);
        }
        (pos, vel, on_ground)
    }

    #[test]
    fn item_falls_with_bds_gravity_and_drag() {
        let blocks = TestBlocks::default();
        let (pos, vel, on_ground) = run(
            &blocks,
            PhysicsBody::ITEM,
            DVec3::new(0.5, 100.0, 0.5),
            DVec3::ZERO,
            1,
        );
        assert!(!on_ground);
        assert!((vel.y - (-0.04 * 0.98)).abs() < 1e-12);
        assert!((pos.y - 99.96).abs() < 1e-12);
    }

    #[test]
    fn item_lands_on_a_full_block_and_rests_exactly_on_top() {
        let blocks = TestBlocks::floor("minecraft:stone", 64);
        let (pos, vel, on_ground) = run(
            &blocks,
            PhysicsBody::ITEM,
            DVec3::new(0.5, 67.0, 0.5),
            DVec3::ZERO,
            60,
        );
        assert!(on_ground);
        assert!((pos.y - 65.0).abs() < 1e-9);
        assert_eq!(
            vel.y, 0.0,
            "gravity is re-applied each tick and clipped by the floor"
        );
    }

    #[test]
    fn item_lands_on_a_bottom_slab_at_half_height() {
        let mut blocks = TestBlocks::default();
        let registry = BlockRegistry::vanilla();
        let slab = registry.get_by_name("minecraft:oak_slab").unwrap();
        let bottom = slab
            .with_state_value(
                slab.default_state_id,
                "minecraft:vertical_half",
                crate::registry::block::StateValue::Str("bottom"),
            )
            .unwrap();
        blocks.set_state(IVec3::new(0, 64, 0), bottom);
        let (pos, _, on_ground) = run(
            &blocks,
            PhysicsBody::ITEM,
            DVec3::new(0.5, 66.0, 0.5),
            DVec3::ZERO,
            60,
        );
        assert!(on_ground);
        assert!((pos.y - 64.5).abs() < 1e-9);
    }

    #[test]
    fn grass_and_air_do_not_stop_items() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 60);
        blocks.set(IVec3::new(0, 61, 0), "minecraft:short_grass");
        let (pos, _, on_ground) = run(
            &blocks,
            PhysicsBody::ITEM,
            DVec3::new(0.5, 63.0, 0.5),
            DVec3::ZERO,
            60,
        );
        assert!(on_ground);
        assert!((pos.y - 61.0).abs() < 1e-9);
    }

    #[test]
    fn horizontal_motion_stops_at_walls() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 64);
        for y in 65..=67 {
            blocks.set(IVec3::new(2, y, 0), "minecraft:stone");
        }
        let (pos, vel, _) = run(
            &blocks,
            PhysicsBody::ITEM,
            DVec3::new(0.5, 65.0, 0.5),
            DVec3::new(1.0, 0.0, 0.0),
            3,
        );
        assert!((pos.x - (2.0 - 0.125)).abs() < 1e-9);
        assert_eq!(vel.x, 0.0);
    }

    #[test]
    fn ground_friction_uses_the_supporting_block() {
        let stone = TestBlocks::floor("minecraft:stone", 64);
        let ice = TestBlocks::floor("minecraft:ice", 64);
        let start = DVec3::new(0.5, 65.0, 0.5);
        let mut ground = true;
        let mut on_stone = DVec3::new(0.1, 0.0, 0.0);
        step_body(
            &stone,
            &PhysicsBody::ITEM,
            start,
            &mut on_stone,
            &mut ground,
            0,
        );
        let mut on_ice = DVec3::new(0.1, 0.0, 0.0);
        let mut ground = true;
        step_body(&ice, &PhysicsBody::ITEM, start, &mut on_ice, &mut ground, 0);
        assert!((on_stone.x - 0.1 * 0.98 * f64::from(0.6f32)).abs() < 1e-12);
        assert!((on_ice.x - 0.1 * 0.98 * f64::from(0.98f32)).abs() < 1e-12);
    }

    #[test]
    fn grounded_item_uses_default_friction_when_sample_below_is_air() {
        let mut blocks = TestBlocks::default();
        let slab = BlockRegistry::vanilla()
            .get_by_name("minecraft:oak_slab")
            .unwrap();
        let bottom = slab
            .with_state_value(
                slab.default_state_id,
                "minecraft:vertical_half",
                crate::registry::block::StateValue::Str("bottom"),
            )
            .unwrap();
        blocks.set_state(IVec3::new(0, 64, 0), bottom);
        let mut velocity = DVec3::new(0.1, 0.0, 0.0);
        let mut ground = true;
        let feet = step_body(
            &blocks,
            &PhysicsBody::ITEM,
            DVec3::new(0.5, 64.5, 0.5),
            &mut velocity,
            &mut ground,
            0,
        );
        assert!(ground);
        assert_eq!(feet.y, 64.5);
        // BDS's friction sample is floor(feet.y)-1 (air here), but a grounded
        // item still uses default block friction rather than airborne drag.
        assert!(
            (velocity.x - 0.1 * 0.98 * 0.6).abs() < 1e-12,
            "{velocity:?}"
        );
    }

    #[test]
    fn living_bodies_step_up_half_slabs_but_not_full_blocks() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 64);
        let registry = BlockRegistry::vanilla();
        let slab = registry.get_by_name("minecraft:oak_slab").unwrap();
        let bottom = slab
            .with_state_value(
                slab.default_state_id,
                "minecraft:vertical_half",
                crate::registry::block::StateValue::Str("bottom"),
            )
            .unwrap();
        blocks.set_state(IVec3::new(1, 65, 0), bottom);
        blocks.set(IVec3::new(1, 65, 2), "minecraft:stone");
        let body = PhysicsBody::living(0.6, 1.8);
        let mut grounded = true;
        let mut vel = DVec3::new(0.5, 0.0, 0.0);
        let pos = step_body(
            &blocks,
            &body,
            DVec3::new(0.5, 65.0, 0.5),
            &mut vel,
            &mut grounded,
            0,
        );
        assert!((pos.y - 65.5).abs() < 1e-9, "stepped onto the slab: {pos}");
        assert!((pos.x - 1.0).abs() < 1e-9);

        let mut grounded = true;
        let mut vel = DVec3::new(0.5, 0.0, 0.0);
        let pos = step_body(
            &blocks,
            &body,
            DVec3::new(0.5, 65.0, 2.5),
            &mut vel,
            &mut grounded,
            0,
        );
        assert!(
            (pos.y - 65.0).abs() < 1e-9,
            "a full block is too high: {pos}"
        );
        assert!((pos.x - (1.0 - 0.3)).abs() < 1e-9);
    }

    /// The water a block keeps is water to a living body: in the second
    /// layer up to its own surface, and in kelp and seagrass without one.
    #[test]
    fn the_water_a_block_keeps_is_water_to_a_living_body() {
        let registry = BlockRegistry::vanilla();
        let water = registry.get_by_name("minecraft:water").unwrap();
        let shallow = water
            .with_state_value(
                water.default_state_id,
                "liquid_depth",
                crate::registry::block::StateValue::Int(6),
            )
            .unwrap();
        let cell = IVec3::new(0, 64, 0);
        let source = water.default_state_id;
        for (name, kept, low, high) in [
            ("minecraft:kelp", None, true, true),
            ("minecraft:seagrass", None, true, true),
            ("minecraft:ladder", None, false, false),
            ("minecraft:ladder", Some(source), true, true),
            ("minecraft:ladder", Some(shallow), true, false),
        ] {
            let mut blocks = TestBlocks::default();
            blocks.set(cell, name);
            blocks.second_layer.extend(kept.map(|state| (cell, state)));
            let wet = |y: f64| {
                let aabb = Aabb::from_feet(DVec3::new(0.5, y, 0.5), 0.6, 0.3);
                living_liquid(&blocks, aabb) == Some(LiquidKind::Water)
            };
            assert_eq!(wet(64.1), low, "{name} keeping {kept:?}, at its foot");
            assert_eq!(wet(64.6), high, "{name} keeping {kept:?}, higher up");
        }
    }

    #[test]
    fn unloaded_chunks_are_solid() {
        let blocks = TestBlocks {
            unloaded_below: Some(64),
            ..TestBlocks::default()
        };
        let (pos, _, on_ground) = run(
            &blocks,
            PhysicsBody::ITEM,
            DVec3::new(0.5, 66.0, 0.5),
            DVec3::ZERO,
            60,
        );
        assert!(on_ground);
        assert!((pos.y - 64.0).abs() < 1e-9);
    }

    #[test]
    fn fence_arms_towards_neighbours_collide() {
        let mut blocks = TestBlocks::default();
        blocks.set(IVec3::new(0, 64, 0), "minecraft:oak_fence");
        blocks.set(IVec3::new(1, 64, 0), "minecraft:stone");
        // Between the post and the stone, where only the east arm can be.
        let probe = Aabb::new(DVec3::new(0.7, 64.0, 0.45), DVec3::new(0.9, 65.4, 0.55));
        let mut boxes = Vec::new();
        collect_block_boxes(&blocks, probe, &mut boxes);
        assert_eq!(
            boxes,
            vec![Aabb::new(
                DVec3::new(0.375, 64.0, 0.375),
                DVec3::new(1.0, 65.5, 0.625)
            )]
        );
        // Without the stone the stored post state stays a bare post.
        blocks.blocks.remove(&IVec3::new(1, 64, 0));
        assert!(!collides_with_blocks(&blocks, probe));
    }

    /// A dimension with a registry and no loaded columns.
    fn physics_world() -> World {
        let mut world = World::new();
        world.insert_resource(ChunkManager::new(
            crate::world::WorldConfig::void_spawn_platform(1),
        ));
        world.insert_resource(BlockRegistryResource(std::sync::Arc::new(
            BlockRegistry::vanilla().clone(),
        )));
        world
    }

    #[test]
    fn tick_physics_moves_bodies_in_loaded_chunks_only() {
        let mut world = physics_world();
        let mut chunk = crate::world::chunk::Chunk::new(0, 0);
        chunk.set_block(1, 64, 1, *crate::world::chunk::blocks::STONE);
        let chunk = world.spawn(ChunkData::new(chunk)).id();
        world
            .resource_mut::<ChunkManager>()
            .insert(crate::world::ecs::ChunkPosition::new(0, 0), chunk);
        let loaded = world
            .spawn((
                Position(DVec3::new(1.5, 65.5, 1.5)),
                Velocity::default(),
                OnGround(false),
                PhysicsBody::ITEM,
            ))
            .id();
        let unloaded = world
            .spawn((
                Position(DVec3::new(40.5, 65.5, 40.5)),
                Velocity::default(),
                OnGround(false),
                PhysicsBody::ITEM,
            ))
            .id();
        let mut schedule = Schedule::default();
        schedule.add_systems(tick_physics);
        schedule.run(&mut world);
        assert!(
            world.get::<Position>(loaded).unwrap().0.y < 65.5,
            "the first run already moves loaded bodies"
        );
        for _ in 0..40 {
            schedule.run(&mut world);
        }
        assert!((world.get::<Position>(loaded).unwrap().0.y - 65.0).abs() < 1e-9);
        assert!(world.get::<OnGround>(loaded).unwrap().0);
        assert_eq!(world.get::<Position>(unloaded).unwrap().0.y, 65.5);
    }

    #[test]
    fn settled_physics_work_budget() {
        use crate::world::chunk::blocks::STONE;
        use crate::world::ecs::ChunkPosition;

        let mut world = physics_world();
        let mut chunk = Chunk::new(-1, 0);
        chunk.set_block(4, 64, 4, *STONE);
        let column = world.spawn(ChunkData::new(chunk)).id();
        let key = ChunkPosition::new(-1, 0);
        world.resource_mut::<ChunkManager>().insert(key, column);
        let feet = DVec3::new(-11.5, 65.0, 4.5);
        let actors: Vec<_> = (0..512)
            .map(|_| {
                world
                    .spawn((
                        Position(feet),
                        Velocity(-DVec3::Y * 0.08),
                        OnGround(true),
                        PhysicsBody::living(0.6, 1.8),
                    ))
                    .id()
            })
            .collect();
        let mut tick = IntoSystem::into_system(tick_physics);
        tick.initialize(&mut world);
        let mut run = |world: &mut World| {
            CHUNK_LOOKUPS.set(0);
            tick.run((), world).unwrap();
            CHUNK_LOOKUPS.get()
        };
        let settled = run(&mut world);
        assert!(actors.iter().all(|&e| world.get::<OnGround>(e).unwrap().0));
        world.resource_mut::<ChunkManager>().remove_by_coords(-1, 0);
        let unloaded = run(&mut world);
        assert!(
            actors
                .iter()
                .all(|&e| world.get::<Position>(e).unwrap().0 == feet)
        );
        let empty = world.spawn(ChunkData::new(Chunk::new(-1, 0))).id();
        world.resource_mut::<ChunkManager>().insert(key, empty);
        let falling = run(&mut world);
        assert!(
            actors
                .iter()
                .all(|&e| world.get::<Position>(e).unwrap().0.y < feet.y)
        );
        assert_eq!([settled, unloaded, falling], [1, 1, 1]);
    }

    /// A crossing uses all four corners and both layers before the next actor evicts one.
    #[test]
    fn physics_corner_matches_uncached_steps() {
        use crate::world::chunk::blocks::{STONE, WATER};
        let bars = BlockRegistry::vanilla()
            .default_state_id_by_name("minecraft:iron_bars")
            .unwrap();
        let mut world = physics_world();
        for (x, z) in [(-1, -1), (-1, 0), (0, -1), (0, 0), (2, 0)] {
            let mut column = Chunk::new(x, z);
            if (x, z) == (-1, -1) {
                column.set_block(15, 64, 15, *STONE);
            } else if (x, z) == (0, -1) {
                column.set_block_layers(0, 65, 15, bars, Some(*WATER));
            }
            let entity = world.spawn(ChunkData::new(column)).id();
            world
                .resource_mut::<ChunkManager>()
                .insert((x, z).into(), entity);
        }
        let body = PhysicsBody::living(0.6, 1.8);
        let speed = DVec3::new(-0.07, -0.1, -0.08);
        let mut state = bevy_ecs::system::SystemState::<WorldBlocks>::new(&mut world);
        let source = state.get(&world);
        let cached = PhysicsBlocks {
            source: &source,
            columns: Default::default(),
        };
        let expected = [0.05, 32.5, 0.05].map(|x| {
            let feet = DVec3::new(x, 65.0, 0.12);
            let mut velocity = speed;
            let mut ground = false;
            let (moved, liquid) =
                step_body_sensed(&world, &body, feet, &mut velocity, &mut ground, 0);
            assert_eq!(liquid, (x == 0.05).then_some(LiquidKind::Water));
            let mut cached_velocity = speed;
            let mut cached_ground = false;
            let (_, cached_liquid) = step_body_sensed(
                &cached,
                &body,
                feet,
                &mut cached_velocity,
                &mut cached_ground,
                0,
            );
            assert_eq!(cached_liquid, liquid);
            (feet, moved, velocity, ground)
        });
        let actors = expected.map(|(feet, ..)| {
            world
                .spawn((Position(feet), Velocity(speed), OnGround(false), body))
                .id()
        });
        world.run_system_cached(tick_physics).unwrap();
        for (actor, (_, feet, velocity, ground)) in actors.into_iter().zip(expected) {
            assert_eq!(world.get::<Position>(actor).unwrap().0, feet);
            assert_eq!(world.get::<Velocity>(actor).unwrap().0, velocity);
            assert_eq!(world.get::<OnGround>(actor).unwrap().0, ground);
        }
    }
}
