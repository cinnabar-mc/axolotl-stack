//! The ravager's roar (`minecraft:behavior.knockback_roar`) and what a shield
//! does to its hit (`minecraft:ravager_blocked`).
//!
//! The roar hurts who is within `knockback_range` of the mob's box and passes
//! `damage_filters`, and throws back who passes `knockback_filters`. A blocked
//! hit pushes the one behind the shield and draws one of the reactions: half the
//! time the ravager is stunned, and roars after that. The strengths scale the
//! knockback of an ordinary hit (`KnockbackPower`): BDS 1.26.51 pushes a player
//! behind a shield 1.2 along, three times 0.4, and half as far when the block
//! stuns (`docs/research/differences-found.md`).
//!
//! The clients see it as `LevelEvent` 2022 at the middle of its body, in the tick
//! of the blow (`data/measured/technical/ravager.json`, every roar).
//!
//! Whom nothing can hurt it throws as far as anybody: BDS 1.26.71 gave survival,
//! creative and spectator players alike 1.2 along and 0.4 up, behind a wall too
//! (`mob/ai/testdata/bds-1.26.71-ravager.json`).

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::filter::Filter;

use super::{Hit, hurt_mob};
use crate::entity::components::{GameMode, PhysicsBody, Player, Position};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::components::common::SelfEvent;
use crate::entity::mob::components::ravager::{BlockedConfig, KnockbackRoarGoal};
use crate::entity::mob::constants::{KNOCKBACK_RETAIN, PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::events::{MobFacts, fire_named};
use crate::entity::mob::net::sound::level_event;
use crate::entity::mob::state::Dead;
use crate::entity::player_life::hurt::{hurt_player, knock_player};
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::registry::collision::Aabb;

/// The share of its push a block that brings a reaction has (measured: 0.6 for
/// 1.2).
const STUNNING_PUSH: f64 = 0.5;
/// The particles of the blow.
const ROAR_EVENT: i32 = 2022;

/// Push `target` away from `from`.
fn push(world: &mut World, target: Entity, from: DVec3, power: KnockbackPower) {
    if world.get::<Player>(target).is_some() {
        knock_player(world, target, from, power);
    } else {
        super::hit::apply_knockback(world, target, from, power);
    }
}

/// An actor in reach.
pub(in crate::entity::mob) struct Near {
    pub actor: Entity,
    pub player: bool,
    /// Not a creative or spectator player.
    pub mortal: bool,
}

/// The actors whose box is within `range` of `mob`'s.
fn around(world: &mut World, mob: Entity, feet: DVec3, range: f64) -> Vec<Near> {
    let Some(body) = world.get::<PhysicsBody>(mob) else {
        return Vec::new();
    };
    let reach = Aabb::from_feet(feet, body.width, body.height).inflate(DVec3::splat(range));
    actors_in(world, mob, reach)
}

/// The living actors other than `mob` whose box is in `reach`.
pub(in crate::entity::mob) fn actors_in(
    world: &mut World,
    mob: Entity,
    reach: Aabb,
) -> Vec<Near> {
    let mut actors = world.query_filtered::<(
        Entity,
        &Position,
        Option<&PhysicsBody>,
        Option<&GameMode>,
        Has<Player>,
    ), Without<Dead>>();
    actors
        .iter(world)
        .filter(|(actor, ..)| *actor != mob)
        .filter_map(|(actor, position, body, mode, player)| {
            let aabb = if player {
                let feet = position.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
                Aabb::from_feet(feet, PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT)
            } else {
                let body = body?;
                Aabb::from_feet(position.0, body.width, body.height)
            };
            let mortal = !player || mode.copied().unwrap_or_default().allows_damage();
            reach.intersects(&aabb).then_some(Near {
                actor,
                player,
                mortal,
            })
        })
        .collect()
}

/// The blow of `mob`'s roar.
pub fn roar(world: &mut World, mob: Entity) {
    let (Some(goal), Some(feet)) = (
        world.get::<KnockbackRoarGoal>(mob).cloned(),
        world.get::<Position>(mob).map(|position| position.0),
    ) else {
        return;
    };
    if world.get::<Dead>(mob).is_some() {
        return;
    }
    let half = world
        .get::<PhysicsBody>(mob)
        .map_or(0.0, |body| body.height / 2.0);
    level_event(world, feet + DVec3::Y * half, ROAR_EVENT, 0);
    for near in around(world, mob, feet, goal.range) {
        let target = near.actor;
        let passes = |world: &World, filter: &Option<Filter>| {
            filter.as_ref().is_none_or(|filter| {
                filter.evaluate(&MobFacts {
                    world,
                    entity: mob,
                    other: Some(target),
                })
            })
        };
        let thrown = passes(world, &goal.throws);
        if near.mortal && passes(world, &goal.hurts) {
            let hit = Hit {
                damage: goal.damage,
                cause: ActorDamageCause::EntityAttack,
                attacker: Some(mob),
                by_player: false,
                knockback_from: None,
                knockback_power: KnockbackPower::DEFAULT,
            };
            if near.player {
                hurt_player(world, target, &hit);
            } else {
                hurt_mob(world, target, hit);
            }
        }
        if thrown && world.get_entity(target).is_ok() {
            let power = KnockbackPower {
                horizontal: goal.horizontal,
                vertical: goal.vertical,
                vertical_cap: goal.height_cap,
                retain: KNOCKBACK_RETAIN,
            };
            push(world, target, feet, power);
        }
    }
}

/// `player`'s shield stopped `mob`'s hit.
pub fn blocked(world: &mut World, mob: Entity, player: Entity) {
    let (Some(config), Some(feet)) = (
        world.get::<BlockedConfig>(mob).cloned(),
        world.get::<Position>(mob).map(|position| position.0),
    ) else {
        return;
    };
    let reaction = draw(world, &config);
    let share = if reaction.is_some() {
        STUNNING_PUSH
    } else {
        1.0
    };
    let power = KnockbackPower {
        horizontal: config.strength * share,
        ..KnockbackPower::DEFAULT
    };
    push(world, player, feet, power);
    if let Some(event) = reaction {
        fire_named(world, mob, event, Some(player), "ravager_blocked");
    }
}

/// One of the reactions by its weight.
fn draw<'a>(world: &mut World, config: &'a BlockedConfig) -> Option<&'a SelfEvent> {
    let total: u32 = config.reactions.iter().map(|(weight, _)| weight).sum();
    if total == 0 {
        return None;
    }
    let mut roll = world.resource_mut::<EntityRandom>().0.gen_range(0..total);
    for (weight, reaction) in &config.reactions {
        if roll < *weight {
            return reaction.as_ref();
        }
        roll -= weight;
    }
    None
}
