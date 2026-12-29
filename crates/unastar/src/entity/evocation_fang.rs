//! Evocation fangs (`minecraft:evocation_fang`), the evoker's attack.
//!
//! The actor has no behaviour-pack definition. Its actor data is that of
//! the BDS 1.26.51 summon (`operator/summons/evocation_fang.bin`); a fang a
//! spell summons also carries the authored life (`DATA_LIFETIME_TICKS`), which
//! the vanilla client animation counts down (`query.life_span`), and its caster
//! (`OWNER`).
//!
//! Measured on BDS 1.26.71 (`testdata/bds-1.26.71-evoker.json`,
//! `docs/research/illagers-bds-1.26.71.md`): a fang bites once,
//! [`FANG_BITE_TICK`] ticks after it rose, for [`FANG_DAMAGE`] magic damage that
//! armour does not lower, whatever touches its box grown by [`FANG_REACH`]
//! sideways and not up or down, except illagers: another's vex, a witch and a
//! ravager are bitten. One that nobody cast bites illagers too. The sounds
//! `throw` and `fang` come with the bite. It is gone [`FANG_LIFE`] ticks after it
//! rose, whatever life its spell authors.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{ActorRuntimeId, ActorUniqueId, Vec2, Vec3};
use jolyne::valentine::{AddActorPacket, actor_data_i_ds as ids};
use unastar_data::actor_components::body::ActorDamageCause;

use crate::ecs::TickCounter;
use crate::entity::components::{
    ActorViewers, GravityStage, GroundFriction, Mob, OnGround, PhysicsBody, PhysicsModel, Player,
    Position, Rotation, RuntimeId, Velocity,
};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::item_drop::next_actor_id;
use crate::entity::mob::ai::wire_actor_id;
use crate::entity::mob::combat::{Hit, hurt_mob};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::events::is_family;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::state::Dead;
use crate::entity::player_life::hurt_player;
use crate::registry::collision::Aabb;

pub const IDENTIFIER: &str = "minecraft:evocation_fang";
/// The age a fang leaves at: it stands for ten ticks, the one it came in (age 0)
/// among them.
pub const FANG_LIFE: u64 = 10;
/// Ticks from a fang's appearance to its bite.
pub const FANG_BITE_TICK: u64 = 2;
pub const FANG_DAMAGE: f32 = 6.0;
/// How far beside its box a fang bites.
pub const FANG_REACH: f64 = 0.2;

/// The fang: its caster and the tick it rose on.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvocationFang {
    pub owner: Option<Entity>,
    pub spawned_tick: u64,
}

/// The box of the native summon; fangs neither fall nor move.
pub const FANG_BODY: PhysicsBody = PhysicsBody {
    model: PhysicsModel::Generic,
    width: 1.0,
    height: 0.8,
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

/// Raise a fang with its feet at `position` whose viewers are told it lives
/// `life_ticks`.
pub fn spawn_fang(
    world: &mut World,
    owner: Option<Entity>,
    position: DVec3,
    yaw: f32,
    life_ticks: u64,
) -> Entity {
    let metadata = metadata(
        owner.map(|owner| wire_actor_id(world, owner)),
        Some(life_ticks),
    );
    raise(world, owner, position, yaw, metadata)
}

/// Raise a fang nobody casts (`/summon`). BDS 1.26.51 tells its viewers no
/// lifetime and takes it away after ten ticks
/// (`entity/testdata/bds-1.26.51-ghost-and-fang.json`).
pub fn summon(world: &mut World, position: DVec3, yaw: f32) -> Entity {
    raise(world, None, position, yaw, metadata(None, None))
}

fn raise(
    world: &mut World,
    owner: Option<Entity>,
    position: DVec3,
    yaw: f32,
    metadata: EntityMetadata,
) -> Entity {
    let runtime_id = next_actor_id(world);
    let spawned_tick = world.resource::<TickCounter>().current;
    world
        .spawn((
            EvocationFang {
                owner,
                spawned_tick,
            },
            Position(position),
            Velocity(DVec3::ZERO),
            Rotation::new(yaw, 0.0),
            OnGround(false),
            FANG_BODY,
            RuntimeId(runtime_id),
            ActorViewers::default(),
            metadata,
        ))
        .id()
}

/// The actor data of a fang (see the module docs).
fn metadata(owner: Option<i64>, life_ticks: Option<u64>) -> EntityMetadata {
    let mut metadata = EntityMetadata::actor_base();
    metadata.set_float(ids::RESERVED_053, FANG_BODY.width as f32);
    metadata.set_float(ids::RESERVED_054, FANG_BODY.height as f32);
    if let Some(owner) = owner {
        metadata.set_long(ids::OWNER, owner);
    }
    if let Some(ticks) = life_ticks {
        let ticks = i32::try_from(ticks).unwrap_or(i32::MAX);
        metadata.set_int(ids::DATA_LIFETIME_TICKS, ticks);
    }
    metadata.mark_clean();
    metadata
}

/// The `AddActor` a new viewer of a fang receives.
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
        velocity: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        rotation: Vec2 {
            x: rotation.pitch,
            y: rotation.yaw,
        },
        y_head_rotation: 0.0,
        y_body_rotation: 0.0,
        attributes_list: Vec::new(),
        actor_data: metadata.snapshot(),
        synched_properties: Default::default(),
        actor_links: Vec::new(),
        passenger_block_data: None,
    }
}

