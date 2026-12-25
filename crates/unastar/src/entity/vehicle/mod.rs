//! Boats and minecarts: actors that are not alive, carry riders and break
//! into their item.
//!
//! They come from their definitions as mobs do ([`crate::entity::mob`]):
//! component groups, events, properties, riders, replication and saving are
//! shared. They have no health, brain or living physics ([`Vehicle`] marks
//! them): [`tick_vehicles`] moves them.
//!
//! - [`boat`]: how a boat floats, slides and falls.
//! - [`steer`]: what a player steering a boat reports, and how far it is
//!   believed (decisions 0148 and, for the rest, 0101).
//! - [`cart`]: minecarts on and off rails, and what activator rails do.
//! - [`push`]: vehicles and other actors pushing each other, and mobs getting
//!   in.
//! - [`damage`]: hits, and what is left of a broken vehicle.
//! - [`place`]: vehicles from items, by players and dispensers.
//!
//! What BDS 1.26.51 was measured doing: the `AddActor` of each, and how both
//! fall (`mob/tests/vehicles.rs`). The rest follows the packs and public
//! descriptions; the parity rows list what is provisional.

pub mod boat;
pub mod cart;
pub mod damage;
pub mod place;
pub mod push;
pub mod steer;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_data::actor_identifiers::ActorType;

use crate::ecs::TickCounter;
use crate::entity::components::{
    BlockTraits, GravityStage, GroundFriction, MotionModifiers, PhysicsBody, PhysicsModel,
    Position, Velocity,
};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::vehicle::{FilteredEvent, RailMovement, WatchedBlocks};
use crate::entity::mob::events::{MobFacts, fire_named};
use crate::entity::riding::{Riding, riders_of};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::collision::Aabb;

/// Blocks a tick gravity adds to a falling vehicle (BDS 1.26.51, both).
pub(crate) const GRAVITY: f64 = 0.04;

/// What kind of vehicle an actor type is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VehicleClass {
    Boat,
    Minecart,
}

impl VehicleClass {
    pub fn of(actor_type: ActorType) -> Option<Self> {
        match actor_type {
            ActorType::Boat | ActorType::ChestBoat => Some(Self::Boat),
            ActorType::Minecart
            | ActorType::ChestMinecart
            | ActorType::CommandBlockMinecart
            | ActorType::HopperMinecart
            | ActorType::TntMinecart => Some(Self::Minecart),
            _ => None,
        }
    }

    /// How far above its feet clients are told it is (BDS 1.26.51: summoned
    /// at y 136, boats were added at 136.375 and minecarts at 136.35).
    pub fn network_y_offset(self) -> f64 {
        match self {
            Self::Boat => 0.375,
            Self::Minecart => 0.35,
        }
    }

    /// Its box, for everything that asks for a body; the living physics step
    /// leaves vehicles alone.
    pub fn body(self, width: f64, height: f64) -> PhysicsBody {
        PhysicsBody {
            model: PhysicsModel::Generic,
            width,
            height,
            network_y_offset: self.network_y_offset(),
            gravity: GRAVITY,
            gravity_stage: match self {
                Self::Boat => GravityStage::AfterMove,
                Self::Minecart => GravityStage::BeforeMove,
            },
            vertical_drag: match self {
                Self::Boat => boat::AIR_DRAG,
                Self::Minecart => 1.0,
            },
            horizontal_drag: 1.0,
            ground_friction: GroundFriction::None,
            step_height: 0.0,
            wing_flap_drag: None,
            wall_climber: false,
            water_drag: None,
            collides: true,
            blocks: BlockTraits::NONE,
            motion: MotionModifiers::NONE,
        }
    }

