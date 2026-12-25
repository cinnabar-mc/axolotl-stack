//! Riding: actors sitting on mobs.
//!
//! A rider carries [`Riding`], naming its mount, and the mount [`Riders`], in
//! the order they mounted; the two follow each other whoever is changed or
//! despawned. [`Seated`] holds what a ride needs beyond that and outlives a
//! mount that vanished, until [`end_rides`] finishes the ride in the same
//! tick. Everything a seat says comes from the mount's `minecraft:rideable`
//! ([`RideableConfig`]).
//!
//! - [`mount`] and [`dismount`] start and end a ride: the only ways in and out.
//! - [`seats`]: riders follow their seat every tick, after the physics step.
//!   They have no physics, pushes or movement of their own.
//! - [`falls`]: a fall goes on through a ride.
//! - [`links`]: `SetActorLink`, `AddActor` and `AddPlayer` links.
//! - [`requests`]: what clients ask (use, sneak, leave) and the ride button.
//! - [`dash`]: the camels' leap ahead.
//! - [`shoulders`]: pets a player carries, who sits on it by its own
//!   `minecraft:rideable`.
//! - [`steer`]: the boost item. The goals a mount runs are `mob::ai::mount`.
//! - [`jockeys`]: riders a mob spawns with.
//! - [`persist`]: riders saved with their mount.
//! - [`place`]: where a rider stands afterwards.
//!
//! The server decides every position. A riding player's client reports where
//! it thinks its player is; that is not read (`server::game::movement`), only
//! its view, keys and item uses are. Why: decision 0086.

pub mod dash;
pub mod falls;
pub mod jockeys;
pub mod links;
pub mod persist;
pub mod place;
pub mod requests;
pub mod seats;
pub mod shoulders;
pub mod steer;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;

use falls::Falling;
pub use place::MountPlace;
pub use seats::{SeatData, seat_data, seat_riders};

use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{GameMode, PhysicsBody, Player, PlayerState, Position, Rotation};
use crate::entity::cushion;
use crate::entity::geometry::feet_position;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::{RideableConfig, SelfEvent};
use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::events::is_family;
use crate::entity::mob::state::Dead;
use crate::entity::player_life::authority::PlayerMotion;
use crate::entity::player_life::environment::land_fall;
use crate::entity::player_life::motion::PlayerMoves;
use crate::entity::player_life::sleep;
use crate::entity::solid;
use crate::server::game::nature::zones;
use crate::server::game::vibration::{GameEvent, by_actor};

/// Most seats a mob may have (vanilla's happy ghast has four).
pub const MAX_SEATS: usize = 16;
/// Most mounts below one rider. Vanilla stacks two; the limit keeps a walk
/// down a stack, and with it a ring, bounded.
const MAX_STACK: usize = 8;

/// What this actor rides.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
#[relationship(relationship_target = Riders)]
pub struct Riding(pub Entity);

/// The actors riding this one, in the order they mounted, but a player
/// before the mobs in a vehicle ([`steers_first`]).
#[derive(Component, Debug, Default)]
#[component(storage = "SparseSet")]
#[relationship_target(relationship = Riding)]
pub struct Riders(Vec<Entity>);

impl Riders {
    pub fn as_slice(&self) -> &[Entity] {
        &self.0
    }
}

/// A rider's side of its ride.
#[derive(Component, Debug, Clone)]
#[component(storage = "SparseSet")]
pub struct Seated {
    /// The mount's actor id on the wire.
    mount_id: i64,
    /// Where the mount was last seen, and the fall it was in.
    place: MountPlace,
    falling: Falling,
    /// Where a player was when plugins last heard of it.
    announced: DVec3,
    /// The rider mounted by itself ([`Boarding::Asked`]).
    asked: bool,
    /// The tick it mounted.
    since: u64,
    /// The feet of a player where it last stood on the ground.
    ground: Option<DVec3>,
    /// Viewers that were sent the link, and whether it named this rider the
    /// first one.
    told: Vec<Entity>,
    told_first: bool,
}

