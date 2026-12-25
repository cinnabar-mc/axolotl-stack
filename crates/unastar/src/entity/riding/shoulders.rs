//! Pets on a player's shoulders: the parrots.
//!
//! Every player carries the `minecraft:rideable` of its definition, two seats
//! for tamed parrots (`player_life::PlayerRules`). A parrot takes one by its
//! own `behavior.find_mount`, or is pulled in when its owner walks into it
//! (`pull_in_entities`). It gets off when its owner falls more than
//! [`SHAKEN_FALL`] blocks (so also at the end of a jump), gets into water,
//! flies, glides, lies down in a bed, spectates or is hurt, and stands beside
//! its owner then. While it is up there nothing but the void and `/kill` hurts
//! it.
//!
//! The seats, who they are for and the pulling are the definition's. That
//! nothing hurts a carried parrot is the Minecraft Wiki's for both editions.
//! What makes it get off is Java Edition's list: no source tells Bedrock's, and
//! no capture shows a parrot on a player. That only the owner carries a pet is
//! provisional too.

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body::ActorDamageCause;

use super::{
    Boarding, Leave, Riders, Riding, Seated, can_ride, dismount, mount, mount_of, place_of,
    riders_of,
};
use crate::ecs::TickCounter;
use crate::entity::components::{GameMode, Player, PlayerState};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::RideableConfig;
use crate::entity::mob::leash::Leashed;
use crate::entity::mob::life::pets::{PetOwner, Sitting, is_tamed, owns};
use crate::entity::mob::state::{Dead, LastHurt};
use crate::entity::player_life::environment::PlayerFall;
use crate::entity::player_life::motion::InWater;
use crate::entity::player_life::sleep::Sleeping;
use crate::registry::collision::Aabb;

/// Blocks a player falls before its parrots let go.
const SHAKEN_FALL: f64 = 0.5;
/// Ticks a parrot holds on whatever its owner does. Java Edition's.
const SETTLING_TICKS: u64 = 20;
/// Ticks before a parrot that got off is pulled up again; as long as a boat
/// leaves a mob that got out alone (`entity::vehicle::push`).
const REBOARD_TICKS: u64 = 60;

/// The pet got off a shoulder at this tick.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct LeftShoulder(u64);

/// Whether nothing `player` does keeps a pet off its shoulders.
fn is_steady(world: &World, player: Entity) -> bool {
    let moves = world.get::<PlayerState>(player).copied();
    !moves.is_some_and(|state| state.flying || state.gliding || state.swimming)
        && !world.get::<InWater>(player).is_some_and(|water| water.0)
        && world.get::<Sleeping>(player).is_none()
        && world.get::<GameMode>(player) != Some(&GameMode::Spectator)
        && world.get::<Dead>(player).is_none()
}

/// Whether `player` shakes its pets off this tick.
fn shakes(world: &World, player: Entity, now: u64) -> bool {
    !is_steady(world, player)
        || world
            .get::<PlayerFall>(player)
            .is_some_and(|fall| fall.fall.distance > SHAKEN_FALL)
        || world
            .get::<LastHurt>(player)
            .is_some_and(|hurt| now.saturating_sub(hurt.tick) <= 1)
}

/// Whether `mob` may want to sit on `player`: a pet only on its owner.
pub fn invites(world: &World, player: Entity, mob: Entity) -> bool {
    is_steady(world, player) && (!is_tamed(world, mob) || owns(world, player, mob))
}

/// Whether `mob` sits on a player and `cause` cannot hurt it there.
pub fn keeps_from_harm(world: &World, mob: Entity, cause: ActorDamageCause) -> bool {
    mount_of(world, mob).is_some_and(|mount| world.get::<Player>(mount).is_some())
        && !matches!(cause, ActorDamageCause::Void | ActorDamageCause::Override)
}

/// Whether `owner` walked into `pet` and pulls it up.
fn pulls(world: &World, owner: Entity, pet: Entity) -> bool {
    let whole = |actor| {
        let place = place_of(world, actor)?;
        Some(Aabb::from_feet(place.feet, place.width, place.height))
    };
    world
        .get::<RideableConfig>(owner)
        .is_some_and(|config| config.pulls_in)
        && whole(owner)
            .zip(whole(pet))
            .is_some_and(|(owner, pet)| owner.intersects(&pet))
        && riders_of(world, pet).is_empty()
        && is_steady(world, owner)
        && can_ride(world, pet, owner).is_ok()
}

/// A pet that stands about, and when it last got off a shoulder.
type Pet = (Entity, &'static PetOwner, Option<&'static LeftShoulder>);
type OnFoot = (
    With<MobKind>,
    Without<Riding>,
    Without<Sitting>,
    Without<Leashed>,
    Without<Dead>,
);

/// System (exclusive, before the rides of the dead end): parrots get off and on
/// their owners. Visits the players that carry something, and the pets.
pub fn tick_shoulders(
    world: &mut World,
    carriers: &mut QueryState<(Entity, &Riders), With<Player>>,
    pets: &mut QueryState<Pet, OnFoot>,
    mut leaving: Local<Vec<Entity>>,
    mut boarding: Local<Vec<(Entity, Entity)>>,
) {
    let now = world.resource::<TickCounter>().current;
    for (player, riders) in carriers.iter(world) {
        if shakes(world, player, now) {
            let settled = |rider: &Entity| {
                let seated = world.get::<Seated>(*rider);
                seated.is_some_and(|seated| now >= seated.since + SETTLING_TICKS)
            };
            leaving.extend(riders.as_slice().iter().copied().filter(settled));
        }
    }
    for pet in leaving.drain(..) {
        if dismount(world, pet, Leave::Unseated) {
            world.entity_mut(pet).insert(LeftShoulder(now));
        }
    }
    boarding.extend(pets.iter(world).filter_map(|(pet, owner, left)| {
        let owner = owner.online?;
        let rested = left.is_none_or(|left| now >= left.0 + REBOARD_TICKS);
        (rested && pulls(world, owner, pet)).then_some((pet, owner))
    }));
    for (pet, owner) in boarding.drain(..) {
        // Another one may have taken the last seat in this tick.
        let _ = mount(world, pet, owner, Boarding::Placed);
    }
}
