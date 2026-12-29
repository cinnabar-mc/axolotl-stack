//! Components of mobs that carry riders or look for something to ride: the
//! seats (`minecraft:rideable`), the riders a mob spawns with
//! (`minecraft:addrider`), the goals a mount runs and the item a player
//! steers it with. The engine is `entity::riding`, the goals `mob::ai::mount`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body::{self, DismountMode, RideableSeat, Vec3};
use unastar_rules::molang::Expr;

use super::common::{
    ItemMatcher, ItemNameError, MolangError, SelfEvent, insert, insert_infallible, molang,
};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::persistence::Restoring;
use crate::entity::mob::{ActorReference, constants};

/// Why a riding component cannot be compiled.
#[derive(Debug, Error)]
pub enum RidingError {
    #[error(transparent)]
    Item(#[from] ItemNameError),
    #[error(transparent)]
    Turn(#[from] MolangError),
    #[error("a rideable has {0} seats")]
    SeatCount(i32),
}

impl ComponentError for RidingError {}

/// One seat of a [`RideableConfig`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seat {
    /// From the mount's feet, before its yaw: x to its left, z ahead.
    pub position: DVec3,
    /// How far the rider may turn from the mount's yaw, in degrees; `None`
    /// lets it turn freely.
    pub lock_degrees: Option<f32>,
    /// The seat counts only while this many actors ride ...
    pub min_riders: usize,
    /// ... and at most this many.
    pub max_riders: usize,
    /// How its rider is turned from the mount's yaw: an index into
    /// [`RideableConfig::turns`]; `None` leaves it as it is.
    pub turn: Option<usize>,
}

/// Where riders get off (`dismount_mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GetOff {
    /// Beside the mount (`default`).
    #[default]
    Beside,
    /// On the middle of its top (`on_top_center`: the happy ghast, the cushion).
    OnTop,
    /// On the block next to it the rider looks to (`look_direction`: the strider).
    WhereLooking,
}

/// `minecraft:rideable`.
#[derive(Component, Debug, Clone, PartialEq, Default)]
pub struct RideableConfig {
    pub seats: Arc<[Seat]>,
    /// `rotate_rider_by` of the seats that turn their rider, in degrees,
    /// asked about the rider (a boat turns people and not animals).
    pub turns: Arc<[Arc<Expr>]>,
    /// How many actors can ride at once.
    pub seat_count: usize,
    /// Families that may ride; empty lets every actor (the boat authors none).
    pub families: Arc<[Arc<str>]>,
    pub crouching_skip_interact: bool,
    /// Mobs that touch the mount get into a free seat.
    pub pulls_in: bool,
    /// Widest rider; `None` without a limit.
    pub passenger_max_width: Option<f64>,
    pub interact_text: Arc<str>,
    pub on_enter: Option<SelfEvent>,
    pub on_exit: Option<SelfEvent>,
    pub get_off: GetOff,
}

impl RideableConfig {
    /// The seat of rider `index` (by the order they mounted) of `riders`: the
    /// seats that count with that many riders are filled in authored order.
    pub fn seat(&self, index: usize, riders: usize) -> Option<&Seat> {
        self.seats
            .iter()
            .filter(|seat| (seat.min_riders..=seat.max_riders).contains(&riders))
            .nth(index)
    }
}

/// Riders to spawn on the mob ([`crate::entity::riding::jockeys`]), from
/// `minecraft:addrider`. A mob restored from storage gets none: its riders
/// were saved with it.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct RidersDue(pub Arc<[ActorReference]>);

/// `minecraft:behavior.mount_pathing`: the mount takes its rider to the
/// rider's target.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MountPathingGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    pub target_distance: f32,
    pub track_target: bool,
}