/// Why an actor may not ride another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Refusal {
    #[error("the actor cannot be ridden")]
    NotRideable,
    #[error("the mount's family types do not name the rider")]
    Family,
    #[error("the rider is too wide")]
    TooWide,
    #[error("every seat is taken")]
    Full,
    #[error("the rider or the mount is dead, gone or a spectator")]
    Unfit,
    #[error("the rider already carries the mount, or the stack is too high")]
    Stack,
    #[error("the lead of the rider is too short")]
    Leashed,
    #[error("a border block is between the rider and the mount")]
    WalledOff,
}

/// How far from a rider the ground it mounted on may be for it to be saved
/// there. Ours: farther, logging out over lava would be a free teleport.
const SAVED_GROUND_REACH: f64 = 64.0;

/// Who started a ride.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boarding {
    /// The rider itself (a player using the mount, a mob's goal).
    Asked,
    /// The server (`/ride`, a mount that pulls in who touches it).
    Placed,
    /// The rider belongs to the mount: it came with it (`addrider`) or sat on
    /// it when both were saved. The seats' `family_types` are not asked: the
    /// zombified piglin of a strider jockey has no family at all, as the event
    /// it spawns with adds none, and the strider's seat lists `zombie_pigman`.
    Belongs,
}

/// Why a ride ends; it decides where the rider goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    /// The rider asked to: beside the mount.
    Asked,
    /// Its mount died or is gone, or a command took it off: beside the mount.
    Unseated,
    /// Whoever ends the ride places the rider (a teleport, another mount).
    Moved,
    /// The rider died: it stays where it is.
    Died,
}

/// The mount of `actor`.
pub fn mount_of(world: &World, actor: Entity) -> Option<Entity> {
    world.get::<Riding>(actor).map(|riding| riding.0)
}

/// `feet` of `rider`, but not lower than those of what it rides. The seat of a
/// boat or minecart has its rider's feet inside the floor: what falls from there,
/// a body or an item, falls out of the world.
pub fn above_floor(world: &World, rider: Entity, mut feet: DVec3) -> DVec3 {
    let mount = mount_of(world, rider).and_then(|mount| feet_position(world, mount));
    if let Some(mount) = mount {
        feet.y = feet.y.max(mount.y);
    }
    feet
}

/// The riders of `actor`, in the order of their seats.
pub fn riders_of(world: &World, actor: Entity) -> &[Entity] {
    world.get::<Riders>(actor).map_or(&[], Riders::as_slice)
}

/// Width and height of an actor's box.
fn box_of(world: &World, actor: Entity) -> Option<(f64, f64)> {
    if world.get::<Player>(actor).is_some() {
        return Some((PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT));
    }
    let body = world.get::<PhysicsBody>(actor)?;
    Some((body.width, body.height))
}

fn place_of(world: &World, mount: Entity) -> Option<MountPlace> {
    let (width, height) = box_of(world, mount)?;
    let position = world.get::<Position>(mount)?.0;
    // A seat counts from the place clients are told of: a player's eyes, and what is
    // above the feet of a boat or a minecart (BDS 1.26.51, `technical/riders.json`).
    let (feet, seat_rise) = if world.get::<Player>(mount).is_some() {
        (position - DVec3::Y * PLAYER_EYE_HEIGHT, PLAYER_EYE_HEIGHT)
    } else {
        let body = world.get::<PhysicsBody>(mount);
        (position, body.map_or(0.0, |body| body.network_y_offset))
    };
    Some(MountPlace {
        feet,
        yaw: world.get::<Rotation>(mount)?.yaw,
        width,
        height,
        seat_rise,
        top: world
            .get::<RideableConfig>(mount)
            .is_some_and(|config| config.off_on_top),
    })
}

/// Whether `rider` may take a seat on `mount` now.
pub fn can_ride(world: &World, rider: Entity, mount: Entity) -> Result<(), Refusal> {
    may_board(world, rider, mount, Boarding::Asked)
}

