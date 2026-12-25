//! `minecraft:leash_knot`: the knot on a fence that holds the mobs tied to
//! it.
//!
//! A built-in actor without a behaviour-pack definition, so it is no
//! `MobKind`: it stands still in the middle of its fence a quarter block up,
//! has no attributes and sends only its `AddActor` ([`sync_knot_viewers`])
//! and `RemoveActor`. Its actor data is the BDS 1.26.51 capture
//! `operator/summons/leash_knot.bin`. Players make one knot per fence;
//! `/summon` and saved worlds can put more on a block, and all of them are
//! used, hit and broken like the first ([`LeashKnots`]).
//!
//! A knot goes when its fence does ([`break_with_fence`]), or when a player
//! uses or hits it (`mob::interaction::leash`). Every lead it holds then
//! breaks and drops at its mob. It is saved with its chunk, with the
//! `UniqueID` the tied mobs' `LeasherID` names.

use std::collections::HashMap;

use bevy_ecs::lifecycle::HookContext;
use bevy_ecs::prelude::*;
use bevy_ecs::world::DeferredWorld;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{ActorRuntimeId, ActorUniqueId, Vec2, Vec3};
use jolyne::valentine::{AddActorPacket, McpePacket, RemoveActorPacket, actor_data_i_ds as ids};
use zuri_nbt::{NBTTag, tag};

use super::{break_lead, held_by};
use crate::entity::components::{ActorViewers, PlayerSession, Position, RuntimeId};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::item_drop::next_actor_id;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::persistence::{Exchanged, MobUniqueId};
use crate::entity::send_range::{Candidates, ViewerChanges};
use crate::item::nbt::write_sorted;
use crate::registry::BlockRegistry;
use crate::registry::collision::{Connectable, connectable};
use crate::server::game::types::BlockRegistryResource;
use crate::world::ecs::BlockChanged;

/// The actor's identifier.
pub const IDENTIFIER: &str = "minecraft:leash_knot";

/// Where in its block a knot stands (BDS 1.26.51: -1.5, -59.75, 0.5 on the
/// fence at -2, -60, 0).
const IN_BLOCK: DVec3 = DVec3::new(0.5, 0.25, 0.5);

/// Width and height of a knot in its actor data.
const BOX: (f32, f32) = (0.6, 1.8);

/// A leash knot on the fence at `block`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(on_insert = knot_inserted, on_replace = knot_replaced)]
pub struct LeashKnot {
    pub block: IVec3,
}

/// The loaded knots by the block they are on, the oldest first.
#[derive(Resource, Debug, Default)]
pub struct LeashKnots(HashMap<IVec3, Vec<Entity>>);

fn knot_inserted(mut world: DeferredWorld<'_>, context: HookContext) {
    let Some(block) = world
        .get::<LeashKnot>(context.entity)
        .map(|knot| knot.block)
    else {
        return;
    };
    if let Some(mut knots) = world.get_resource_mut::<LeashKnots>() {
        knots.0.entry(block).or_default().push(context.entity);
    }
}

fn knot_replaced(mut world: DeferredWorld<'_>, context: HookContext) {
    let Some(block) = world
        .get::<LeashKnot>(context.entity)
        .map(|knot| knot.block)
    else {
        return;
    };
    if let Some(mut knots) = world.get_resource_mut::<LeashKnots>()
        && let Some(on_block) = knots.0.get_mut(&block)
    {
        on_block.retain(|&knot| knot != context.entity);
        if on_block.is_empty() {
            knots.0.remove(&block);
        }
    }
}

/// Whether block state `state` can hold a knot.
pub fn is_fence(registry: &BlockRegistry, state: u32) -> bool {
    registry
        .get_by_runtime_id(state)
        .is_some_and(|entry| matches!(connectable(entry), Some(Connectable::Fence { .. })))
}

/// The knot on `block` that a click on the fence ties mobs to.
pub fn at(world: &World, block: IVec3) -> Option<Entity> {
    let knots = world.get_resource::<LeashKnots>()?;
    knots.0.get(&block)?.first().copied()
}

/// The knot viewers know by `runtime_id`.
pub fn by_runtime_id(world: &World, runtime_id: u64) -> Option<Entity> {
    world
        .get_resource::<LeashKnots>()?
        .0
        .values()
        .flatten()
        .copied()
        .find(|&knot| {
            world
                .get::<RuntimeId>(knot)
                .is_some_and(|id| id.0 as u64 == runtime_id)
        })
}

/// Put a knot on the fence at `block`.
pub fn tie(world: &mut World, block: IVec3) -> Entity {
    let knot = spawn(world, block.as_dvec3() + IN_BLOCK);
    // The mobs on it name it: they are saved together.
    world.entity_mut(knot).insert(Exchanged);
    knot
}

