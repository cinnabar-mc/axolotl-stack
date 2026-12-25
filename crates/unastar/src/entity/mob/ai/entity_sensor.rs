//! Running `minecraft:entity_sensor` and `minecraft:mob_effect` (compiled in
//! `mob::components::entity_sensor`): what depends on the actors near a mob.
//! Both read the AI's per-tick index of players and mobs, so a mob only
//! looks at the chunk columns its reach touches.
//!
//! - Entity sensor: every tick of a living mob, each subsensor counts the
//!   actors in reach that pass its filter (the actor as `other`) and fires
//!   its event on the mob when the count is within its bounds, zero
//!   included when the lower bound is 0 (the pufferfish deflates once nobody
//!   is near). Component groups the event changes apply at the next
//!   definition barrier, so the other subsensors still see this tick's.
//! - Effect aura: matching actors whose box comes within `effect_range` of
//!   the mob's box get the effect.
//!
//! Provisional, not measured on BDS: the reach is measured between the feet
//! (across, and up or down), spectators are never sensed, and an aura
//! renews an effect only once it has lost [`AURA_RENEW_TICKS`].

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::Turn;
use super::nearby::Nearby;
use super::targeting::Candidate;
use crate::entity::components::{ActiveEffect, Effects, GameMode, PhysicsBody, Position};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::entity_sensor::{
    EffectAuraConfig, EffectAuraCooldown, EntitySensorClock, EntitySensorConfig, Subsensor,
};
use crate::entity::mob::constants::AURA_RENEW_TICKS;
use crate::entity::mob::events::{MobFacts, fire_event};
use crate::registry::collision::Aabb;

/// Run the sensors and auras of this tick's living mobs.
pub(super) fn tick_nearby_actors(
    world: &mut World,
    mobs: &[(Entity, Turn)],
    nearby: &Nearby,
    tick: u64,
) {
    for &(mob, turn) in mobs {
        if turn == Turn::Die || world.get_entity(mob).is_err() {
            continue;
        }
        if let Some(config) = world.get::<EntitySensorConfig>(mob).cloned() {
            sense(world, mob, &config, nearby, tick);
        }
        if let Some(config) = world.get::<EffectAuraConfig>(mob).cloned() {
            give_effect(world, mob, &config, nearby, tick);
        }
    }
}

/// The other living actors whose box touches `area`, spectators aside.
fn actors_in<'a>(
    world: &'a World,
    mob: Entity,
    area: Aabb,
    players_only: bool,
    nearby: &'a Nearby,
) -> impl Iterator<Item = Candidate> + 'a {
    let centre = (area.min + area.max) / 2.0;
    // Any player whose box can touch the area has its feet in this radius.
    let radius = (area.max - centre).length() + 2.0;
    let mobs = nearby
        .mobs_in(area)
        .filter(move |_| !players_only)
        .map(|view| view.entity);
    let players = nearby
        .players_within(centre, radius)
        .map(|view| view.entity)
        .filter(move |&player| world.get::<GameMode>(player) != Some(&GameMode::Spectator));
    mobs.chain(players)
        .filter(move |&other| other != mob)
        .filter_map(move |other| Candidate::of(world, other))
        .filter(move |other| area.intersects(&other.aabb))
}

fn sense(world: &mut World, mob: Entity, config: &EntitySensorConfig, nearby: &Nearby, tick: u64) {
    let (Some(feet), Some(size)) = (
        world.get::<Position>(mob).map(|p| p.0),
        world.get::<PhysicsBody>(mob).map(|b| (b.width, b.height)),
    ) else {
        return;
    };
    for (index, sensor) in config.subsensors.iter().enumerate() {
        if sensor.cooldown_ticks > 0 && !cooled_down(world, mob, index, sensor, tick) {
            continue;
        }
        let own = if config.relative_range {
            (size.0 / 2.0, size.1)
        } else {
            (0.0, 0.0)
        };
        let across = sensor.range.0 + own.0;
        let up = sensor.range.1 + own.1;
        let from = feet + DVec3::Y * sensor.y_offset;
        let reach = DVec3::new(across, up, across);
        let area = Aabb::new(from - reach, from + reach);
        let (mut near, mut passed) = (0usize, 0usize);
        for other in actors_in(world, mob, area, config.players_only, nearby) {
            let delta = other.feet() - from;
            if delta.x.hypot(delta.z) > across || delta.y.abs() > up {
                continue;
            }
            near += 1;
            let facts = MobFacts {
                world,
                entity: mob,
                other: Some(other.entity),
            };
            passed += usize::from(sensor.filter.evaluate(&facts));
        }
        let counted = passed >= sensor.minimum
            && sensor.maximum.is_none_or(|maximum| passed <= maximum)
            && (!sensor.require_all || passed == near);
        if !counted {
            continue;
        }
        let Some(handle) = world
            .get::<MobKind>(mob)
            .and_then(|kind| kind.0.events.event(&sensor.event.0))
        else {
            tracing::warn!(event = %sensor.event.0, "entity_sensor names an event the mob does not define");
            continue;
        };
        if let Err(error) = fire_event(world, mob, &handle, None) {
            tracing::warn!(event = %sensor.event.0, %error, "entity_sensor event failed");
        }
    }
}

/// Whether subsensor `index` may sense at `tick`; its next sense is then
/// scheduled.
fn cooled_down(
    world: &mut World,
    mob: Entity,
    index: usize,
    sensor: &Subsensor,
    tick: u64,
) -> bool {
    let mut entity = world.entity_mut(mob);
    let mut entry = entity.entry::<EntitySensorClock>().or_default();
    let mut clock = entry.get_mut();
    if clock.0.len() <= index {
        clock.0.resize(index + 1, 0);
    }
    if tick < clock.0[index] {
        return false;
    }
    clock.0[index] = tick + u64::from(sensor.cooldown_ticks) + 1;
    true
}

fn give_effect(
    world: &mut World,
    mob: Entity,
    config: &EffectAuraConfig,
    nearby: &Nearby,
    tick: u64,
) {
    if world
        .get::<EffectAuraCooldown>(mob)
        .is_some_and(|cooldown| tick < cooldown.0)
    {
        return;
    }
    let Some(own) = Candidate::of(world, mob) else {
        return;
    };
    let area = own.aabb.inflate(DVec3::splat(config.range));
    let renew_below = config.duration_ticks.saturating_sub(AURA_RENEW_TICKS);
    let targets: Vec<Entity> = actors_in(world, mob, area, false, nearby)
        .filter(|other| {
            let facts = MobFacts {
                world,
                entity: mob,
                other: Some(other.entity),
            };
            config.filter.evaluate(&facts)
        })
        .filter(|other| {
            world
                .get::<Effects>(other.entity)
                .and_then(|effects| effects.get(config.effect))
                .is_none_or(|active| !active.infinite && active.duration_ticks <= renew_below)
        })
        .map(|other| other.entity)
        .collect();
    let mut gave = false;
    for target in targets {
        let active = ActiveEffect {
            ambient: config.ambient,
            ..ActiveEffect::new(0, config.duration_ticks)
        };
        gave |= crate::entity::effects::give(world, target, config.effect, active).is_some();
    }
    if gave && config.cooldown_ticks > 0 {
        world
            .entity_mut(mob)
            .insert(EffectAuraCooldown(tick + u64::from(config.cooldown_ticks)));
    }
}
