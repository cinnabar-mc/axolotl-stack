//! `minecraft:painting`: a picture on a wall.
//!
//! A built-in actor without a behaviour-pack definition, so it is no
//! `MobKind`: it hangs still in the cells in front of its wall, sends
//! `AddPainting` and `RemoveActor` ([`sync_viewers`]) and nothing between.
//! What it can show is `unastar_data::paintings`.
//!
//! - The item hangs the largest painting that fits around the clicked face,
//!   one of that size at random ([`hang`]). Every block behind it has to stop
//!   movement (the native flag, which signs and pressure plates have) or be a
//!   repeater or comparator; blocks in front may not touch it, nor may another
//!   painting or an item frame.
//! - It comes off when its wall or the space before it changes and it still
//!   does not fit [`FALL_TICKS`] later, when a player hits it ([`hit`]), and
//!   by explosions and projectiles. It drops its item under `doEntityDrops`,
//!   except to a creative player.
//! - It is saved with its chunk, with the tags public documentation lists
//!   (`Motif`, `Dir`, `Direction`).
//!
//! No BDS recording of a painting exists yet: where it hangs around the click
//! and its position on the wire are those of public server software, which
//! agree; the rest is in the parity row's `provisional`.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet, VecDeque};

use bevy_ecs::lifecycle::HookContext;
use bevy_ecs::prelude::*;
use bevy_ecs::world::DeferredWorld;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{ActorRuntimeId, ActorUniqueId, Vec3};
use jolyne::valentine::{AddPaintingPacket, McpePacket, RemoveActorPacket};
use rand::seq::SliceRandom;
use unastar_data::game_rules::GameRuleValue;
use unastar_data::paintings::{self, Motif};
use zuri_nbt::{NBTTag, encoding::LittleEndian, tag};

use crate::ecs::TickCounter;
use crate::entity::components::{
    ActorViewers, GameMode, Health, PlayerSession, Position, RuntimeId,
};
use crate::entity::item_drop::{EntityRandom, next_actor_id, spawn_item_drop};
use crate::entity::mob::constants::MELEE_REACH;
use crate::entity::mob::net::sound::level_event;
use crate::entity::mob::persistence::MobUniqueId;
use crate::entity::player_life::pvp::CREATIVE_REACH;
use crate::entity::send_range::{Candidates, ViewerChanges};
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::registry::collision::{Aabb, block_collision_aabbs};
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::server::game::placement::{Horizontal, horizontal_of_face};
use crate::server::game::world_stack;
use crate::world::ecs::{BlockChanged, ChunkManager, ChunkStateFlags, world_to_chunk_coords};
use crate::world::rules::GameRules;

/// The actor's identifier, and its item's.
pub const IDENTIFIER: &str = "minecraft:painting";

/// How thick a painting is.
const THICKNESS: f64 = 1.0 / 16.0;

/// Ticks a painting stays on a wall that no longer holds it (minecraft.wiki).
const FALL_TICKS: u64 = 20;

/// How far in front of the wall the item appears.
const DROP_OFFSET: f64 = 0.15;

/// Level events of an item frame that is hung and taken down, which public
/// server software plays for paintings too.
const LEVEL_EVENT_HUNG: i32 = 1042;
const LEVEL_EVENT_TAKEN_DOWN: i32 = 1041;

/// More cells than this around a flying projectile are not looked up one by
/// one: every painting is tried instead.
const MAX_PATH_CELLS: i64 = 512;

/// Farthest coordinate a saved painting may have.
const MAX_COORDINATE: f64 = 30_000_000.0;

/// The cells a painting fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spot {
    /// The way the painting looks; the wall is behind it.
    facing: Horizontal,
    /// Its lowest cell with the smallest coordinates.
    corner: IVec3,
    width: u8,
    height: u8,
}

