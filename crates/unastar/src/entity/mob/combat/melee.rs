//! A mob's melee hit (`minecraft:attack` with `behavior.melee_box_attack`),
//! dealt after the AI tick that decided it.
//!
//! In native order: viewers see `ActorEvent` StartAttacking (twice when the
//! mob holds something); the damage is a uniform draw from the
//! `attack` range (the iron golem's in whole steps) plus the held weapon's damage and its enchantments', raised by
//! Strength and lowered by Weakness; the hit (cause `entity_attack`, knocking
//! the target away from the mob) goes through [`enchant::deal`]. When it
//! hurt, Fire Aspect and Bane of Arthropods follow, a burning
//! mob with `can_spread_on_fire` and an empty main hand may set the target
//! alight ([`MELEE_FIRE_SPREAD_CHANCE`]), `on_attack` fires, then `on_kill`
//! if the target died, and an `attack_once` goal is spent
//! ([`MeleeAttackedOnce`]). The `attack` effect is applied to a living
//! target that is not immune to the hit (creative and spectator players),
//! hurt or not.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::EnumsActorEvent;
use rand::Rng;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::ids::Enchantment;

use super::{Hit, enchant, fire, knockback_power_of, send_actor_event};
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, Health, Player, Position};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::{AttackConfig, MeleeAttackGoal};
use crate::entity::mob::constants::{MELEE_FIRE_SPREAD_CHANCE, TICKS_PER_SECOND};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::gear;
use crate::entity::mob::state::{Dead, MeleeAttackedOnce};
use crate::entity::player_life::environment::ignite_player;
use crate::entity::player_life::hurt::shield_blocks;
use crate::world::rules::Difficulty;

/// `attacker` hits `target` (its melee goal found it in reach this tick,
/// or its charge touched it). The melee goal's fire spread and attack
/// events follow only when it has one.
pub fn melee_attack(world: &mut World, attacker: Entity, target: Entity) {
    let (Some(attack), Some(feet)) = (
        world.get::<AttackConfig>(attacker).cloned(),
        world.get::<Position>(attacker).map(|p| p.0),
    ) else {
        return;
    };
    let goal = world.get::<MeleeAttackGoal>(attacker).cloned();
    if world.get::<Dead>(attacker).is_some() || !alive(world, target) {
        return;
    }
    let holding = gear::mainhand(world, attacker).is_some();
    send_actor_event(world, attacker, EnumsActorEvent::StartAttacking, 0);
    if holding {
        send_actor_event(world, attacker, EnumsActorEvent::StartAttacking, 0);
    }
    if let Some(sound) = world
        .get::<MobKind>(attacker)
        .and_then(|kind| kind.0.native.sounds.melee)
        && let Some(centre) = crate::entity::mob::net::sound::body_centre(world, attacker)
    {
        crate::entity::mob::net::sound::play_level_sound(world, Some(attacker), centre, sound, -1);
    }
    // An angry mob stays angry for its full span after every swing.
    crate::entity::mob::life::anger::restart_on_attack(world, attacker);

    let held = gear::mainhand(world, attacker).cloned();
    let damage = attack_damage(world, attacker, &attack, target);
    let rules = knockback_power_of(world, attacker, target);
    let knockback_power = super::throw::thrown(world, attacker, rules);
    let hit = Hit {
        damage,
        cause: ActorDamageCause::EntityAttack,
        attacker: Some(attacker),
        by_player: false,
        knockback_from: Some(feet),
        knockback_power,
    };
    let is_player = world.get::<Player>(target).is_some();
    let weapon = enchant::WeaponHit::melee(held.as_ref(), false);
    let blocked = is_player && shield_blocks(world, target, &hit);
    let dealt = enchant::deal(world, target, hit, weapon);
    if blocked {
        super::roar::blocked(world, attacker, target);
    }
    if dealt > 0.0 {
        enchant::after_hurt(world, target, held.as_ref());
        let tick = world.resource::<TickCounter>().current;
        world
            .entity_mut(attacker)
            .insert(crate::entity::mob::state::LastAttack { tick, target });
        if let Some(goal) = &goal {
            after_hurt(world, attacker, target, goal, holding, is_player);
        }
    }
    // Through the shared effect system (`entity::effects`), which keeps it
    // off an immune target and shows it.
    if let Some(effect) = attack.effect
        && alive(world, target)
        && !immune(world, target)
    {
        crate::entity::effects::give(
            world,
            target,
            effect.effect,
            crate::entity::components::ActiveEffect::new(effect.amplifier, effect.duration_ticks),
        );
    }
}

