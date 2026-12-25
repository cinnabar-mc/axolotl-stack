//! Hits on vehicles. A vehicle has no health: a hit takes [`PER_DAMAGE`] of
//! its structural integrity a point, it regains one a tick, and at zero it
//! breaks into its item and what it holds. A creative player breaks it at
//! once and gets no item.
//!
//! The integrity at rest (40), the hurt time (0) and the hurt direction (1)
//! are those of BDS 1.26.51's summons; how a hit changes them follows public
//! descriptions of both editions.

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_data::actor_components::body::ActorDamageCause as Cause;

use super::Vehicle;
use super::place::item_of;
use crate::entity::components::{GameMode, Position};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::Hit;
use crate::entity::mob::components::common::SelfEvent;
use crate::entity::mob::events::fire_named;
use crate::entity::mob::gear::inventory::drop_inventory;
use crate::entity::mob::leash;
use crate::entity::riding;
use crate::entity::spawn_item_drop;
use crate::server::game::world_stack;
use crate::world::rules::GameRules;

/// The integrity of a whole vehicle.
pub const INTEGRITY: i32 = 40;
/// Integrity one point of damage takes. Provisional.
const PER_DAMAGE: f32 = 10.0;
/// Ticks a hit rocks the vehicle. Provisional.
const HURT_TICKS: i32 = 10;
/// The event a TNT minecart's definition has for going off at once. No
/// vanilla component fires it, so the built-in class must.
const INSTANT_PRIME: &str = "minecraft:on_instant_prime";

/// The wear a vehicle shows in its actor data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wear {
    integrity: i32,
    hurt: i32,
    direction: i32,
}

impl Default for Wear {
    fn default() -> Self {
        Self {
            integrity: INTEGRITY,
            hurt: 0,
            direction: 1,
        }
    }
}

fn show(world: &mut World, vehicle: Entity, wear: Wear) {
    if let Some(mut state) = world.get_mut::<Vehicle>(vehicle) {
        state.wear = wear;
    }
    if let Some(mut data) = world.get_mut::<EntityMetadata>(vehicle) {
        data.set_int(ids::STRUCTURAL_INTEGRITY, wear.integrity);
        data.set_int(ids::HURT, wear.hurt);
        data.set_int(ids::HURT_DIR, wear.direction);
    }
}

/// One tick of recovery.
pub(super) fn recover(world: &mut World, vehicle: Entity) {
    let Some(wear) = world.get::<Vehicle>(vehicle).map(|state| state.wear) else {
        return;
    };
    let next = Wear {
        integrity: (wear.integrity + 1).min(INTEGRITY),
        hurt: (wear.hurt - 1).max(0),
        ..wear
    };
    if next != wear {
        show(world, vehicle, next);
    }
}

/// Fire and explosions, which set a TNT minecart off.
fn ignites(cause: Cause) -> bool {
    matches!(
        cause,
        Cause::Fire
            | Cause::FireTick
            | Cause::Lava
            | Cause::BlockExplosion
            | Cause::EntityExplosion
            | Cause::Fireworks
            | Cause::Lightning
    )
}

/// `hit` strikes `vehicle`.
pub(crate) fn hurt(world: &mut World, vehicle: Entity, hit: &Hit) {
    let Some(wear) = world.get::<Vehicle>(vehicle).map(|state| state.wear) else {
        return;
    };
    // Nothing takes no damage; not a number compares with nothing.
    if hit.damage.is_nan() || hit.damage <= 0.0 {
        return;
    }
    if ignites(hit.cause) && prime(world, vehicle) {
        return;
    }
    let creative = hit.by_player
        && hit
            .attacker
            .and_then(|player| world.get::<GameMode>(player))
            == Some(&GameMode::Creative);
    // A cast from a float saturates, so a huge hit cannot wrap around.
    let integrity = wear
        .integrity
        .saturating_sub((hit.damage * PER_DAMAGE) as i32);
    if creative || hit.cause == Cause::Override || integrity <= 0 {
        shatter(world, vehicle, !creative);
        return;
    }
    show(
        world,
        vehicle,
        Wear {
            integrity,
            hurt: HURT_TICKS,
            direction: -wear.direction,
        },
    );
}

/// Set a TNT minecart off at once. Returns whether `vehicle` is one and TNT
/// explodes in this world.
pub(super) fn prime(world: &mut World, vehicle: Entity) -> bool {
    let explosive = world
        .get::<MobKind>(vehicle)
        .is_some_and(|kind| kind.0.events.event(INSTANT_PRIME).is_some())
        && crate::server::game::explosion::tnt_explodes(world);
    let lit = world
        .get::<crate::entity::mob::components::explode::Fuse>(vehicle)
        .is_some();
    if explosive && !lit {
        fire_named(
            world,
            vehicle,
            &SelfEvent(INSTANT_PRIME.into()),
            None,
            "tnt minecart",
        );
    }
    explosive
}

/// Break `vehicle`: its riders get off, its lead and what it holds fall and, with
/// `drops` and the `doEntityDrops` rule, its item is left. Provisional: that a
/// creative player's hit spills the contents too, as both editions do for a
/// chest block.
///
/// It is gone when this returns, so whatever acts on what it hit after the
/// hit must not count on it being there.
pub(crate) fn shatter(world: &mut World, vehicle: Entity, drops: bool) {
    riding::let_off(world, vehicle);
    // A boat can be on a lead, which stays behind.
    leash::release(world, vehicle, None);
    // The slots empty as their items fall, so nothing is there twice.
    drop_inventory(world, vehicle, false);
    let drops = drops
        && world
            .get_resource::<GameRules>()
            .is_none_or(GameRules::drops_entities);
    let left = drops
        .then(|| {
            let feet = world.get::<Position>(vehicle)?.0;
            let stack = world_stack(world, item_of(world, vehicle)?, 1)?;
            Some((feet, stack))
        })
        .flatten();
    world.despawn(vehicle);
    if let Some((feet, stack)) = left {
        spawn_item_drop(world, feet, stack, None);
    }
}