/// The way along a wall that faces `facing` in which coordinates grow.
fn along(facing: Horizontal) -> IVec3 {
    match facing {
        Horizontal::North | Horizontal::South => IVec3::X,
        Horizontal::West | Horizontal::East => IVec3::Z,
    }
}

impl Spot {
    /// The cells of a painting of `size` hung on the face with `cell` in front
    /// of it: that is its middle cell or, of an even number, the last one
    /// before the middle, from the left (of who looks at it) and from below.
    fn around(cell: IVec3, facing: Horizontal, (width, height): (u8, u8)) -> Self {
        let before = |blocks: u8| i32::from((blocks - 1) / 2);
        let right = facing.clockwise().opposite().step();
        let first = cell - right * before(width) - IVec3::Y * before(height);
        let last = first + right * i32::from(width - 1);
        Self {
            facing,
            corner: first.min(last),
            width,
            height,
        }
    }

    /// The cells of a painting of `size` with its middle at `centre`.
    fn centred(centre: DVec3, facing: Horizontal, (width, height): (u8, u8)) -> Self {
        let out = facing.step();
        let size = along(facing) * i32::from(width) + IVec3::Y * i32::from(height);
        // On whole blocks: the wall's plane, and the edges along it.
        let edge = centre - size.as_dvec3() * 0.5 - out.as_dvec3() * (THICKNESS / 2.0);
        Self {
            facing,
            corner: edge.round().as_ivec3() + out.min(IVec3::ZERO),
            width,
            height,
        }
    }

    fn cells(self) -> impl Iterator<Item = IVec3> {
        let along = along(self.facing);
        (0..i32::from(self.width)).flat_map(move |u| {
            (0..i32::from(self.height)).map(move |v| self.corner + along * u + IVec3::Y * v)
        })
    }

    /// The painting's box, against its wall.
    fn aabb(self) -> Aabb {
        let size = along(self.facing) * i32::from(self.width) + IVec3::Y * i32::from(self.height);
        let out = self.facing.step();
        // The wall is at the far end of the cell when it faces the smaller
        // coordinates.
        let min = self.corner.as_dvec3() + out.min(IVec3::ZERO).as_dvec3() * (THICKNESS - 1.0);
        Aabb::new(
            min,
            min + size.as_dvec3() + out.abs().as_dvec3() * THICKNESS,
        )
    }

    fn centre(self) -> DVec3 {
        let aabb = self.aabb();
        (aabb.min + aabb.max) * 0.5
    }

    /// Whether the blocks let a painting hang here; `None` when that depends
    /// on one that is not loaded.
    fn holds(self, world: &World) -> Option<bool> {
        let aabb = self.aabb();
        let behind = self.facing.opposite().step();
        let mut loaded = true;
        for cell in self.cells() {
            match world.block_at(cell + behind) {
                Some(wall) if !is_wall(world, wall) => return Some(false),
                Some(_) => {}
                None => loaded = false,
            }
            match world.block_at(cell) {
                Some(front) if in_the_way(world, front, cell, &aabb) => return Some(false),
                Some(_) => {}
                None => loaded = false,
            }
        }
        loaded.then_some(true)
    }
}

/// Whether block state `state` holds a painting.
fn is_wall(world: &World, state: u32) -> bool {
    world
        .registry()
        .get_by_runtime_id(state)
        .is_some_and(|entry| {
            entry.data.blocks_motion
                || matches!(
                    entry.block_id(),
                    BlockId::UNPOWERED_REPEATER
                        | BlockId::POWERED_REPEATER
                        | BlockId::UNPOWERED_COMPARATOR
                        | BlockId::POWERED_COMPARATOR
                )
        })
}

/// Whether the block `state` at `cell` leaves no room for the box of a
/// painting: it touches it, or is an item frame.
fn in_the_way(world: &World, state: u32, cell: IVec3, aabb: &Aabb) -> bool {
    world
        .registry()
        .get_by_runtime_id(state)
        .is_some_and(|entry| matches!(entry.block_id(), BlockId::FRAME | BlockId::GLOW_FRAME))
        || block_collision_aabbs(state).any(|b| b.offset(cell.as_dvec3()).intersects(aabb))
}