/// [`can_ride`] for a rider that boards as `boarding` says.
fn may_board(
    world: &World,
    rider: Entity,
    mount: Entity,
    boarding: Boarding,
) -> Result<(), Refusal> {
    let config = world
        .get::<RideableConfig>(mount)
        .ok_or(Refusal::NotRideable)?;
    let (width, _) = box_of(world, rider).ok_or(Refusal::Unfit)?;
    if world.get::<Dead>(rider).is_some()
        || world.get::<Dead>(mount).is_some()
        || world.get::<GameMode>(rider) == Some(&GameMode::Spectator)
    {
        return Err(Refusal::Unfit);
    }
    if boarding != Boarding::Belongs
        && !config.families.is_empty()
        && !config.families.iter().any(|f| is_family(world, rider, f))
    {
        return Err(Refusal::Family);
    }
    if config.passenger_max_width.is_some_and(|max| width > max) {
        return Err(Refusal::TooWide);
    }
    if riders_of(world, mount).len() >= config.seat_count {
        return Err(Refusal::Full);
    }
    if boarding != Boarding::Belongs
        && world
            .get::<Position>(mount)
            .is_some_and(|at| crate::entity::mob::leash::holds_back(world, rider, at.0))
    {
        return Err(Refusal::Leashed);
    }
    // Else the seat would carry a player over the wall. Of a mob it is not asked.
    if boarding == Boarding::Asked
        && world.get::<Player>(rider).is_some()
        && let (Some(from), Some(to)) = (world.get::<Position>(rider), place_of(world, mount))
        && zones::walled_off(world, rider, from.0, to.feet)
    {
        return Err(Refusal::WalledOff);
    }
    let mut below = mount;
    for _ in 0..MAX_STACK {
        if below == rider {
            return Err(Refusal::Stack);
        }
        match mount_of(world, below) {
            Some(next) => below = next,
            None => return Ok(()),
        }
    }
    Err(Refusal::Stack)
}

/// Seat `rider` on `mount`, ending the ride it is on. A player stops what it
/// was doing (sleeping, flying, gliding, sneaking, ...). Viewers are told at
/// the end of the tick.
pub fn mount(
    world: &mut World,
    rider: Entity,
    mount: Entity,
    boarding: Boarding,
) -> Result<(), Refusal> {
    may_board(world, rider, mount, boarding)?;
    let place = place_of(world, mount).ok_or(Refusal::Unfit)?;
    let announced = world.get::<Position>(rider).ok_or(Refusal::Unfit)?.0;
    let ground = world
        .get::<PlayerMotion>(rider)
        .filter(|motion| motion.body.on_ground && mount_of(world, rider).is_none())
        .map(|_| announced - DVec3::Y * PLAYER_EYE_HEIGHT)
        .or_else(|| world.get::<Seated>(rider)?.ground);
    dismount(world, rider, Leave::Moved);
    if world.get::<Player>(rider).is_some() {
        sleep::wake(world, rider, sleep::WakeCause::Moved);
        sleep::stop_moving(world, rider);
        let mut player = world.entity_mut(rider);
        if let Some(mut state) = player.get_mut::<PlayerState>() {
            state.flying = false;
        }
        if let Some(mut moves) = player.get_mut::<PlayerMoves>() {
            *moves = PlayerMoves::default();
        }
        // On the mount, before the seat; a mob's fall lands with the seats.
        land_fall(world, rider);
    } else {
        // Its mount's record names a mob rider by this id.
        crate::entity::mob::persistence::unique_id(world, rider);
    }
    let mount_id = crate::entity::mob::ai::wire_actor_id(world, mount);
    let now = world
        .get_resource::<crate::ecs::TickCounter>()
        .map_or(0, |tick| tick.current);
    world.entity_mut(rider).insert((
        Riding(mount),
        Seated {
            mount_id,
            place,
            falling: Falling::default(),
            announced,
            asked: boarding == Boarding::Asked,
            since: now,
            ground,
            told: Vec::new(),
            told_first: true,
        },
    ));
    if steers_first(world, rider, mount) {
        world
            .entity_mut(mount)
            .insert_related::<Riding>(0, &[rider]);
    }
    seats::seat_riders_of(world, mount);
    seats::show_seats(world, mount);
    fire(world, mount, rider, |config| config.on_enter.clone());
    // Who is put there (a loaded or summoned rider) is not heard getting on.
    if boarding == Boarding::Asked {
        cushion::sound(world, mount, "mount");
        by_actor(world, rider, GameEvent::EntityMount);
    }
    Ok(())
}

