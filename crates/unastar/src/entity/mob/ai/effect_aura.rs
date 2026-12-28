//! Running `minecraft:mob_effect` (compiled in
//! `mob::components::effect_aura`): matching actors whose box comes within
//! `effect_range` of the mob's box get the effect. It reads the AI's per-tick
//! index of players and mobs, so a mob only looks at the chunk columns its
//! reach touches.
//!
//! Measured on BDS 1.26.71's warden (`measured/mobs/warden.json`): spectators
//! get nothing, and an aura with a `cooldown_time` runs by a clock of its own.
//! It is due in the mob's first tick and again a tick after each cooldown, every
//! 121 ticks for 6 seconds, whether or not anybody is there to get the effect:
//! a player who comes back at tick 400 waits until 484 (`flee at 12`), and one
//! whom the warden first gets near to in between waits as well (`still at 26`).
//! No other vanilla mob has a cooldown.
//!
//! Provisional, not measured on BDS: spectators get nothing from the other mobs
//! either; an aura without a cooldown renews an effect only once it has lost
//! [`AURA_RENEW_TICKS`]; one with a cooldown gives it whenever it is due, also
//! to somebody who has just got the same effect from elsewhere (a shrieker).

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::Turn;
use super::nearby::Nearby;
use super::targeting::Candidate;
use crate::entity::components::{ActiveEffect, Effects, GameMode};
use crate::entity::mob::components::effect_aura::{EffectAuraConfig, EffectAuraCooldown};
use crate::entity::mob::constants::AURA_RENEW_TICKS;
use crate::entity::mob::events::MobFacts;
use crate::registry::collision::Aabb;

/// Run the auras of this tick's living mobs.
pub(super) fn tick_effect_auras(
    world: &mut World,
    mobs: &[(Entity, Turn)],
    nearby: &Nearby,
    tick: u64,
) {
    for &(mob, turn) in mobs {
        if turn == Turn::Die || world.get_entity(mob).is_err() {
            continue;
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
    nearby: &'a Nearby,
) -> impl Iterator<Item = Candidate> + 'a {
    let centre = (area.min + area.max) / 2.0;
    // Any player whose box can touch the area has its feet in this radius.
    let radius = (area.max - centre).length() + 2.0;
    let mobs = nearby.mobs_in(area).map(|view| view.entity);
    let players = nearby
        .players_within(centre, radius)
        .map(|view| view.entity)
        .filter(move |&player| world.get::<GameMode>(player) != Some(&GameMode::Spectator));
    mobs.chain(players)
        .filter(move |&other| other != mob)
        .filter_map(move |other| Candidate::of(world, other))
        .filter(move |other| area.intersects(&other.aabb))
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
    if config.cooldown_ticks > 0 {
        // Also when nobody is near: the clock does not wait for anybody.
        let next = tick + u64::from(config.cooldown_ticks) + 1;
        world.entity_mut(mob).insert(EffectAuraCooldown(next));
    }
    let area = own.aabb.inflate(DVec3::splat(config.range));
    let renew_below = config.duration_ticks.saturating_sub(AURA_RENEW_TICKS);
    let targets: Vec<Entity> = actors_in(world, mob, area, nearby)
        .filter(|other| {
            let facts = MobFacts {
                world,
                entity: mob,
                other: Some(other.entity),
            };
            config.filter.evaluate(&facts)
        })
        .filter(|other| {
            if config.cooldown_ticks > 0 {
                return true;
            }
            world
                .get::<Effects>(other.entity)
                .and_then(|effects| effects.get(config.effect))
                .is_none_or(|active| !active.infinite && active.duration_ticks <= renew_below)
        })
        .map(|other| other.entity)
        .collect();
    for target in targets {
        let active = ActiveEffect {
            ambient: config.ambient,
            ..ActiveEffect::new(0, config.duration_ticks)
        };
        crate::entity::effects::give(world, target, config.effect, active);
    }
}
