//! Vehicles from their items and back: a minecart is set on a rail, a boat on
//! water or on the ground, by a player or by a dispenser.
//!
//! A minecart's item has its actor's name. A boat is one actor for every
//! wood, a boat with a chest another; its `VARIANT` says which wood. BDS
//! 1.26.51's recipes still name both by that number (`minecraft:boat:1` is
//! the spruce boat), up to 7, the bamboo raft, which their definitions test
//! for by number too.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_data::actor_identifiers::ActorType;
use unastar_data::item_identity;

use super::VehicleClass;
use super::cart::Track;
use crate::entity::components::Rotation;
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::events::fire_event;
use crate::entity::mob::persistence::mark_exchanged;
use crate::entity::mob::{MobKind, MobRegistry, SpawnCause, derive_entity, spawn_mob};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::{cell_liquid, collides_with_blocks};
use crate::registry::block::LiquidKind;
use crate::registry::collision::{Aabb, block_collision_boxes};

/// The old names BDS's recipes give every boat, with its variant as data:
/// one is an ingredient, the other a result.
const NUMBERED_BOATS: &str = "minecraft:boat";
const NUMBERED_CHEST_BOATS: &str = "minecraft:chest_boat";
/// The last variant they name.
const LAST_NUMBERED: i16 = 7;
/// The boats added since, by variant, without and with a chest. Provisional:
/// no capture numbers them.
const LATER_BOATS: [(i32, &str, &str); 3] = [
    (8, "minecraft:cherry_boat", "minecraft:cherry_chest_boat"),
    (
        9,
        "minecraft:pale_oak_boat",
        "minecraft:pale_oak_chest_boat",
    ),
    (10, "minecraft:poplar_boat", "minecraft:poplar_chest_boat"),
];

/// Every item of the boats of `actor`, by variant.
fn boats(actor: ActorType) -> impl Iterator<Item = (i32, &'static str)> {
    let chest = actor == ActorType::ChestBoat;
    (0..=LAST_NUMBERED)
        .filter_map(move |variant| {
            let item = if chest {
                item_identity::result_alias(NUMBERED_CHEST_BOATS, variant)
            } else {
                item_identity::input_alias(NUMBERED_BOATS, Some(variant))
            }?;
            Some((i32::from(variant), item.name))
        })
        .chain(
            LATER_BOATS.map(|(variant, boat, with_chest)| {
                (variant, if chest { with_chest } else { boat })
            }),
        )
}

/// The vehicle an item places: its actor and its variant.
fn vehicle_of(item: &str) -> Option<(ActorType, i32)> {
    for actor in [ActorType::Boat, ActorType::ChestBoat] {
        if let Some((variant, _)) = boats(actor).find(|(_, boat)| *boat == item) {
            return Some((actor, variant));
        }
    }
    ActorType::from_name(item)
        .filter(|actor| VehicleClass::of(*actor) == Some(VehicleClass::Minecart))
        .map(|actor| (actor, 0))
}

/// The item `vehicle` breaks into. A minecart with a command block leaves a
/// plain one (BDS 1.26.51,
/// `unastar-data/data/measured/technical/vehicle_sums.json`).
pub(super) fn item_of(world: &World, vehicle: Entity) -> Option<&'static str> {
    let actor = world.get::<MobKind>(vehicle)?.0.actor_type?;
    if VehicleClass::of(actor)? == VehicleClass::Minecart {
        let left = match actor {
            ActorType::CommandBlockMinecart => ActorType::Minecart,
            other => other,
        };
        return Some(left.name());
    }
    let variant = world
        .get::<EntityMetadata>(vehicle)
        .and_then(|data| appearance_id(data, ids::VARIANT))
        .unwrap_or(0);
    boats(actor)
        .find(|(number, _)| *number == variant)
        .map(|(_, boat)| boat)
}

/// Whether `item` places a vehicle this server runs.
pub(crate) fn places(world: &World, item: &str) -> bool {
    vehicle_of(item).is_some_and(|(actor, _)| {
        world
            .get_resource::<MobRegistry>()
            .is_some_and(|registry| registry.get(actor.name()).is_some())
    })
}