/// A painting on a wall.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(on_insert = hung, on_replace = gone)]
pub struct Painting {
    motif: &'static Motif,
    spot: Spot,
}

/// The loaded paintings, and the ones that may have lost their wall.
#[derive(Resource, Debug, Default)]
pub struct Paintings {
    /// By the cells they fill and the blocks they hang on.
    near: HashMap<IVec3, Vec<Entity>>,
    /// By the runtime id viewers know them by.
    ids: HashMap<i64, Entity>,
    /// When to look at a painting's wall, the earliest first, and whose turn
    /// is set.
    checks: VecDeque<(u64, Entity)>,
    waiting: HashSet<Entity>,
}

impl Paintings {
    fn check_at(&mut self, tick: u64, painting: Entity) {
        if self.waiting.insert(painting) {
            self.checks.push_back((tick, painting));
        }
    }
}

/// The cells of `spot` and the blocks behind them.
fn cells_and_wall(spot: Spot) -> impl Iterator<Item = IVec3> {
    let behind = spot.facing.opposite().step();
    spot.cells().flat_map(move |cell| [cell, cell + behind])
}

fn hung(mut world: DeferredWorld<'_>, context: HookContext) {
    let (Some(spot), id) = (
        world.get::<Painting>(context.entity).map(|p| p.spot),
        world.get::<RuntimeId>(context.entity).map(|id| id.0),
    ) else {
        return;
    };
    if let Some(mut paintings) = world.get_resource_mut::<Paintings>() {
        for cell in cells_and_wall(spot) {
            paintings.near.entry(cell).or_default().push(context.entity);
        }
        if let Some(id) = id {
            paintings.ids.insert(id, context.entity);
        }
    }
}

fn gone(mut world: DeferredWorld<'_>, context: HookContext) {
    let (Some(spot), id) = (
        world.get::<Painting>(context.entity).map(|p| p.spot),
        world.get::<RuntimeId>(context.entity).map(|id| id.0),
    ) else {
        return;
    };
    if let Some(mut paintings) = world.get_resource_mut::<Paintings>() {
        for cell in cells_and_wall(spot) {
            if let Some(here) = paintings.near.get_mut(&cell) {
                here.retain(|&painting| painting != context.entity);
                if here.is_empty() {
                    paintings.near.remove(&cell);
                }
            }
        }
        if let Some(id) = id {
            paintings.ids.remove(&id);
        }
        paintings.waiting.remove(&context.entity);
    }
}

/// Whether another painting is in the way of one at `spot`.
fn overlaps(world: &World, spot: Spot) -> bool {
    let Some(paintings) = world.get_resource::<Paintings>() else {
        return false;
    };
    let aabb = spot.aabb();
    spot.cells()
        .filter_map(|cell| paintings.near.get(&cell))
        .flatten()
        .filter_map(|&other| world.get::<Painting>(other))
        .any(|other| other.spot.aabb().intersects(&aabb))
}