/// Whether `rider` takes the first seat of `mount` from the mob on it: a
/// player that gets into a boat steers it, and clients let only the first
/// rider do that. Provisional: a mob in a boat before the player was not
/// tried on BDS.
fn steers_first(world: &World, rider: Entity, mount: Entity) -> bool {
    let is_player = |actor: Entity| world.get::<Player>(actor).is_some();
    world
        .get::<crate::entity::vehicle::Vehicle>(mount)
        .is_some()
        && is_player(rider)
        && riders_of(world, mount)
            .first()
            .is_some_and(|first| !is_player(*first))
}

/// End `rider`'s ride, if it is on one, and tell the viewers that know of it.
/// Returns whether it was riding.
pub fn dismount(world: &mut World, rider: Entity, leave: Leave) -> bool {
    let Some(seated) = world
        .get_entity_mut(rider)
        .ok()
        .and_then(|mut rider| rider.take::<Seated>())
    else {
        return false;
    };
    let mount = mount_of(world, rider).filter(|mount| world.get_entity(*mount).is_ok());
    let place = mount
        .and_then(|mount| place_of(world, mount))
        .unwrap_or(seated.place);
    world.entity_mut(rider).remove::<Riding>();
    links::send_unlinked(world, rider, &seated, leave == Leave::Asked);
    seats::show_seat(world, rider);
    // The server's copy of a player stayed where it mounted.
    if let Some(eye) = world.get::<Position>(rider).map(|position| position.0)
        && let Some(mut motion) = world.get_mut::<PlayerMotion>(rider)
    {
        motion.placed(eye);
    }
    if leave != Leave::Died {
        falls::go_on(world, rider, seated.falling);
    } else if world.get::<Player>(rider).is_none()
        && let Some(mut position) = world.get_mut::<Position>(rider)
    {
        // As `above_floor`: its body lies there, and its experience comes last.
        position.0.y = position.0.y.max(place.feet.y);
    }
    if let Some(mount) = mount {
        seats::seat_riders_of(world, mount);
        seats::show_seats(world, mount);
        fire(world, mount, rider, |config| config.on_exit.clone());
    }
    if matches!(leave, Leave::Asked | Leave::Unseated) {
        if let Some(mount) = mount {
            cushion::sound(world, mount, "dismount");
        }
        by_actor(world, rider, GameEvent::EntityDismount);
        stand_beside(world, rider, &place, seated.falling);
    }
    true
}

/// Every rider of `mount` gets off beside it. Returns whether it had one.
pub fn let_off(world: &mut World, mount: Entity) -> bool {
    let riders = riders_of(world, mount).to_vec();
    for rider in &riders {
        dismount(world, *rider, Leave::Unseated);
    }
    !riders.is_empty()
}

