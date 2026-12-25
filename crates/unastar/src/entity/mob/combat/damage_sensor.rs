//! `minecraft:damage_sensor`: per-cause damage rules evaluated before a mob
//! is hurt (the component is compiled in `mob::components::damage_sensor`).
//!
//! Native rule: the triggers are scanned in authored order and the first one
//! whose cause matches (the damage's own cause, `all`, or unset) and whose
//! filters pass (`other` is the attacker, `block` the block that hurt the mob)
//! decides alone. Self-destruct damage
//! bypasses the sensor. A matching trigger adjusts the damage
//! (`(damage + damage_modifier) * damage_multiplier`: BDS 1.26.51's goats,
//! modifier -10, took 3 from a fall of 16 blocks and 11 from 24); with
//! `deals_damage: no` the hit is dropped entirely (no health change, hurt
//! animation, sound or knockback); `no_but_side_effects_apply` keeps the
//! hurt effects with zero damage. For a trigger that cancels damage the
//! `on_damage` event and its sound run before the cancel; for one that deals
//! damage they run after the damage applied.

use bevy_ecs::prelude::*;
use tracing::warn;
use unastar_data::actor_components::body::ActorDamageCause;

use super::Hit;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::block_filter::BlockFacts;
use crate::entity::mob::components::{DamageSensorConfig, DealsDamageRule, SensorTrigger};
use crate::entity::mob::events::{MobFacts, fire_event};
use crate::entity::systems::physics::contact::BlockContact;
use crate::registry::block::BlockId;

/// The sensor's verdict on one hit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sensed {
    /// Apply this hit; fire `after` (the matched trigger) once it applied.
    Hurt { hit: Hit, after: Option<usize> },
    /// Apply this hit without showing it hurt the mob.
    Unhurt(Hit),
    /// Drop the hit.
    Cancelled,
}

/// Run `target`'s damage sensor on `hit`.
pub fn sense(world: &mut World, target: Entity, hit: Hit) -> Sensed {
    if hit.cause == ActorDamageCause::SelfDestruct {
        return Sensed::Hurt { hit, after: None };
    }
    let Some(config) = world.get::<DamageSensorConfig>(target).cloned() else {
        return Sensed::Hurt { hit, after: None };
    };
    let Some(index) = config.triggers.iter().position(|trigger| {
        trigger.cause.is_none_or(|cause| cause == hit.cause)
            && trigger.filter.as_ref().is_none_or(|filter| {
                filter.evaluate(&BlockFacts {
                    mob: MobFacts {
                        world,
                        entity: target,
                        other: hit.attacker,
                    },
                    block: hurting_block(world, target, hit.cause),
                })
            })
    }) else {
        return Sensed::Hurt { hit, after: None };
    };
    let trigger = &config.triggers[index];
    let damage = (hit.damage + trigger.damage_modifier) * trigger.damage_multiplier;
    match trigger.deals {
        DealsDamageRule::Yes => Sensed::Hurt {
            hit: Hit { damage, ..hit },
            after: Some(index),
        },
        // `/kill` still removes a mob that takes no damage at all: nothing else
        // would remove an NPC. Provisional, as BDS was not asked.
        DealsDamageRule::No if hit.cause == ActorDamageCause::Override => {
            Sensed::Hurt { hit, after: None }
        }
        DealsDamageRule::No => {
            run_trigger(world, target, trigger, hit.attacker);
            Sensed::Cancelled
        }
        DealsDamageRule::NoButSideEffects => {
            run_trigger(world, target, trigger, hit.attacker);
            Sensed::Hurt {
                hit: Hit { damage: 0.0, ..hit },
                after: None,
            }
        }
        DealsDamageRule::NoButEntityEffects => {
            run_trigger(world, target, trigger, hit.attacker);
            Sensed::Unhurt(Hit { damage: 0.0, ..hit })
        }
    }
}

/// The block that hurts `mob` with `cause`, as far as mobs are told: the
/// sweet berry bush it moves through.
fn hurting_block(world: &World, mob: Entity, cause: ActorDamageCause) -> Option<u32> {
    let pricked = world
        .get::<BlockContact>(mob)
        .is_some_and(|contact| contact.pricked);
    (cause == ActorDamageCause::Contact && pricked).then_some(BlockId::SWEET_BERRY_BUSH.0)
}

/// Fire the `on_damage` event and sound of trigger `index` after a hit that
/// dealt damage.
pub fn after_hurt(world: &mut World, target: Entity, index: usize, attacker: Option<Entity>) {
    let Some(config) = world.get::<DamageSensorConfig>(target).cloned() else {
        return;
    };
    if let Some(trigger) = config.triggers.get(index) {
        run_trigger(world, target, trigger, attacker);
    }
}

fn run_trigger(
    world: &mut World,
    target: Entity,
    trigger: &SensorTrigger,
    attacker: Option<Entity>,
) {
    if let Some(sound) = &trigger.sound
        && let Some(centre) = crate::entity::mob::net::sound::body_centre(world, target)
    {
        crate::entity::mob::net::sound::play_level_sound(world, Some(target), centre, sound, -1);
    }
    let Some(name) = &trigger.event else {
        return;
    };
    let Some(handle) = world
        .get::<MobKind>(target)
        .and_then(|kind| kind.0.events.event(name))
    else {
        warn!(event = %name, "damage_sensor names an event the mob does not define");
        return;
    };
    if let Err(error) = fire_event(world, target, &handle, attacker) {
        warn!(event = %name, %error, "damage_sensor event failed");
    }
}
