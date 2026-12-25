//! What breaks an armor stand. It has no hurt timer and dies no death: it is
//! there or it is gone.
//!
//! - A player's hit rocks it; a second within [`QUICK`] ticks breaks it into
//!   its item. A creative player needs one, and gets no stand.
//! - A projectile that does damage breaks it at once.
//! - An explosion breaks it at once, whatever the damage, and leaves no
//!   stand (BDS 1.26.51: stands one to six blocks from a TNT, also behind
//!   glass or stone, are gone in its tick, and no stand item is among the
//!   items that were dropped).
//! - Fire and lava take its health, and leave no stand.
//! - Anything else, a mob's hit or a fall among it, does nothing.
//!
//! What it holds and wears always falls, once.
//!
//! BDS 1.26.51 sends `LevelEvent` 1061 at the feet for a player's hit, also for the one
//! that breaks the stand, and then 2017 (particles, data 1) and 1060 for the break. That
//! a break by anything else shows the last two is provisional.

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body::ActorDamageCause as Cause;

use super::{ArmorStand, HURT_TICKS, change};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{GameMode, Health, Position};
use crate::entity::mob::combat::Hit;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::net::sound::level_event;
use crate::entity::spawn_item_drop;
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::server::game::world_stack;
use crate::world::rules::GameRules;

/// How many ticks after a hit another still breaks the stand. Provisional:
/// Java Edition's.
const QUICK: u64 = 5;
/// `LevelEvent`s: a hit, a break and its particles.
const HIT: i32 = 1061;
const BROKEN: i32 = 1060;
const SPLINTERS: i32 = 2017;

/// `hit` strikes `stand`. Returns the health it took, 0 when it broke or was
/// left alone: there is nothing to hurt any more, or was not.
pub(in crate::entity::mob) fn hurt(world: &mut World, stand: Entity, hit: &Hit) -> f32 {
    match hit.cause {
        Cause::Override | Cause::Void | Cause::SelfDestruct => shatter(world, stand, false),
        Cause::BlockExplosion | Cause::EntityExplosion | Cause::Fireworks => {
            shatter(world, stand, false);
        }
        // A snowball does no damage, nor does a fishing hook.
        Cause::Projectile if hit.damage > 0.0 => shatter(world, stand, true),
        Cause::EntityAttack | Cause::MaceSmash if hit.by_player => struck(world, stand, hit),
        Cause::Fire | Cause::FireTick | Cause::Lava | Cause::Campfire | Cause::SoulCampfire => {
            return burn(world, stand, hit.damage);
        }
        _ => {}
    }
    0.0
}

/// A player hit it.
fn struck(world: &mut World, stand: Entity, hit: &Hit) {
    let Some(player) = hit.attacker else {
        return;
    };
    if !may(world, player, Ability::Mine) {
        return;
    }
    if let Some(feet) = world.get::<Position>(stand) {
        level_event(world, feet.0, HIT, 0);
    }
    if world.get::<GameMode>(player) == Some(&GameMode::Creative) {
        shatter(world, stand, false);
        return;
    }
    let now = world.resource::<TickCounter>().current;
    let quick = world
        .get::<ArmorStand>(stand)
        .and_then(|state| state.hit)
        .is_some_and(|last| now.saturating_sub(last) <= QUICK);
    if quick {
        shatter(world, stand, true);
        return;
    }
    change(world, stand, |state| {
        state.hit = Some(now);
        state.hurt = HURT_TICKS;
        state.direction = -state.direction;
    });
}

/// Fire takes `damage` of its health.
fn burn(world: &mut World, stand: Entity, damage: f32) -> f32 {
    let Some(mut health) = world.get_mut::<Health>(stand) else {
        return 0.0;
    };
    let before = health.current;
    health.damage(damage);
    let after = health.current;
    if after <= 0.0 {
        shatter(world, stand, false);
        return 0.0;
    }
    before - after
}

/// Take `stand` out of the world: what it holds and wears falls and, with
/// `item`, the stand's own item, unless `doEntityDrops` is off. It is gone
/// when this returns.
pub(crate) fn shatter(world: &mut World, stand: Entity, item: bool) {
    let Some(feet) = world.get::<Position>(stand).map(|position| position.0) else {
        return;
    };
    let item = item
        && world
            .get_resource::<GameRules>()
            .is_none_or(GameRules::drops_entities);
    let own = item
        .then(|| world_stack(world, super::place::ITEM, 1))
        .flatten();
    level_event(world, feet, SPLINTERS, 1);
    level_event(world, feet, BROKEN, 0);
    // Taken off before it falls: no item is there twice.
    let worn = world.entity_mut(stand).take::<MobEquipment>();
    world.despawn(stand);
    let worn = worn
        .into_iter()
        .flat_map(|mut worn| GearSlot::ALL.map(|slot| worn.take(slot).stack));
    for stack in worn.chain(own) {
        // Nothing falls from an empty slot.
        spawn_item_drop(world, feet, stack, None);
    }
}