/// Put `rider` on its feet beside `place`, in the fall its mount was in.
fn stand_beside(world: &mut World, rider: Entity, place: &MountPlace, mut falling: Falling) {
    let Some((width, height)) = box_of(world, rider) else {
        return;
    };
    let crosses = zones::crosses_borders(world, rider);
    let spot = place::beside(&*world, place, width, height, crosses);
    falling.distance += (place.feet.y - spot.feet.y).max(0.0);
    if world.get::<Player>(rider).is_none() {
        if let Some(mut position) = world.get_mut::<Position>(rider) {
            position.0 = spot.feet;
        }
        falls::go_on(world, rider, falling);
        return;
    }
    use crate::server::game::item_use::{TeleportCause, teleport};
    let from = world.get::<Position>(rider).map(|position| position.0);
    teleport(world, rider, spot.feet, TeleportCause::Dismount);
    // After the teleport, which ends a fall.
    falls::go_on(world, rider, falling);
    let eye = spot.feet + DVec3::Y * PLAYER_EYE_HEIGHT;
    if spot.on_ground {
        land_fall(world, rider);
    } else if let Some(mut motion) = world.get_mut::<PlayerMotion>(rider) {
        // A teleported player's next input rests on the ground; this one
        // falls on. A player put somewhere stands there; this one does not,
        // or a held jump would throw it up and end the fall.
        let corrections = motion.corrections;
        *motion = PlayerMotion::spawned(eye);
        motion.placed(eye);
        motion.body.on_ground = false;
        motion.pushed(DVec3::Y * falling.speed);
        motion.corrections = corrections;
    }
    if let Some(from) = from {
        seats::announce(world, rider, from, eye);
    }
}

/// The eye position a riding `player` is saved at: beside its mount. One that
/// would get off onto the top of its mount, or stands on one, is saved on the ground
/// below, else where it last stood if that is within [`SAVED_GROUND_REACH`]: the mount
/// may be gone when it comes back.
pub fn saved_eye(world: &World, player: Entity) -> Option<DVec3> {
    let (width, height) = box_of(world, player)?;
    let eye = |feet: DVec3| feet + DVec3::Y * PLAYER_EYE_HEIGHT;
    let Some(mount) = mount_of(world, player) else {
        let feet = world.get::<Position>(player)?.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
        if !solid::carries(&solid::all(world), feet, width) {
            return None;
        }
        return place::ground_below(world, feet, width, height).map(eye);
    };
    let place = place_of(world, mount)?;
    let ground = place
        .top
        .then(|| {
            place::ground_below(world, place.feet, width, height).or_else(|| {
                let feet = world.get::<Position>(player)?.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
                world
                    .get::<Seated>(player)?
                    .ground
                    .filter(|ground| ground.distance(feet) <= SAVED_GROUND_REACH)
            })
        })
        .flatten();
    Some(eye(ground.unwrap_or_else(|| {
        let crosses = zones::crosses_borders(world, player);
        place::beside(world, &place, width, height, crosses).feet
    })))
}

/// Fire the event `pick` names on `mount`, with `rider` as `other`.
fn fire(
    world: &mut World,
    mount: Entity,
    rider: Entity,
    pick: impl Fn(&RideableConfig) -> Option<SelfEvent>,
) {
    let Some(event) = world.get::<RideableConfig>(mount).and_then(pick) else {
        return;
    };
    let Some(handle) = world
        .get::<MobKind>(mount)
        .and_then(|kind| kind.0.events.event(&event.0))
    else {
        tracing::warn!(event = %event.0, "rideable names an event the mob does not define");
        return;
    };
    if let Err(error) = crate::entity::mob::events::fire_event(world, mount, &handle, Some(rider)) {
        tracing::warn!(event = %event.0, %error, "rideable event failed");
    }
}

/// System (exclusive): end the rides whose rider died or began to spectate,
/// or whose mount died, stopped being rideable or is gone, whichever way.
pub fn end_rides(
    world: &mut World,
    rides: &mut QueryState<(Entity, Option<&Riding>), With<Seated>>,
    mut ending: Local<Vec<(Entity, Leave)>>,
) {
    ending.extend(rides.iter(world).filter_map(|(rider, riding)| {
        let Some(&Riding(mount)) = riding else {
            return Some((rider, Leave::Unseated));
        };
        if world.get::<Dead>(rider).is_some() {
            Some((rider, Leave::Died))
        } else if world.get::<GameMode>(rider) == Some(&GameMode::Spectator)
            || world.get::<Dead>(mount).is_some()
            || world.get::<RideableConfig>(mount).is_none()
        {
            Some((rider, Leave::Unseated))
        } else {
            None
        }
    }));
    for (rider, leave) in ending.drain(..) {
        dismount(world, rider, leave);
    }
}