/// Set the vehicle of `item` down at `feet`.
fn spawn(world: &mut World, item: &str, feet: DVec3, yaw: f32) -> Option<Entity> {
    let (actor, variant) = vehicle_of(item)?;
    let vehicle = match spawn_mob(world, actor.name(), feet, yaw, SpawnCause::Event) {
        Ok(vehicle) => vehicle,
        Err(error) => {
            tracing::warn!(item, %error, "a vehicle could not be placed");
            return None;
        }
    };
    // The variant is there before the spawn event, which picks the seats of
    // a raft by it.
    if let Some(mut data) = world.get_mut::<EntityMetadata>(vehicle) {
        data.set_int(ids::VARIANT, variant);
    }
    let kind = world.get::<MobKind>(vehicle)?.0.clone();
    if let Some(event) = &kind.lifecycle.spawned
        && let Err(error) = fire_event(world, vehicle, event, None)
    {
        tracing::warn!(item, %error, "a placed vehicle's spawn event failed");
        world.despawn(vehicle);
        return None;
    }
    apply_pending_definitions(world);
    derive_entity(world, vehicle);
    // It is saved in the same tick as whoever gave the item for it.
    mark_exchanged(world, vehicle);
    Some(vehicle)
}

/// A player uses `item` on the block `clicked`, on the side `side` leads to.
/// Returns whether a vehicle was set down.
pub(crate) fn use_on_block(
    world: &mut World,
    player: Entity,
    item: &str,
    clicked: IVec3,
    side: IVec3,
) -> bool {
    let Some((actor, _)) = vehicle_of(item) else {
        return false;
    };
    if VehicleClass::of(actor) == Some(VehicleClass::Minecart) {
        return on_rail(world, item, clicked);
    }
    // A boat lies along the player's view.
    let yaw = world
        .get::<Rotation>(player)
        .map_or(0.0, |rotation| (rotation.yaw + 90.0).rem_euclid(360.0));
    let floor = if water_at(world, clicked) {
        // On the surface, however deep the click went.
        let level = f64::from(clicked.y) + 1.0;
        clicked.as_dvec3().with_y(level)
    } else if side == IVec3::Y {
        (clicked + IVec3::Y).as_dvec3()
    } else {
        return false;
    };
    afloat(world, item, floor + DVec3::new(0.5, 0.0, 0.5), yaw)
}

/// A dispenser at `front - step` fires `item` into the block `front`.
/// Returns whether a vehicle was set down.
pub(crate) fn dispense(world: &mut World, item: &str, front: IVec3, step: IVec3) -> bool {
    let Some((actor, _)) = vehicle_of(item) else {
        return false;
    };
    if VehicleClass::of(actor) == Some(VehicleClass::Minecart) {
        return on_rail(world, item, front) || on_rail(world, item, front - IVec3::Y);
    }
    let level = if water_at(world, front) {
        front.y + 1
    } else if water_at(world, front - IVec3::Y) {
        front.y
    } else {
        return false;
    };
    let yaw = (step.as_dvec3().z.atan2(step.as_dvec3().x)).to_degrees() as f32;
    let feet = front.as_dvec3().with_y(f64::from(level)) + DVec3::new(0.5, 0.0, 0.5);
    afloat(world, item, feet, yaw.rem_euclid(360.0))
}

fn water_at(world: &World, pos: IVec3) -> bool {
    cell_liquid(world, pos).is_some_and(|liquid| liquid.kind == LiquidKind::Water)
}

fn on_rail(world: &mut World, item: &str, pos: IVec3) -> bool {
    let Some(track) = Track::at(&*world, pos) else {
        return false;
    };
    let feet = track.point(pos.as_dvec3() + DVec3::new(0.5, 0.0, 0.5));
    spawn(world, item, feet, 0.0).is_some()
}

/// Set a boat down at `feet`, moved off the blocks beside it: a boat is wider
/// than a block, and would go nowhere near a wall otherwise. Provisional.
fn afloat(world: &mut World, item: &str, feet: DVec3, yaw: f32) -> bool {
    let Some((width, height)) = size(world, item) else {
        return false;
    };
    let aside = (width - 1.0).max(0.0) / 2.0;
    let sides = [0.0, aside, -aside];
    let free = sides
        .into_iter()
        .flat_map(|x| sides.map(|z| feet + DVec3::new(x, 0.0, z)))
        .find(|feet| {
            let aabb = Aabb::from_feet(*feet, width, height);
            !collides_with_blocks(&*world, aabb.inflate(DVec3::splat(-1.0e-6)))
        });
    free.is_some_and(|feet| spawn(world, item, feet, yaw).is_some())
}