/// Hang a painting on `face` of the block at `clicked`: one of the largest
/// that fit, at random. Whether one fits.
pub(crate) fn hang(world: &mut World, clicked: IVec3, face: u8) -> bool {
    let Some(facing) = horizontal_of_face(face) else {
        return false;
    };
    let cell = clicked + facing.step();
    let placeable = || paintings::motifs().iter().filter(|m| !m.by_command_only);
    let area = |(width, height): (u8, u8)| width * height;
    let mut sizes: Vec<(u8, u8)> = placeable().map(|m| (m.width, m.height)).collect();
    sizes.sort_unstable_by_key(|&size| (Reverse(area(size)), size));
    sizes.dedup();
    let mut fitting: Vec<(u8, u8)> = Vec::new();
    for size in sizes {
        if fitting
            .first()
            .is_some_and(|&found| area(found) > area(size))
        {
            break;
        }
        let spot = Spot::around(cell, facing, size);
        if spot.holds(world) == Some(true) && !overlaps(world, spot) {
            fitting.push(size);
        }
    }
    let motifs: Vec<&'static Motif> = placeable()
        .filter(|motif| fitting.contains(&(motif.width, motif.height)))
        .collect();
    let motif = {
        let mut rng = world.get_resource_or_init::<EntityRandom>();
        motifs.choose(&mut rng.0).copied()
    };
    let Some(motif) = motif else {
        return false;
    };
    let spot = Spot::around(cell, facing, (motif.width, motif.height));
    spawn(world, Painting { motif, spot });
    save_chunk(world, spot);
    level_event(world, spot.centre(), LEVEL_EVENT_HUNG, 0);
    true
}

fn spawn(world: &mut World, painting: Painting) -> Entity {
    world.init_resource::<Paintings>();
    let runtime_id = next_actor_id(world);
    world
        .spawn((
            painting,
            Position(painting.spot.centre()),
            RuntimeId(runtime_id),
            ActorViewers::default(),
        ))
        .id()
}

/// Have the chunk that `spot`'s painting is saved with written again: no
/// block of it changed.
fn save_chunk(world: &mut World, spot: Spot) {
    let centre = spot.centre().floor().as_ivec3();
    let (x, z) = world_to_chunk_coords(centre.x, centre.z);
    if let Some(chunk) = world
        .get_resource::<ChunkManager>()
        .and_then(|chunks| chunks.get_by_coords(x, z))
        && let Some(mut flags) = world.get_mut::<ChunkStateFlags>(chunk)
    {
        flags.mark_dirty();
    }
}

/// Whether actors that are no mobs drop items: the `doEntityDrops` game rule.
fn entity_drops(world: &World) -> bool {
    world.get_resource::<GameRules>().is_none_or(|rules| {
        !matches!(
            rules.value("doEntityDrops"),
            Some((_, GameRuleValue::Bool(false)))
        )
    })
}

/// Take `painting` off its wall, leaving its item with `drops`.
pub(crate) fn take_down(world: &mut World, painting: Entity, drops: bool) {
    let Some(spot) = world.get::<Painting>(painting).map(|p| p.spot) else {
        return;
    };
    world.despawn(painting);
    save_chunk(world, spot);
    let centre = spot.centre();
    level_event(world, centre, LEVEL_EVENT_TAKEN_DOWN, 0);
    if drops
        && entity_drops(world)
        && let Some(stack) = world_stack(world, IDENTIFIER, 1)
    {
        let before = centre + spot.facing.step().as_dvec3() * DROP_OFFSET;
        spawn_item_drop(world, before, stack, None);
    }
}

/// The painting viewers know by `runtime_id`.
pub(crate) fn by_runtime_id(world: &World, runtime_id: u64) -> Option<Entity> {
    let id = i64::try_from(runtime_id).ok()?;
    world.get_resource::<Paintings>()?.ids.get(&id).copied()
}

/// A player hits `painting`, which takes it down.
pub(crate) fn hit(world: &mut World, player: Entity, painting: Entity) {
    let (Some(spot), Some(&mode), Some(eye)) = (
        world.get::<Painting>(painting).map(|p| p.spot),
        world.get::<GameMode>(player),
        world.get::<Position>(player).map(|position| position.0),
    ) else {
        return;
    };
    let reach = if mode == GameMode::Creative {
        CREATIVE_REACH
    } else {
        MELEE_REACH
    };
    let aabb = spot.aabb();
    if mode == GameMode::Spectator
        || world.get::<Health>(player).is_some_and(Health::is_dead)
        || !may(world, player, Ability::AttackMobs)
        || !eye.is_finite()
        || eye.distance_squared(eye.clamp(aabb.min, aabb.max)) > reach * reach
    {
        return;
    }
    take_down(world, painting, mode != GameMode::Creative);
}