/// Create a knot at `position`, in whatever block that is (`/summon`, a
/// saved knot).
pub fn spawn(world: &mut World, position: DVec3) -> Entity {
    world.init_resource::<LeashKnots>();
    let runtime_id = next_actor_id(world);
    let mut metadata = EntityMetadata::actor_base();
    metadata.set_float(ids::RESERVED_053, BOX.0);
    metadata.set_float(ids::RESERVED_054, BOX.1);
    world
        .spawn((
            LeashKnot {
                block: position.floor().as_ivec3(),
            },
            Position(position),
            RuntimeId(runtime_id),
            metadata,
            ActorViewers::default(),
        ))
        .id()
}

/// Remove `knot`: the leads it holds break, `leashknot.break` plays at it.
pub fn break_knot(world: &mut World, knot: Entity) {
    if world.get::<LeashKnot>(knot).is_none() {
        return;
    }
    for mob in held_by(world, knot) {
        break_lead(world, mob);
    }
    if let Some(position) = world.get::<Position>(knot).map(|position| position.0) {
        play_level_sound(world, None, position, "leashknot.break", -1);
    }
    // An event of a freed mob may have removed it already.
    if let Ok(knot) = world.get_entity_mut(knot) {
        knot.despawn();
    }
}

/// Observer: the knots of a fence that became another kind of block break,
/// in the tick of the change as on BDS 1.26.51.
pub fn break_with_fence(
    changed: On<BlockChanged>,
    knots: Option<Res<LeashKnots>>,
    blocks: Option<Res<BlockRegistryResource>>,
    mut commands: Commands,
) {
    let (Some(knots), Some(blocks)) = (knots, blocks) else {
        return;
    };
    let event = changed.event();
    if let Some(on_block) = knots.0.get(&event.block_pos)
        && !is_fence(&blocks.0, event.new_block)
    {
        for &knot in on_block {
            commands.queue(move |world: &mut World| break_knot(world, knot));
        }
    }
}

/// The `AddActor` of a knot.
pub(crate) fn add_actor_packet(
    runtime_id: i64,
    position: DVec3,
    metadata: &EntityMetadata,
) -> AddActorPacket {
    AddActorPacket {
        target_actor_id: ActorUniqueId {
            actor_unique_id: runtime_id,
        },
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id as u64,
        },
        actor_type: IDENTIFIER.into(),
        position: Vec3 {
            x: position.x as f32,
            y: position.y as f32,
            z: position.z as f32,
        },
        velocity: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        rotation: Vec2 { x: 0.0, y: 0.0 },
        y_head_rotation: 0.0,
        y_body_rotation: 0.0,
        attributes_list: Vec::new(),
        actor_data: metadata.snapshot(),
        synched_properties: Default::default(),
        actor_links: Vec::new(),
    }
}

/// System (`NetworkSendSet`, before the mobs' actor data, which names the
/// knot): keep every knot spawned on the clients in its send range.
#[allow(clippy::type_complexity)]
pub fn sync_knot_viewers(
    sessions: Query<(Entity, &PlayerSession, Option<&Position>)>,
    mut knots: Query<
        (&RuntimeId, &Position, &EntityMetadata, &mut ActorViewers),
        (With<LeashKnot>, Without<crate::entity::births::Newborn>),
    >,
) {
    if knots.is_empty() {
        return;
    }
    let candidates = Candidates::new(
        sessions
            .iter()
            .filter_map(|(entity, _, position)| Some((entity, position?.0))),
    );
    for (runtime_id, position, metadata, mut viewers) in &mut knots {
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
        if changes.fresh.is_empty() {
            continue;
        }
        let spawn = McpePacket::from(add_actor_packet(runtime_id.0, position.0, metadata));
        for viewer in changes.fresh {
            if let Ok((_, session, _)) = sessions.get(viewer)
                && session.send(spawn.clone())
            {
                viewers.viewers.push(viewer);
            }
        }
    }
}

/// `knot` as Bedrock actor NBT, with the tags every actor has.
pub(in crate::entity::mob) fn encode(world: &World, knot: Entity, unique_id: i64) -> Vec<u8> {
    let position = world
        .get::<Position>(knot)
        .map_or(DVec3::ZERO, |position| position.0);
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
        .with_list("Pos", floats(&position.to_array()))
        .with_list("Rotation", floats(&[0.0, 0.0]))
        .with_list("Motion", floats(&[0.0, 0.0, 0.0]))
        .build();
    let mut out = Vec::new();
    // Sorted, so that a knot that did not change is the same bytes again.
    write_sorted(&mut out, &fields)
        .expect("actor NBT lists are homogeneous and its strings are short");
    out
}

/// Restore a saved knot.
pub(in crate::entity::mob) fn restore(
    world: &mut World,
    position: DVec3,
    unique_id: i64,
) -> Entity {
    let knot = spawn(world, position);
    world.entity_mut(knot).insert(MobUniqueId(unique_id));
    knot
}