/// `minecraft:behavior.find_mount`: walk to a mob to ride and mount it.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct FindMountGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub within_radius: f32,
    /// Blocks between the boxes at which it mounts; `None` for the mob's
    /// attack distance.
    pub mount_distance: Option<f32>,
    pub start_delay: u32,
    pub target_needed: bool,
    /// The way there leads through no water.
    pub avoid_water: bool,
    /// Searches without a mount before it gives up; `None` never does.
    pub max_failed_attempts: Option<u32>,
}

/// `minecraft:behavior.controlled_by_player`: a rider holding a
/// [`SteeringItems`] item steers the mount with its view.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct PlayerSteeredGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Share of the angle to the rider's yaw the mount turns each tick ...
    pub turn_share: f32,
    /// ... and the most degrees it turns.
    pub turn_limit: f32,
    pub speed_multiplier: f32,
}

/// `minecraft:item_controllable`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SteeringItems(pub Arc<[ItemMatcher]>);

/// One `minecraft:boostable` item.
#[derive(Debug, Clone, PartialEq)]
pub struct BoostItem {
    pub item: ItemMatcher,
    /// Durability one boost costs.
    pub damage: i32,
    /// What the item becomes when that breaks it.
    pub replace: Option<ItemMatcher>,
}

/// `minecraft:boostable`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct BoostConfig {
    pub items: Arc<[BoostItem]>,
    pub ticks: u64,
    pub speed_multiplier: f32,
}

/// An item a riding component names; vanilla still writes `carrotOnAStick`
/// ([`constants::LEGACY_ITEM_NAMES`]).
fn item(name: &str) -> Result<ItemMatcher, ItemNameError> {
    let mut matcher = ItemMatcher::parse(name)?;
    if let Some((_, modern)) = constants::LEGACY_ITEM_NAMES
        .iter()
        .find(|(legacy, _)| legacy.eq_ignore_ascii_case(&matcher.identifier))
    {
        matcher.identifier = Arc::from(*modern);
    }
    Ok(matcher)
}

fn event(name: &str) -> Option<SelfEvent> {
    (!name.is_empty()).then(|| SelfEvent(Arc::from(name)))
}

fn compile_seat(
    seat: &RideableSeat,
    seat_count: usize,
    turns: &mut Vec<Arc<Expr>>,
) -> Result<Seat, RidingError> {
    let turn = molang(&seat.rotate_rider_by)?
        .filter(|turn| !matches!(**turn, Expr::Num(degrees) if degrees == 0.0))
        .map(|turn| {
            turns.push(turn);
            turns.len() - 1
        });
    let position = match &seat.position {
        Vec3::Array(position) => DVec3::from_array(position.map(f64::from)),
        Vec3::Vec3Object(v) => DVec3::new(f64::from(v.x), f64::from(v.y), f64::from(v.z)),
    };
    let count = |value: i32| usize::try_from(value).unwrap_or(0);
    Ok(Seat {
        position,
        // 181 is the published "no limit".
        lock_degrees: (seat.lock_rider_rotation < 181.0).then_some(seat.lock_rider_rotation),
        min_riders: count(seat.min_rider_count),
        // 0 is no limit either: the player's first shoulder has it, and would
        // never be sat on if it counted.
        max_riders: seat
            .max_rider_count
            .filter(|most| *most > 0)
            .map_or(seat_count, count),
        turn,
    })
}

/// Compile a mob's or the player's seats.
pub(crate) fn compile_rideable(b: body::Rideable) -> Result<RideableConfig, RidingError> {
    let get_off = match b.dismount_mode {
        DismountMode::Default => GetOff::Beside,
        DismountMode::OnTopCenter => GetOff::OnTop,
        DismountMode::LookDirection => GetOff::WhereLooking,
    };
    let seat_count = usize::try_from(b.seat_count)
        .ok()
        .filter(|count| *count <= crate::entity::riding::MAX_SEATS)
        .ok_or(RidingError::SeatCount(b.seat_count))?;
    let mut turns = Vec::new();
    let seats = b
        .seats
        .iter()
        .map(|seat| compile_seat(seat, seat_count, &mut turns))
        .collect::<Result<_, _>>()?;
    Ok(RideableConfig {
        seats,
        turns: turns.into(),
        pulls_in: b.pulls_in_entities.unwrap_or(b.pull_in_entities),
        seat_count,
        families: b.family_types.iter().map(|f| Arc::from(&**f)).collect(),
        crouching_skip_interact: b.crouching_skip_interact,
        passenger_max_width: (b.passenger_max_width > 0.0)
            .then(|| f64::from(b.passenger_max_width)),
        interact_text: Arc::from(b.interact_text.as_str()),
        on_enter: event(&b.on_rider_enter_event),
        on_exit: event(&b.on_rider_exit_event),
        get_off,
    })
}