/// What a hit that hurt the target sets off.
fn after_hurt(
    world: &mut World,
    attacker: Entity,
    target: Entity,
    goal: &MeleeAttackGoal,
    holding: bool,
    is_player: bool,
) {
    let difficulty = world
        .get_resource::<Difficulty>()
        .copied()
        .unwrap_or_default();
    let chance = MELEE_FIRE_SPREAD_CHANCE[difficulty as usize];
    if goal.can_spread_on_fire
        && fire::is_burning(world, attacker)
        && world.resource_mut::<EntityRandom>().0.r#gen::<f32>() < chance
        && !holding
    {
        let ticks = (chance as i32 * 2) as u64 * TICKS_PER_SECOND as u64;
        if is_player {
            let now = world.resource::<TickCounter>().current;
            if ticks > 0 {
                ignite_player(world, target, now, ticks);
            }
        } else {
            fire::ignite(world, target, ticks);
        }
    }
    if let Some(event) = &goal.on_attack {
        fire_named(world, attacker, event, Some(target), "melee attack");
    }
    if !alive(world, target)
        && let Some(event) = &goal.on_kill
    {
        fire_named(world, attacker, event, Some(target), "melee attack");
    }
    if goal.attack_once {
        world.entity_mut(attacker).insert(MeleeAttackedOnce);
        // One hit is all: the mob lets its target go (its `on_target_escape`
        // calms a panda), and being hurt again gives it another.
        crate::entity::mob::ai::drop_target(world, attacker);
    }
}

/// The native mob attack damage: the `attack` draw plus the held weapon,
/// then the attacker's Strength and Weakness levels.
pub(super) fn attack_damage(
    world: &mut World,
    attacker: Entity,
    attack: &AttackConfig,
    target: Entity,
) -> f32 {
    let base = if attack.damage_max > attack.damage_min {
        // The iron golem's in whole steps, each as likely: 165 blows on BDS 1.26.71
        // (`testdata/bds-1.26.71-golems.json`). A hoglin's and a zoglin's were not
        // whole there (`testdata/bds-1.26.71-nether.json`).
        let whole = world
            .get::<MobKind>(attacker)
            .is_some_and(|kind| kind.0.native.golem_blow);
        let rng = &mut world.resource_mut::<EntityRandom>().0;
        if whole {
            let steps = (attack.damage_max - attack.damage_min) as u32;
            attack.damage_min + rng.gen_range(0..=steps) as f32
        } else {
            rng.gen_range(attack.damage_min..=attack.damage_max)
        }
    } else {
        attack.damage_min
    };
    let damage = base + weapon_damage(world, attacker, target);
    crate::entity::effects::strengthened(world, attacker, damage)
}

/// The held item's own attack damage: its measured player damage less the
/// bare hand's (the player's base attack damage, which a mob replaces with
/// its `attack` draw), plus what its enchantments add against `target` as
/// they do in a player's hand (unmeasured for mobs).
fn weapon_damage(world: &World, attacker: Entity, target: Entity) -> f32 {
    gear::mainhand(world, attacker).map_or(0.0, |stack| {
        let item = stack.attack_damage() - unastar_data::melee::attack_damage(None);
        let sharpness = enchant::weapon_level(stack, Enchantment::Sharpness);
        unastar_rules::melee::melee_damage(item, sharpness)
            + enchant::typed_bonus(world, stack, target)
    })
}

fn alive(world: &World, entity: Entity) -> bool {
    world.get::<Dead>(entity).is_none() && world.get::<Health>(entity).is_some_and(|h| !h.is_dead())
}

/// A target the attack's damage source cannot hurt: a creative or spectator
/// player.
fn immune(world: &World, target: Entity) -> bool {
    world.get::<Player>(target).is_some()
        && !world
            .get::<GameMode>(target)
            .copied()
            .unwrap_or_default()
            .allows_damage()
}
