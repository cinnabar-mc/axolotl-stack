//! The elder guardian's ghost (`minecraft:elder_guardian_ghost`), which
//! `/summon` raises.
//!
//! It has no behaviour-pack definition. Its actor data and attributes are those of
//! the BDS 1.26.51 summon (`operator/summons/elder_guardian_ghost.bin`). It rises
//! half a block a tick through everything, for as long as it was watched
//! (`entity/testdata/bds-1.26.51-ghost-and-fang.json`: 40 ticks).
//!
//! Provisional: it is gone once it is above where blocks can be, nothing hurts it,
//! and it is not saved. The curse of an elder guardian sends its actor event alone
//! (`mob::combat::beam`), from which a client draws a ghost of its own.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{ActorRuntimeId, ActorUniqueId, SyncedAttribute, Vec2, Vec3};
use jolyne::valentine::{AddActorPacket, actor_data_i_ds as ids, actor_flags};

use crate::entity::components::{
    ActorViewers, GravityStage, GroundFriction, OnGround, PhysicsBody, PhysicsModel, Position,
    Rotation, RuntimeId, Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::item_drop::next_actor_id;

pub const IDENTIFIER: &str = "minecraft:elder_guardian_ghost";
/// Blocks it rises a tick.
const RISE: f64 = 0.5;

/// The marker of a ghost.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuardianGhost;

/// The box of the native summon; nothing stops it.
const BODY: PhysicsBody = PhysicsBody {
    model: PhysicsModel::Generic,
    width: 0.6,
    height: 1.8,
    network_y_offset: 0.0,
    gravity: 0.0,
    gravity_stage: GravityStage::BeforeMove,
    vertical_drag: 1.0,
    horizontal_drag: 1.0,
    ground_friction: GroundFriction::None,
    step_height: 0.0,
    wing_flap_drag: None,
    wall_climber: false,
    water_drag: None,
    collides: false,
    blocks: crate::entity::components::BlockTraits::NONE,
    motion: crate::entity::components::MotionModifiers::NONE,
};

/// Raise a ghost with its feet at `position`.
pub fn spawn(world: &mut World, position: DVec3, yaw: f32) -> Entity {
    let runtime_id = next_actor_id(world);
    world
        .spawn((
            GuardianGhost,
            Position(position),
            Velocity(DVec3::Y * RISE),
            Rotation::new(yaw, 0.0),
            OnGround(false),
            BODY,
            RuntimeId(runtime_id),
            ActorViewers::default(),
            metadata(),
        ))
        .id()
}

fn metadata() -> EntityMetadata {
    let mut flags = ActorFlags::default();
    flags
        .update(actor_flags::ELDER, true)
        .expect("catalogue flag index");
    let words = flags.snapshot();
    let mut metadata = EntityMetadata::living_base();
    metadata.set_byte(ids::NAMETAG_ALWAYS_SHOW, -1);
    metadata.set_float(ids::AMBIENT_SOUND_INTERVAL, 8.0);
    metadata.set_long(ids::RESERVED_0, words.words()[0] as i64);
    metadata.set_long(ids::RESERVED_092, words.words()[1] as i64);
    metadata.set_float(ids::RESERVED_053, BODY.width as f32);
    metadata.set_float(ids::RESERVED_054, BODY.height as f32);
    metadata.mark_clean();
    metadata
}

/// The attributes of the native summon: least, value, most.
const ATTRIBUTES: [(&str, f32, f32, f32); 9] = [
    ("minecraft:health", 0.0, 20.0, f32::MAX),
    ("minecraft:movement", 0.0, 0.7, f32::MAX),
    ("minecraft:underwater_movement", 0.0, 0.02, f32::MAX),
    ("minecraft:lava_movement", 0.0, 0.02, f32::MAX),
    ("minecraft:absorption", 0.0, 0.0, 16.0),
    ("minecraft:luck", -1024.0, 0.0, 1024.0),
    ("minecraft:friction_modifier", 0.0, 1.0, 256.0),
    ("minecraft:bounciness", 0.0, 0.0, 1.0),
    ("minecraft:air_drag_modifier", 0.0, 1.0, 256.0),
];

/// The `AddActor` a new viewer of a ghost receives.
pub fn add_actor_packet(
    runtime_id: i64,
    position: DVec3,
    rotation: &Rotation,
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
        rotation: Vec2 {
            x: rotation.pitch,
            y: rotation.yaw,
        },
        attributes_list: ATTRIBUTES
            .iter()
            .map(
                |&(name, min_value, current_value, max_value)| SyncedAttribute {
                    attribute_name: name.into(),
                    min_value,
                    current_value,
                    max_value,
                },
            )
            .collect(),
        actor_data: metadata.snapshot(),
        ..Default::default()
    }
}

/// System: ghosts above the world are gone.
pub fn tick_ghosts(
    world: &mut World,
    ghosts: &mut QueryState<(Entity, &Position), With<GuardianGhost>>,
) {
    let top = f64::from(crate::dimension::build_range(world).end);
    let gone: Vec<Entity> = ghosts
        .iter(world)
        .filter(|(_, feet)| feet.0.y > top)
        .map(|(ghost, _)| ghost)
        .collect();
    for ghost in gone {
        world.despawn(ghost);
    }
}