/// The riders an `addrider` lists; the ravager's older form names one.
fn compile_riders(b: body::Addrider) -> RidersDue {
    let named = b.entity_type.map(|identifier| (identifier, b.spawn_event));
    RidersDue(
        b.riders
            .into_iter()
            .map(|rider| (rider.entity_type, Some(rider.spawn_event)))
            .chain(named)
            .map(|(identifier, event)| ActorReference {
                identifier: Arc::from(identifier),
                event: event.filter(|name| !name.is_empty()).map(Arc::from),
            })
            .collect(),
    )
}

fn compile_find_mount(b: body::BehaviorFindMount) -> FindMountGoal {
    FindMountGoal {
        priority: b.priority,
        controls: super::hostile::controls(&b.control_flags, GoalControls::MOVE),
        within_radius: b.within_radius,
        mount_distance: (b.mount_distance >= 0.0).then_some(b.mount_distance),
        start_delay: u32::try_from(b.start_delay).unwrap_or(0),
        target_needed: b.target_needed,
        avoid_water: b.avoid_water,
        max_failed_attempts: u32::try_from(b.max_failed_attempts)
            .ok()
            .filter(|attempts| *attempts > 0),
    }
}

fn compile_boost(b: body::Boostable) -> Result<BoostConfig, RidingError> {
    Ok(BoostConfig {
        items: b
            .boost_items
            .iter()
            .map(|boost| {
                Ok(BoostItem {
                    item: item(&boost.item)?,
                    damage: boost.damage,
                    replace: boost.replace_item.as_deref().map(item).transpose()?,
                })
            })
            .collect::<Result<_, ItemNameError>>()?,
        ticks: (b.duration.max(0.0) * constants::TICKS_PER_SECOND) as u64,
        speed_multiplier: b.speed_multiplier,
    })
}

/// Register the riding component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile_rideable)?;
    builder.register(
        |b: body::Addrider| Ok(compile_riders(b)),
        |riders: &RidersDue, entity| {
            if !entity.contains::<Restoring>() {
                entity.insert(riders.clone());
            }
        },
        |entity| {
            entity.remove::<RidersDue>();
        },
    )?;
    insert_infallible(builder, |b: body::BehaviorMountPathing| MountPathingGoal {
        priority: b.priority,
        controls: super::hostile::controls(&b.control_flags, GoalControls::MOVE),
        speed_multiplier: b.speed_multiplier,
        target_distance: b.target_dist,
        track_target: b.track_target,
    })?;
    insert_infallible(builder, compile_find_mount)?;
    insert_infallible(builder, |b: body::BehaviorControlledByPlayer| {
        PlayerSteeredGoal {
            priority: b.priority,
            controls: super::hostile::controls(
                &b.control_flags,
                GoalControls::MOVE | GoalControls::LOOK,
            ),
            turn_share: b.fractional_rotation.clamp(0.0, 1.0),
            turn_limit: b.fractional_rotation_limit.max(0.0),
            speed_multiplier: b.mount_speed_multiplier,
        }
    })?;
    insert(builder, |b: body::ItemControllable| {
        b.control_items
            .iter()
            .map(|name| item(name))
            .collect::<Result<_, ItemNameError>>()
            .map(SteeringItems)
            .map_err(RidingError::from)
    })?;
    insert(builder, compile_boost)
}