/// How deep a summoned boat may be in the ground and is only lifted out; one
/// deeper is moved aside as well. BDS's was not moved at 0.075 and was at 0.275.
const LIFTED: f64 = 0.1;

/// Where `/summon` at `asked` puts the feet of `identifier`: BDS 1.26.51 takes
/// a boat's place for the one clients are sent, above its feet, and pushes it
/// out of the ground it is in then, up and off the blocks beside it
/// (`unastar-data/data/measured/technical/boat_spots.json`).
pub(crate) fn summoned_at(world: &World, identifier: &str, asked: DVec3) -> DVec3 {
    let class = ActorType::from_name(identifier).and_then(VehicleClass::of);
    let (Some(VehicleClass::Boat), Some((width, height))) =
        (class, authored_box(world, identifier))
    else {
        return asked;
    };
    let rise = VehicleClass::Boat.network_y_offset();
    let sunk = asked - DVec3::Y * rise;
    let body = |feet: DVec3| Aabb::from_feet(feet, width, height).inflate(DVec3::splat(-1.0e-6));
    // The ground it stands on is no higher than the place asked for.
    let Some(ground) = highest_top(world, body(sunk), asked.y + 1.0e-6) else {
        return sunk;
    };
    let free = |feet: DVec3| !collides_with_blocks(world, body(feet));
    let deep = ground - sunk.y > LIFTED;
    let lifted = sunk.with_y(ground);
    // Over the middle of a block it reaches into those on both sides: it goes to
    // the far side, or to the near one.
    let aside = width / 2.0;
    let sides = |at: f64| {
        let over = (1.0 - aside + 1.0e-9..aside - 1.0e-9).contains(&(at - at.floor()));
        if deep && over {
            [at.floor() + aside, at.floor() + 1.0 - aside]
        } else {
            [at, at]
        }
    };
    // East before west; on z the nearer one first.
    let xs = sides(lifted.x);
    let mut zs = sides(lifted.z);
    if lifted.z - lifted.z.floor() < 0.5 {
        zs.reverse();
    }
    // Provisional: the other side on z, and staying where it was asked for when no
    // side is free. BDS was measured beside walls in the east and west alone.
    zs.into_iter()
        .flat_map(|z| xs.map(|x| lifted.with_x(x).with_z(z)))
        .find(|feet| free(*feet))
        .unwrap_or(asked)
}

/// The highest top, up to `most`, of the blocks `area` is in.
fn highest_top(world: &World, area: Aabb, most: f64) -> Option<f64> {
    let (min, max) = (area.min.floor().as_ivec3(), area.max.floor().as_ivec3());
    let cells = (min.x..=max.x).flat_map(|x| {
        (min.y..=max.y).flat_map(move |y| (min.z..=max.z).map(move |z| IVec3::new(x, y, z)))
    });
    let mut boxes = Vec::new();
    let mut highest: Option<f64> = None;
    for cell in cells {
        let Some(state) = world.block_at(cell) else {
            continue;
        };
        boxes.clear();
        block_collision_boxes(state, &mut boxes);
        for shape in &boxes {
            let at = cell.as_dvec3();
            let top = at.y + shape.max.y;
            if top <= most && area.intersects(&Aabb::new(at + shape.min, at + shape.max)) {
                highest = Some(highest.map_or(top, |other| other.max(top)));
            }
        }
    }
    highest
}

/// The collision box of the vehicle `item` places.
fn size(world: &World, item: &str) -> Option<(f64, f64)> {
    let (actor, _) = vehicle_of(item)?;
    authored_box(world, actor.name())
}

/// Width and height of the box the definition of `identifier` gives it, for
/// an actor that is not there yet.
pub(crate) fn authored_box(world: &World, identifier: &str) -> Option<(f64, f64)> {
    let archetype = world
        .get_resource::<MobRegistry>()?
        .get(identifier)?
        .clone();
    let side = |name: &str| {
        archetype
            .source
            .components
            .get("minecraft:collision_box")?
            .get(name)?
            .as_f64()
    };
    Some((side("width")?, side("height")?))
}