    /// The actor data BDS 1.26.51's summon of `actor` carries before its
    /// definition's.
    pub fn actor_data(self, actor: ActorType) -> EntityMetadata {
        let mut data = EntityMetadata::actor_base();
        if actor == ActorType::CommandBlockMinecart {
            data.set_byte(ids::HAS_COMMAND_BLOCK, 1);
        }
        data.set_int(ids::STRUCTURAL_INTEGRITY, damage::INTEGRITY);
        data.set_int(ids::HURT, 0);
        data.set_int(ids::HURT_DIR, 1);
        match self {
            Self::Boat => {
                data.set_float(ids::ROW_TIME_LEFT, 0.0);
                data.set_float(ids::ROW_TIME_RIGHT, 0.0);
            }
            Self::Minecart => {
                // The block it shows: none, which is air.
                let air = BlockRegistry::vanilla()
                    .network_hash(*crate::world::chunk::blocks::AIR)
                    .expect("air has a network hash");
                data.set_int(ids::DISPLAY_TILE_RUNTIME_ID, air as i32);
                data.set_int(ids::DISPLAY_OFFSET, 6);
                data.set_byte(ids::CUSTOM_DISPLAY, 0);
            }
        }
        data
    }
}

/// The container type and size `actor`'s actor data names, when its class has
/// its own instead of its `minecraft:inventory`'s: the command block minecart
/// (BDS 1.26.51's summon), whose definition leaves both out.
pub(crate) fn container_data(actor: ActorType) -> Option<(i8, i32)> {
    (actor == ActorType::CommandBlockMinecart).then_some((16, 1))
}

/// A vehicle's state beyond what every actor has.
#[derive(Component, Debug, Clone)]
pub struct Vehicle {
    pub class: VehicleClass,
    /// The player whose client moves it ahead of the server: it is not sent
    /// the vehicle's movement, only corrections.
    pub pilot: Option<Entity>,
    pub(crate) wear: damage::Wear,
    pub(crate) helm: steer::Helm,
    /// Blocks it has fallen since it last stood on something.
    pub(crate) fallen: f64,
    /// Blocks a tick it is pulled down by once it loses its
    /// `minecraft:buoyant` (that component's `drag_down_on_buoyancy_removed`).
    pub(crate) drag_down: f64,
    /// Which [`WatchedBlocks`] it is in.
    inside: Vec<bool>,
    pub(crate) boarding: push::Boarding,
}

impl Vehicle {
    pub fn new(class: VehicleClass) -> Self {
        Self {
            class,
            pilot: None,
            wear: damage::Wear::default(),
            helm: steer::Helm::default(),
            fallen: 0.0,
            drag_down: 0.0,
            inside: Vec::new(),
            boarding: push::Boarding::default(),
        }
    }
}

/// The vehicles that move by themselves: what rides goes with its mount.
type Moving = (With<MobKind>, Without<Riding>);

/// System (exclusive, `PhysicsSet`, after the living bodies moved): move
/// every vehicle whose chunk is loaded, then let it push and be boarded.
pub fn tick_vehicles(
    world: &mut World,
    vehicles: &mut QueryState<(Entity, &Vehicle), Moving>,
    actors: &mut QueryState<push::ActorQuery, push::ActorFilter>,
    players: &mut QueryState<push::PlayerQuery, push::PlayerFilter>,
    mut due: Local<Vec<(Entity, VehicleClass)>>,
    mut moved: Local<Vec<Entity>>,
    mut nearby: Local<push::Nearby>,
) {
    let mut reports = world
        .get_resource_mut::<steer::SteerReports>()
        .map(|mut reports| std::mem::take(&mut *reports))
        .unwrap_or_default();
    due.extend(
        vehicles
            .iter(world)
            .map(|(entity, vehicle)| (entity, vehicle.class)),
    );
    if due.is_empty() {
        return;
    }
    let now = world.resource::<TickCounter>().current;
    nearby.collect(world, actors, players);
    for (vehicle, class) in due.drain(..) {
        if !way_is_loaded(world, vehicle, class) {
            continue;
        }
        damage::recover(world, vehicle);
        push::follow_riders(world, vehicle, now);
        match class {
            VehicleClass::Boat => boat::tick(world, vehicle, &mut reports, &nearby),
            VehicleClass::Minecart => cart::tick(world, vehicle, &nearby),
        }
        notice_blocks(world, vehicle);
        moved.push(vehicle);
    }
    // Once all have moved: two carts that meet push each other from where both are.
    for vehicle in moved.drain(..) {
        push::around(world, vehicle, &nearby, now);
    }
}

/// The farthest a vehicle is looked ahead for in a tick; with its box it
/// spans less than a chunk.
const LOOK_AHEAD: f64 = 8.0;