/// The paintings whose boxes touch `region`, a box around a projectile's way.
pub(crate) fn touching(world: &World, region: &Aabb) -> Vec<(Entity, Aabb)> {
    let Some(paintings) = world
        .get_resource::<Paintings>()
        .filter(|paintings| !paintings.ids.is_empty())
    else {
        return Vec::new();
    };
    let (low, high) = (region.min.floor().as_ivec3(), region.max.floor().as_ivec3());
    let count = |low: i32, high: i32| i64::from(high) - i64::from(low) + 1;
    let cells = count(low.x, high.x)
        .saturating_mul(count(low.y, high.y))
        .saturating_mul(count(low.z, high.z));
    let mut found: Vec<Entity> = if cells <= MAX_PATH_CELLS {
        (low.x..=high.x)
            .flat_map(|x| (low.y..=high.y).map(move |y| (x, y)))
            .flat_map(|(x, y)| (low.z..=high.z).map(move |z| IVec3::new(x, y, z)))
            .filter_map(|cell| paintings.near.get(&cell))
            .flatten()
            .copied()
            .collect()
    } else {
        paintings.ids.values().copied().collect()
    };
    found.sort_unstable();
    found.dedup();
    found
        .into_iter()
        .filter_map(|painting| {
            let aabb = world.get::<Painting>(painting)?.spot.aabb();
            aabb.intersects(region).then_some((painting, aabb))
        })
        .collect()
}

/// The paintings within `reach` of `centre`, for an explosion there.
pub(crate) fn within(world: &World, centre: DVec3, reach: f64) -> Vec<(Entity, Aabb)> {
    let Some(paintings) = world.get_resource::<Paintings>() else {
        return Vec::new();
    };
    let mut found: Vec<(Entity, Aabb)> = paintings
        .ids
        .values()
        .filter_map(|&painting| {
            let aabb = world.get::<Painting>(painting)?.spot.aabb();
            let nearest = centre.clamp(aabb.min, aabb.max);
            (centre.distance(nearest) <= reach).then_some((painting, aabb))
        })
        .collect();
    found.sort_unstable_by_key(|(painting, _)| *painting);
    found
}

/// Observer: a block changed that a painting hangs on or that is before it.
pub fn watch_walls(
    changed: On<BlockChanged>,
    paintings: Option<ResMut<Paintings>>,
    ticks: Option<Res<TickCounter>>,
) {
    let (Some(mut paintings), Some(ticks)) = (paintings, ticks) else {
        return;
    };
    let Some(here) = paintings.near.get(&changed.event().block_pos).cloned() else {
        return;
    };
    for painting in here {
        paintings.check_at(ticks.current + FALL_TICKS, painting);
    }
}

/// System (exclusive, `EntityLogicSet`): paintings whose wall changed
/// [`FALL_TICKS`] ago fall unless it holds them.
pub fn drop_unheld(world: &mut World) {
    let now = world.resource::<TickCounter>().current;
    loop {
        let due = {
            let Some(mut paintings) = world.get_resource_mut::<Paintings>() else {
                return;
            };
            if paintings.checks.front().is_none_or(|(tick, _)| *tick > now) {
                return;
            }
            let Some((_, painting)) = paintings.checks.pop_front() else {
                return;
            };
            // One that went in the meantime no longer waits.
            paintings.waiting.remove(&painting).then_some(painting)
        };
        if let Some(painting) = due
            && let Some(spot) = world.get::<Painting>(painting).map(|p| p.spot)
            && spot.holds(world) == Some(false)
        {
            take_down(world, painting, true);
        }
    }
}

