//! Pets on a player's shoulders: the parrots.
//!
//! Every player carries the `minecraft:rideable` of its definition, two seats
//! for tamed parrots (`player_life::PlayerRules`). A parrot takes one by its
//! own `behavior.find_mount`, or is pulled in when its owner walks into it
//! (`pull_in_entities`). While it is up there nothing but the void and `/kill`
//! hurts it.
//!
//! BDS 1.26.71 (`docs/research/flyers-bds-1.26.71.md`): it lets go when the
//! player has fallen more than [`SHAKEN_FALL`] blocks, has its eyes under water,
//! spectates or dies, however short it has sat, and stays where it sat. It holds
//! on through a jump, a hit, a walk through water, flying and gliding. As long
//! as its owner is in the world it sits on nobody else; without its owner,
//! anybody who walks into it carries it.
//!
//! The seats, who they are for and the pulling are the definition's. That it
//! gets off a player who goes to bed is Java Edition's rule.

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body::ActorDamageCause;

use super::{
    Boarding, Leave, Riders, Riding, can_ride, dismount, mount, mount_of, place_of, riders_of,
};
use crate::ecs::TickCounter;
use crate::entity::components::{GameMode, Player, Position};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::RideableConfig;
use crate::entity::mob::events::under_water_at;
use crate::entity::mob::leash::Leashed;
use crate::entity::mob::life::pets::{PetOwner, Sitting, is_tamed, owns};
use crate::entity::mob::state::Dead;
use crate::entity::player_life::environment::PlayerFall;
use crate::entity::player_life::sleep::Sleeping;
use crate::registry::collision::Aabb;

/// Blocks a player falls before its parrots let go: one that fell 1.5 blocks
/// kept them, one lost them between 1.15 and 1.59.
const SHAKEN_FALL: f64 = 1.5;
/// Ticks before a parrot that got off is pulled up again; as long as a boat
/// leaves a mob that got out alone (`entity::vehicle::push`).
const REBOARD_TICKS: u64 = 60;

/// The pet got off a shoulder at this tick.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct LeftShoulder(u64);

/// Whether the eyes of `player` are under water.
fn is_under(world: &World, player: Entity) -> bool {
    let eyes = world.get::<Position>(player).map(|position| position.0);
    eyes.and_then(|eyes| under_water_at(world, eyes)) == Some(true)
}

/// Whether nothing `player` does keeps a pet off its shoulders.
fn is_steady(world: &World, player: Entity) -> bool {
    !is_under(world, player)
        && world.get::<Sleeping>(player).is_none()
        && world.get::<GameMode>(player) != Some(&GameMode::Spectator)
        && world.get::<Dead>(player).is_none()
}

/// Whether `player` shakes its pets off this tick.
fn shakes(world: &World, player: Entity) -> bool {
    !is_steady(world, player)
        || world
            .get::<PlayerFall>(player)
            .is_some_and(|fall| fall.fall.distance > SHAKEN_FALL)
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

/// Whether `player` walked into `pet` and pulls it up.
fn pulls(world: &World, player: Entity, pet: Entity) -> bool {
    let whole = |actor| {
        let place = place_of(world, actor)?;
        Some(Aabb::from_feet(place.feet, place.width, place.height))
    };
    world
        .get::<RideableConfig>(player)
        .is_some_and(|config| config.pulls_in)
        && whole(player)
            .zip(whole(pet))
            .is_some_and(|(player, pet)| player.intersects(&pet))
        && riders_of(world, pet).is_empty()
        && is_steady(world, player)
        && can_ride(world, pet, player).is_ok()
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
/// players. Visits the players that carry something, the pets, and every player
/// for a pet whose owner is away.
pub fn tick_shoulders(
    world: &mut World,
    carriers: &mut QueryState<(Entity, &Riders), With<Player>>,
    players: &mut QueryState<Entity, With<Player>>,
    pets: &mut QueryState<Pet, OnFoot>,
    mut leaving: Local<Vec<(Entity, bool)>>,
    mut boarding: Local<Vec<(Entity, Entity)>>,
) {
    let now = world.resource::<TickCounter>().current;
    for (player, riders) in carriers.iter(world) {
        if shakes(world, player) {
            let under = is_under(world, player);
            leaving.extend(riders.as_slice().iter().map(|rider| (*rider, under)));
        }
    }
    for (pet, under) in leaving.drain(..) {
        // Under water it is put beside the player.
        let leave = if under { Leave::Unseated } else { Leave::Moved };
        if dismount(world, pet, leave) {
            world.entity_mut(pet).insert(LeftShoulder(now));
        }
    }
    let rested =
        |left: Option<&LeftShoulder>| left.is_none_or(|left| now >= left.0 + REBOARD_TICKS);
    for (pet, owner, _) in pets.iter(world).filter(|(_, _, left)| rested(*left)) {
        let by = match owner.online {
            Some(owner) => Some(owner).filter(|owner| pulls(world, *owner, pet)),
            None => players
                .iter(world)
                .find(|player| pulls(world, *player, pet)),
        };
        boarding.extend(by.map(|by| (pet, by)));
    }
    for (pet, owner) in boarding.drain(..) {
        // Another one may have taken the last seat in this tick.
        let _ = mount(world, pet, owner, Boarding::Placed);
    }
}