/// Whether the blocks are loaded that `vehicle` may touch this tick. Those
/// that are not are solid, and would take its speed for good, so a vehicle
/// that comes to them waits as it is until they are there. A boat that is
/// steered does not wait: its driver's reports are judged, and end there.
fn way_is_loaded(world: &World, vehicle: Entity, class: VehicleClass) -> bool {
    let (Some(feet), Some(aabb)) = (world.get::<Position>(vehicle), box_of(world, vehicle)) else {
        return false;
    };
    let loaded = |x: f64, z: f64| {
        let pos = glam::DVec3::new(x, feet.0.y, z).floor().as_ivec3();
        world.block_at(pos).is_some()
    };
    if class == VehicleClass::Boat && driver(world, vehicle).is_some() {
        return loaded(feet.0.x, feet.0.z);
    }
    let most = world
        .get::<RailMovement>(vehicle)
        .map_or(LOOK_AHEAD, |rails| rails.max_speed);
    let way = world
        .get::<Velocity>(vehicle)
        .map_or(glam::DVec3::ZERO, |velocity| velocity.0.with_y(0.0))
        .clamp_length_max(most);
    let swept = aabb.expand_towards(way);
    [swept.min.x, swept.max.x]
        .into_iter()
        .all(|x| loaded(x, swept.min.z) && loaded(x, swept.max.z))
}

/// The player that steers `vehicle`: the first on it, whatever its seat. A
/// player that boards takes the first seat from a mob (`riding::mount`).
pub(crate) fn driver(world: &World, vehicle: Entity) -> Option<Entity> {
    riders_of(world, vehicle).iter().copied().find(|rider| {
        world
            .get::<crate::entity::components::Player>(*rider)
            .is_some()
    })
}

/// The box of `vehicle`.
pub(crate) fn box_of(world: &World, vehicle: Entity) -> Option<Aabb> {
    let feet = world.get::<Position>(vehicle)?.0;
    let body = world.get::<PhysicsBody>(vehicle)?;
    Some(Aabb::from_feet(feet, body.width, body.height))
}

/// Fire `event` on `vehicle` if its filter passes; `source` names the
/// component. Returns whether it did.
pub(crate) fn fire_filtered(
    world: &mut World,
    vehicle: Entity,
    event: Option<&FilteredEvent>,
    source: &'static str,
) -> bool {
    let Some(event) = event else {
        return false;
    };
    let passes = event.filter.as_ref().is_none_or(|filter| {
        filter.evaluate(&MobFacts {
            world,
            entity: vehicle,
            other: None,
        })
    });
    if passes {
        fire_named(world, vehicle, &event.event, None, source);
    }
    passes
}

/// `minecraft:inside_block_notifier`: tell the vehicle which watched blocks
/// its box entered and left. It leaves one before it enters another, so that
/// passing from one to the next ends as the one it is in.
fn notice_blocks(world: &mut World, vehicle: Entity) {
    let Some(watched) = world.get::<WatchedBlocks>(vehicle).cloned() else {
        return;
    };
    let Some(aabb) = box_of(world, vehicle) else {
        return;
    };
    let (min, max) = (aabb.min.floor().as_ivec3(), aabb.max.floor().as_ivec3());
    let mut states = Vec::new();
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                states.extend(world.block_at(glam::IVec3::new(x, y, z)));
            }
        }
    }
    let now: Vec<bool> = watched
        .0
        .iter()
        .map(|block| states.iter().any(|state| block.states.contains(state)))
        .collect();
    let Some(mut state) = world.get_mut::<Vehicle>(vehicle) else {
        return;
    };
    if state.inside == now || (state.inside.is_empty() && !now.contains(&true)) {
        return;
    }
    let before = std::mem::replace(&mut state.inside, now.clone());
    let was = |index: usize| before.get(index).copied().unwrap_or(false);
    for (index, block) in watched.0.iter().enumerate() {
        if was(index) && !now[index] {
            fire_filtered(
                world,
                vehicle,
                block.exited.as_ref(),
                "inside_block_notifier",
            );
        }
    }
    for (index, block) in watched.0.iter().enumerate() {
        if !was(index) && now[index] {
            fire_filtered(
                world,
                vehicle,
                block.entered.as_ref(),
                "inside_block_notifier",
            );
        }
    }
}