/// The packet that shows a painting.
fn add_packet(runtime_id: i64, painting: &Painting) -> AddPaintingPacket {
    let centre = painting.spot.centre();
    AddPaintingPacket {
        target_actor_id: ActorUniqueId {
            actor_unique_id: runtime_id,
        },
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id as u64,
        },
        position: Vec3 {
            x: centre.x as f32,
            y: centre.y as f32,
            z: centre.z as f32,
        },
        direction: painting.spot.facing.legacy(),
        motif: painting.motif.name.as_str().into(),
    }
}

/// System (`NetworkSendSet`): keep every painting spawned on the clients in
/// its send range.
pub fn sync_viewers(
    sessions: Query<(Entity, &PlayerSession, Option<&Position>)>,
    mut paintings: Query<(&RuntimeId, &Position, &Painting, &mut ActorViewers)>,
) {
    if paintings.is_empty() {
        return;
    }
    let candidates = Candidates::new(
        sessions
            .iter()
            .filter_map(|(entity, _, position)| Some((entity, position?.0))),
    );
    for (runtime_id, position, painting, mut viewers) in &mut paintings {
        let desired = candidates.in_range_of(position.0, None);
        let changes = ViewerChanges::update(&mut viewers, &desired, &candidates);
        for viewer in &changes.gone {
            if let Ok((_, session, _)) = sessions.get(*viewer) {
                let _ = session.send(McpePacket::from(RemoveActorPacket {
                    target_actor_id: ActorUniqueId {
                        actor_unique_id: runtime_id.0,
                    },
                }));
            }
        }
        for viewer in changes.fresh {
            if let Ok((_, session, _)) = sessions.get(viewer)
                && session.send(McpePacket::from(add_packet(runtime_id.0, painting)))
            {
                viewers.viewers.push(viewer);
            }
        }
    }
}

/// `painting` as Bedrock actor NBT, with the tags every actor has.
pub(in crate::entity) fn encode(world: &World, painting: Entity, unique_id: i64) -> Vec<u8> {
    let Some(&Painting { motif, spot }) = world.get::<Painting>(painting) else {
        return Vec::new();
    };
    let direction = spot.facing.legacy() as u8;
    let floats = |values: &[f64]| {
        tag::List(
            values
                .iter()
                .map(|&value| NBTTag::Float((value as f32).into()))
                .collect(),
        )
    };
    let fields = tag::Compound::builder()
        .with_string("identifier", IDENTIFIER)
        .with_long("UniqueID", unique_id)
        .with_list("Pos", floats(&spot.centre().to_array()))
        .with_list("Rotation", floats(&[f64::from(direction) * 90.0, 0.0]))
        .with_list("Motion", floats(&[0.0, 0.0, 0.0]))
        .with_byte("Dir", direction)
        .with_byte("Direction", direction)
        .with_string("Motif", motif.name.as_str())
        .build();
    let mut out = Vec::new();
    NBTTag::Compound(fields)
        .write(&mut out, LittleEndian)
        .expect("actor NBT lists are homogeneous and write into a Vec");
    out
}

/// Hang a saved painting again; `None` for one this server does not know or
/// that is outside the world. Its wall is looked at once, in case that changed
/// without it.
pub(in crate::entity) fn restore(
    world: &mut World,
    centre: DVec3,
    direction: u8,
    motif: &str,
    unique_id: i64,
) -> Option<Entity> {
    let motif = paintings::by_name(motif)?;
    if !centre.is_finite() || centre.abs().max_element() > MAX_COORDINATE {
        return None;
    }
    let facing = Horizontal::from_legacy(i32::from(direction));
    let spot = Spot::centred(centre, facing, (motif.width, motif.height));
    let painting = spawn(world, Painting { motif, spot });
    world.entity_mut(painting).insert(MobUniqueId(unique_id));
    let now = world
        .get_resource::<TickCounter>()
        .map_or(0, |ticks| ticks.current);
    world
        .resource_mut::<Paintings>()
        .check_at(now + FALL_TICKS, painting);
    Some(painting)
}

#[cfg(test)]
mod tests;