/// System (exclusive, `EntityLogicSet`): fangs bite, then sink away.
pub fn tick_fangs(
    world: &mut World,
    fangs: &mut QueryState<(Entity, &EvocationFang, &Position)>,
    mut due: Local<Vec<(Entity, EvocationFang, DVec3)>>,
) {
    due.extend(
        fangs
            .iter(world)
            .map(|(entity, fang, position)| (entity, *fang, position.0)),
    );
    if due.is_empty() {
        return;
    }
    let now = world.resource::<TickCounter>().current;
    for (entity, fang, position) in due.drain(..) {
        let age = now.saturating_sub(fang.spawned_tick);
        if age == FANG_BITE_TICK {
            let middle = position + DVec3::Y * FANG_BODY.height / 2.0;
            play_level_sound(world, Some(entity), middle, "throw", -1);
            play_level_sound(world, Some(entity), position, "fang", -1);
            bite(world, &fang, position);
        }
        if age >= FANG_LIFE {
            world.despawn(entity);
        }
    }
}

/// Hurt everything the fang at `position` closes on.
fn bite(world: &mut World, fang: &EvocationFang, position: DVec3) {
    let jaws = Aabb::from_feet(position, FANG_BODY.width, FANG_BODY.height)
        .inflate(DVec3::new(FANG_REACH, 0.0, FANG_REACH));
    let hit = Hit {
        damage: FANG_DAMAGE,
        cause: ActorDamageCause::Magic,
        attacker: fang.owner.filter(|owner| world.get_entity(*owner).is_ok()),
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    };
    let players: Vec<Entity> = world
        .query_filtered::<(Entity, &Position), With<Player>>()
        .iter(world)
        .filter(|(_, eye)| crate::server::game::player_box(eye.0).intersects(&jaws))
        .map(|(player, _)| player)
        .collect();
    let mobs: Vec<Entity> = world
        .query_filtered::<(Entity, &Position, &PhysicsBody), (With<Mob>, Without<Dead>)>()
        .iter(world)
        .filter(|(_, feet, body)| {
            Aabb::from_feet(feet.0, body.width, body.height).intersects(&jaws)
        })
        .map(|(mob, ..)| mob)
        .collect();
    for player in players {
        hurt_player(world, player, &hit);
    }
    for mob in mobs {
        if !spared(world, fang, mob) {
            hurt_mob(world, mob, hit);
        }
    }
}

/// Whether the fang leaves `mob` alone.
fn spared(world: &World, fang: &EvocationFang, mob: Entity) -> bool {
    fang.owner.is_some() && is_family(world, mob, "illager")
}
