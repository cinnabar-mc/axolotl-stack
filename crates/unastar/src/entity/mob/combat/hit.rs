//! Hurting mobs: player melee, `minecraft:hurt_on_condition`, the hurt
//! timer and knockback. Death (loot, experience, removal) is in
//! [`super::death`]; the knockback rules component is
//! `mob::components::knockback`.
//!
//! Every damage source goes through [`hurt_mob`], which applies the native
//! hurt rule: a successful hit starts a [`constants::HURT_TICKS`] hurt
//! timer; while it runs a new hit only deals what exceeds the damage that
//! started it, and nothing when it does not exceed it (override and
//! self-destruct damage ignore the timer). A full hit shows the hurt
//! animation to viewers (`ActorEvent` hurt; a killing hit shows only the
//! death) and, when it has a source position, knocks the mob back. The
//! changed `Health` reaches viewers as an `UpdateAttributes` through
//! `derive_mob_state`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::{DVec2, DVec3};
use jolyne::valentine::types::{
    ActorRuntimeId, EnumsActorEvent, ItemUseOnActorInventoryTransaction,
};
use jolyne::valentine::{ActorEventPacket, McpePacket};
use rand::Rng;
use unastar_data::actor_components::body::ActorDamageCause;

use super::damage_sensor::{self, Sensed};
use super::enchant::{Strike, WeaponHit};
use super::{death, enchant, enchant_armour, launch};
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{
    ActorViewers, GameMode, Health, PhysicsBody, Player, PlayerSession, Position, RuntimeId,
    Velocity,
};
use crate::entity::cushion;
use crate::entity::end_crystal;
use crate::entity::mob::armor_stand::{self, ArmorStand};
use crate::entity::mob::components::{
    DamageOverTime, HurtCondition, HurtOnConditionConfig, KnockbackPower, KnockbackRules,
    NotPickableFromInside,
};
use crate::entity::mob::events::{MobFacts, held_item};
use crate::entity::mob::life::shulker;
use crate::entity::mob::life::suspicion;
use crate::entity::mob::state::{Dead, LastHurt, LastPlayerHit};
use crate::entity::mob::{MobKind, constants};
use crate::entity::player_life::pvp::{self, Swing};
use crate::entity::vehicle::{self, Vehicle, VehicleClass};
use crate::item::ItemStack;
use crate::protection::{Exploit, Protection, report};
use crate::registry::collision::Aabb;
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::server::game::vibration::{GameEvent, by_actor};

/// The hurt timer of a mob: the server tick it runs out at and the damage
/// of the hit that started it.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[component(storage = "SparseSet")]
pub struct HurtTimer {
    pub until_tick: u64,
    pub last_damage: f32,
}

/// One instance of damage dealt to a mob.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub damage: f32,
    pub cause: ActorDamageCause,
    pub attacker: Option<Entity>,
    pub by_player: bool,
    /// Position the knockback pushes away from (horizontally); `None` for
    /// damage without knockback.
    pub knockback_from: Option<DVec3>,
    /// Strength of that knockback (the attacker's knockback rules).
    pub knockback_power: KnockbackPower,
}

impl Hit {
    /// The hit of `/kill` on an actor with `health` left: override damage of all
    /// of it. `kill_mob` and `player_life::kill_player` deal it whole: nothing
    /// worn, no effect and no absorption takes a share. BDS 1.26.51 was measured
    /// with `/damage … override`, which Protection reduces, never with `/kill` on
    /// an actor that something protects.
    pub(crate) fn kill(health: f32) -> Self {
        Self {
            damage: health,
            cause: ActorDamageCause::Override,
            attacker: None,
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        }
    }
}

/// How [`hurt_mob_with`] deals a hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Manner {
    Shown,
    /// Without the hurt animation.
    Quiet,
    /// Whole, as [`Hit::kill`].
    Whole,
}

/// The knockback `attacker` deals to `target`: its knockback rules, else the
/// built-in preset.
pub fn knockback_power_of(world: &World, attacker: Entity, target: Entity) -> KnockbackPower {
    world
        .get::<KnockbackRules>(attacker)
        .map_or(KnockbackPower::DEFAULT, |rules| {
            rules.against(feet_in_water(world, target))
        })
}

/// Whether the block at `actor`'s feet is water.
fn feet_in_water(world: &World, actor: Entity) -> bool {
    use crate::entity::systems::physics::BlockSource;
    let Some(feet) = world.get::<Position>(actor) else {
        return false;
    };
    world
        .block_at(feet.0.floor().as_ivec3())
        .and_then(|state| world.registry().liquid_state(state))
        .is_some_and(|liquid| liquid.kind == crate::registry::block::LiquidKind::Water)
}

/// A player attacks `target` with whatever the server has in the player's
/// selected hotbar slot; the item and positions the client reports in the
/// transaction are not trusted.
///
/// Spectators, dead players and players whose eye is farther than
/// [`pvp::SURVIVAL_REACH`] from where the mob stands cannot hit (BDS 1.26.51: a cow
/// 6.45 blocks away, feet to feet, is hit and one 6.55 away is not, which is the reach
/// to a player, whose place is its eyes). A mob with `minecraft:custom_hit_test` and a
/// dragon are also reached within [`constants::MELEE_REACH`] of one of their boxes. Nor
/// can an item whose attack cooldown runs (`crate::item::cooldown`). Creative
/// players deal normal melee damage. The hit is worked out as one on a player
/// is ([`Strike`]).
pub fn player_attack(
    world: &mut World,
    player: Entity,
    target: Entity,
    _transaction: &ItemUseOnActorInventoryTransaction,
) {
    let Some(eye) = attacker_eye(world, player) else {
        return;
    };
    let (Some(feet), Some(body)) = (
        world.get::<Position>(target).map(|p| p.0),
        world.get::<PhysicsBody>(target),
    ) else {
        return;
    };
    let mob_box = Aabb::from_feet(feet, body.width, body.height);
    let distance_sq = |aabb: &Aabb| eye.distance_squared(eye.clamp(aabb.min, aabb.max));
    // `minecraft:custom_hit_test` boxes count as much as the collision box.
    let hit_test = world
        .get::<crate::entity::mob::components::stats::CustomHitTest>(target)
        .map(|hit_test| {
            hit_test
                .0
                .iter()
                .map(|hitbox| distance_sq(&hitbox.at(feet)))
                .fold(distance_sq(&mob_box), f64::min)
        });
    // A dragon is struck on one of its parts, not anywhere in its box.
    let parts = crate::entity::dragon::aim_blow(world, target, player, eye).or(hit_test);
    let near = eye.distance(feet) <= pvp::SURVIVAL_REACH;
    let reached = match parts {
        Some(nearest_sq) => near || nearest_sq <= constants::MELEE_REACH * constants::MELEE_REACH,
        None => near,
    };
    if !reached && !Protection::of(world).allows(Exploit::DistantHits) {
        report(world, player, Exploit::DistantHits);
        return;
    }
    let inside = eye.clamp(mob_box.min, mob_box.max) == eye;
    if inside && world.get::<NotPickableFromInside>(target).is_some() {
        return;
    }
    let held = held_item(world, player).cloned();
    // An item with an attack cooldown (a spear) cannot hit while it runs,
    // and a hit on a living mob starts it (`item::cooldown`).
    let cooldown = held
        .as_ref()
        .and_then(ItemStack::item)
        .and_then(crate::item::cooldown::cooldown)
        .filter(|cooldown| cooldown.attack);
    if cooldown
        .as_ref()
        .is_some_and(|cooldown| crate::item::cooldown::cooling(world, player, &cooldown.category))
    {
        return;
    }
    let alive = world.get::<Dead>(target).is_none()
        && world.get::<Health>(target).is_some_and(|h| !h.is_dead());
    let Some(swing) = Swing::now(world, player) else {
        return;
    };
    let strike = Strike::of(world, player, target, held.as_ref(), swing);
    let launched = launch::launch(world, player, eye, target, &mob_box, &strike);
    let weapon = WeaponHit {
        // A launch has it in it already.
        extra_knockback: strike.weapon.extra_knockback.filter(|_| launched.is_none()),
        ..strike.weapon
    };
    let (from, power) = launched.unwrap_or((eye, KnockbackPower::DEFAULT));
    let applied = hurt_mob_by(
        world,
        target,
        Hit {
            damage: strike.damage,
            cause: strike.cause,
            attacker: Some(player),
            by_player: true,
            knockback_from: Some(from),
            knockback_power: power,
        },
        weapon,
    );
    // Heard also when it falls into the hurt time of the last one.
    if alive {
        pvp::queue_hit_sound(world, player, eye, strike.critical);
    }
    if applied > 0.0 {
        enchant::show_mob_hit(world, target, &strike);
        strike.landed(world, player, target, held.as_ref());
    }
    if let Some(cooldown) = cooldown.filter(|_| alive) {
        crate::item::cooldown::start(world, player, &cooldown);
        if let Some(held) = &held {
            super::spear::lunge(world, player, held);
        }
    }
    // The attacker pays food and, for a hit that landed, weapon durability.
    crate::server::game::hunger::exhaust_player(world, player, |values| values.attack);
    if applied > 0.0
        && let Some(entry) = held.as_ref().and_then(|stack| stack.item())
    {
        let wear = crate::server::game::durability::attack_wear(entry);
        crate::server::game::durability::wear_held(world, player, wear);
    }
}

/// The eye position of a player that may attack this tick.
fn attacker_eye(world: &World, player: Entity) -> Option<DVec3> {
    world.get::<Player>(player)?;
    if *world.get::<GameMode>(player)? == GameMode::Spectator
        || !may(world, player, Ability::AttackMobs)
        || world.get::<Health>(player).is_some_and(Health::is_dead)
    {
        return None;
    }
    let eye = world.get::<Position>(player)?.0;
    eye.is_finite().then_some(eye)
}

/// Apply `hit` to `target` under the damage sensor and the hurt rules;
/// returns the health actually removed (0 when the hit was ignored). A hit
/// that empties the mob's health starts its death. Zero damage still counts
/// as a hit (hurt animation, hurt timer, knockback), as BDS hurts with it.
/// A fire-immune mob ignores the [`constants::FIRE_IMMUNE_CAUSES`], and a
/// water-breathing one suffocation, before anything else looks at the hit.
pub fn hurt_mob(world: &mut World, target: Entity, hit: Hit) -> f32 {
    hurt_mob_with(world, target, hit, WeaponHit::default(), Manner::Shown)
}

/// Kill `mob` as `/kill` does ([`Hit::kill`]); returns whether it died. A
/// boat or minecart has no health: it breaks, and a minecart leaves its item.
/// An armor stand is gone within a tick and leaves none, and an end crystal is
/// gone without an explosion (BDS 1.26.51,
/// `docs/research/dimensions-bds-1.26.51.md`, Q21; boats and minecarts:
/// `unastar-data/data/measured/technical/vehicle_spawns.json`).
pub(crate) fn kill_mob(world: &mut World, mob: Entity) -> bool {
    if let Some(class) = world.get::<Vehicle>(mob).map(|vehicle| vehicle.class) {
        let leaves_item = class == VehicleClass::Minecart;
        vehicle::damage::shatter(world, mob, leaves_item);
        return true;
    }
    if world.get::<ArmorStand>(mob).is_some() {
        armor_stand::damage::shatter(world, mob, false);
        return true;
    }
    if world.get::<end_crystal::EndCrystal>(mob).is_some() {
        return world.despawn(mob);
    }
    if world.get::<cushion::Cushion>(mob).is_some() {
        cushion::shatter(world, mob, false);
        return true;
    }
    let Some(health) = world.get::<Health>(mob).map(|health| health.current) else {
        return false;
    };
    let hit = Hit::kill(health);
    hurt_mob_with(world, mob, hit, WeaponHit::default(), Manner::Whole) > 0.0
        && world.get::<Dead>(mob).is_some()
}

/// [`hurt_mob`] with what the attacker's weapon adds.
pub(super) fn hurt_mob_by(world: &mut World, target: Entity, hit: Hit, weapon: WeaponHit) -> f32 {
    hurt_mob_with(world, target, hit, weapon, Manner::Shown)
}

/// [`hurt_mob`] without the hurt animation: instant health on an undead
/// mob (BDS 1.26.51 sends the zombie's lower health and no hurt event).
pub fn hurt_mob_quietly(world: &mut World, target: Entity, hit: Hit) -> f32 {
    hurt_mob_with(world, target, hit, WeaponHit::default(), Manner::Quiet)
}

fn hurt_mob_with(
    world: &mut World,
    target: Entity,
    hit: Hit,
    weapon: WeaponHit,
    manner: Manner,
) -> f32 {
    if hit.damage < 0.0 || world.get::<Dead>(target).is_some() {
        return 0.0;
    }
    if world.get::<Vehicle>(target).is_some() {
        // It has no health to remove, and nothing to hurt.
        vehicle::damage::hurt(world, target, &hit);
        return 0.0;
    }
    if cushion::strike(world, target, &hit) {
        // Nor has a cushion.
        return 0.0;
    }
    if world.get::<Health>(target).is_none_or(Health::is_dead) {
        return 0.0;
    }
    if world.get::<ArmorStand>(target).is_some() {
        return armor_stand::damage::hurt(world, target, &hit);
    }
    if constants::FIRE_IMMUNE_CAUSES.contains(&hit.cause) && fire_immune(world, target) {
        return 0.0;
    }
    if hit.cause == ActorDamageCause::Suffocation
        && crate::entity::mob::environment::breath::ignores_suffocation(world, target)
    {
        return 0.0;
    }
    let mut shows = true;
    if crate::entity::mob::boss::wither::shrugs_off(world, target, &hit)
        || crate::entity::riding::shoulders::keeps_from_harm(world, target, hit.cause)
        || suspicion::shrugs_off(world, target, hit.cause)
    {
        return 0.0;
    }
    let Some(hit) = crate::entity::dragon::taken(world, target, hit) else {
        return 0.0;
    };
    if shulker::deflects(world, target, hit.cause) {
        return 0.0;
    }
    if end_crystal::strike(world, target, &hit) {
        // It goes off this tick or a later one, and is there until then.
        return hit.damage;
    }
    let (hit, sensor_trigger) = match damage_sensor::sense(world, target, hit) {
        Sensed::Hurt { hit, after } => (hit, after),
        Sensed::Unhurt(hit) => {
            shows = false;
            (hit, None)
        }
        Sensed::Cancelled => return 0.0,
    };
    if hit.damage < 0.0 {
        return 0.0;
    }
    // What the mob wears takes its share before the hurt timer compares, in
    // the order measured on players (`player_life::hurt`).
    let unreduced = hit.damage;
    let hit = if manner == Manner::Whole {
        hit
    } else {
        Hit {
            damage: enchant_armour::reduced(world, target, unreduced, hit.cause, weapon.breach),
            ..hit
        }
    };
    let ignores_timer = matches!(
        hit.cause,
        ActorDamageCause::Override | ActorDamageCause::SelfDestruct
    );
    let now = world.resource::<TickCounter>().current;
    let timer = world.get::<HurtTimer>(target).copied();
    let (applied, until_tick, full) = match timer {
        Some(timer) if now < timer.until_tick && !ignores_timer => {
            if hit.damage <= timer.last_damage {
                // A hit the timer swallows still teleports (BDS 1.26.51
                // endermen in rain, `teleport_on_hurt`).
                crate::entity::mob::life::teleport::teleport_on_hurt(world, target);
                return 0.0;
            }
            (hit.damage - timer.last_damage, timer.until_tick, false)
        }
        _ => (hit.damage, now + u64::from(constants::HURT_TICKS), true),
    };
    // Resistance takes its share, then absorption what it can.
    let to_health = if manner == Manner::Whole {
        applied
    } else if crate::entity::mob::gear::wolf_armour::takes(world, target, applied, hit.cause) {
        0.0
    } else {
        let resisted = crate::entity::effects::resisted(world, target, applied)
            * native_share(world, target, hit.cause);
        crate::entity::effects::absorbed(world, target, resisted)
    };
    let before = world
        .get::<Health>(target)
        .map_or(0.0, |health| health.current);
    let dead = {
        let mut entity = world.entity_mut(target);
        entity.insert((
            HurtTimer {
                until_tick,
                last_damage: hit.damage,
            },
            LastHurt {
                tick: now,
                cause: hit.cause,
                attacker: hit.attacker,
                by_player: hit.by_player,
            },
        ));
        if hit.by_player {
            entity.insert(LastPlayerHit { tick: now });
        }
        let mut health = entity.get_mut::<Health>().expect("health checked above");
        health.damage(to_health);
        health.is_dead()
    };
    crate::entity::mob::boss::wither::hurt_by(world, target, hit.attacker, to_health);
    crate::entity::dragon::wounded(world, target, to_health);
    crate::entity::mob::ai::roost::wake_hurt(world, target);
    crate::entity::mob::net::flair::cracked(world, target, before);
    crate::entity::mob::ai::swim_squid::ink(world, target, hit.attacker);
    if !dead {
        crate::entity::mob::ai::play_dead::hurt(world, target, hit.damage, hit.cause);
    }
    crate::entity::mob::life::pets::after_hit(world, target, &hit);
    suspicion::hurt(world, target, &hit);
    by_actor(world, target, GameEvent::EntityDamage);
    crate::entity::mob::village::standing::after_hit(world, target, &hit, dead);
    crate::entity::mob::raid::after_hit(world, target, &hit, dead);
    // BDS sends the teleport before the hurt animation, in the same batch.
    if !dead {
        crate::entity::mob::life::teleport::teleport_on_hurt(world, target);
        shulker::after_hurt(world, target, &hit);
    }
    if full && manner != Manner::Quiet {
        // A killing hit shows only the death (`ActorEvent` death from
        // `begin_death`), still with its knockback (BDS 1.26.51 spear capture).
        if !dead && shows {
            send_actor_event(
                world,
                target,
                EnumsActorEvent::Hurt,
                crate::entity::effects::hurt_event_data(hit.cause),
            );
        }
        if let Some(from) = hit.knockback_from {
            apply_knockback(world, target, from, hit.knockback_power);
            if let Some(extra) = weapon.extra_knockback {
                apply_knockback(world, target, from, extra);
            }
        }
    }
    if let Some(index) = sensor_trigger {
        damage_sensor::after_hurt(world, target, index, hit.attacker);
    }
    if !dead {
        super::on_hurt::fire(world, target, &hit);
    }
    // A hurt player's armour wears and the player pays food for it.
    if world.get::<Player>(target).is_some() && applied > 0.0 {
        crate::server::game::durability::wear_armour(world, target, unreduced, hit.cause);
        if crate::server::game::durability::armour_wears_from(hit.cause) {
            crate::server::game::hunger::exhaust_player(world, target, |values| values.damage);
        }
    }
    super::beam::spikes(world, target, &hit);
    if applied > 0.0 {
        crate::entity::effects::parting::hurt(world, target);
    }
    let rises = dead
        && sensor_trigger.is_some()
        && crate::entity::mob::life::transformation::rises(world, target);
    if dead && !rises {
        death::begin_death(world, target);
    } else if applied > 0.0 {
        enchant_armour::thorns(world, target, &hit);
    }
    applied
}

/// The share of a hit of `cause` the target's native class takes (the witch
/// little of magic).
fn native_share(world: &World, target: Entity, cause: ActorDamageCause) -> f32 {
    if cause != ActorDamageCause::Magic {
        return 1.0;
    }
    world
        .get::<MobKind>(target)
        .and_then(|kind| kind.0.native.witch)
        .map_or(1.0, |witch| witch.magic_damage_share)
}

/// Whether `entity` is a projectile, which has no health for a condition to take:
/// what would hurt it ends it. Provisional: that lava takes an arrow, the one
/// projectile with a condition, at once is not measured.
fn is_arrow_like(world: &World, entity: Entity) -> bool {
    world
        .get::<crate::entity::components::Projectile>(entity)
        .is_some()
        && world.get::<Health>(entity).is_none()
}

/// Whether `entity` carries the `FIRE_IMMUNE` flag (`minecraft:fire_immune`).
pub fn fire_immune(world: &World, entity: Entity) -> bool {
    world
        .get::<crate::entity::definition::flags::ActorFlags>(entity)
        .is_some_and(|flags| {
            flags
                .get(jolyne::valentine::actor_flags::FIRE_IMMUNE)
                .unwrap_or(false)
        })
}

/// Push `target` away from `from` (horizontally).
pub(super) fn apply_knockback(
    world: &mut World,
    target: Entity,
    from: DVec3,
    power: KnockbackPower,
) {
    let Some(feet) = world.get::<Position>(target).map(|p| p.0) else {
        return;
    };
    let mut away = DVec2::new(feet.x - from.x, feet.z - from.z);
    if away.length_squared() < 1.0e-8 {
        // Attacker straight above or below: a random horizontal direction.
        let angle = world
            .get_resource_or_init::<EntityRandom>()
            .0
            .gen_range(0.0..std::f64::consts::TAU);
        away = DVec2::from_angle(angle);
    }
    // A resistance of 1 or more stops the knockback altogether: the old
    // velocity is not even halved (the BDS 1.26.51 iron golem).
    let power = match crate::entity::mob::attributes::worn_knockback_resistance(world, target)
        .resist(power)
    {
        Some(power) => power,
        None => return,
    };
    if let Some(mut velocity) = world.get_mut::<Velocity>(target) {
        velocity.0 = knockback_velocity(velocity.0, away.normalize(), power);
    }
}

/// Native knockback: existing velocity × `power.retain`, plus
/// [`constants::KNOCKBACK_HORIZONTAL`] × `power.horizontal` along `away` (a
/// unit vector in x/z) and `power.vertical × KNOCKBACK_VERTICAL_SCALE`
/// upwards, the vertical velocity capped at `power.vertical_cap`.
pub fn knockback_velocity(velocity: DVec3, away: DVec2, power: KnockbackPower) -> DVec3 {
    let mut out = velocity * power.retain;
    out.x += away.x * constants::KNOCKBACK_HORIZONTAL * power.horizontal;
    out.z += away.y * constants::KNOCKBACK_HORIZONTAL * power.horizontal;
    out.y = (out.y + power.vertical * constants::KNOCKBACK_VERTICAL_SCALE).min(power.vertical_cap);
    out
}

/// Send `ActorEvent(event, data)` about `entity` to its viewers.
pub fn send_actor_event(world: &World, entity: Entity, event: EnumsActorEvent, data: i32) {
    let (Some(viewers), Some(runtime_id)) = (
        world.get::<ActorViewers>(entity),
        world.get::<RuntimeId>(entity),
    ) else {
        return;
    };
    let packet = McpePacket::from(ActorEventPacket {
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id.0 as u64,
        },
        event_id: event,
        data,
        fire_at_position: None,
    });
    for viewer in &viewers.viewers {
        if let Some(session) = world.get::<PlayerSession>(*viewer) {
            let _ = session.send(packet.clone());
        }
    }
}

/// System (exclusive): `minecraft:hurt_on_condition`. Every tick each
/// condition whose filter passes deals its `damage_per_tick` with its cause,
/// under the hurt rules and without knockback.
#[allow(clippy::type_complexity)]
pub fn hurt_on_condition(
    world: &mut World,
    mobs: &mut QueryState<(Entity, &HurtOnConditionConfig), (With<MobKind>, Without<Dead>)>,
    mut due: Local<Vec<(Entity, Arc<[HurtCondition]>)>>,
) {
    due.extend(
        mobs.iter(world)
            .map(|(entity, config)| (entity, Arc::clone(&config.conditions))),
    );
    for (entity, conditions) in due.drain(..) {
        for condition in conditions.iter() {
            // A vehicle breaks at once.
            if world.get_entity(entity).is_err() || world.get::<Dead>(entity).is_some() {
                break;
            }
            let passes = condition.filter.evaluate(&MobFacts {
                world,
                entity,
                other: None,
            });
            if passes && is_arrow_like(world, entity) {
                world.despawn(entity);
                break;
            }
            if passes {
                hurt_mob(
                    world,
                    entity,
                    Hit {
                        damage: condition.damage_per_tick as f32,
                        cause: condition.cause.unwrap_or(ActorDamageCause::None),
                        attacker: None,
                        by_player: false,
                        knockback_from: None,
                        knockback_power: KnockbackPower::DEFAULT,
                    },
                );
            }
        }
    }
}

/// Ticks until a mob's next `minecraft:damage_over_time` hurt.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DamageOverTimeClock(u32);

/// System (exclusive): `minecraft:damage_over_time`. A mob hurts itself
/// by `damage` with no cause and no knockback every `interval` ticks, the
/// first `interval` ticks after the component arrived (BDS 1.26.51: a vex
/// whose decay timer ran out took 1 every 20 ticks, cause `none`, and died
/// on its 14th hurt, `sweep.py vex --items decay`).
#[allow(clippy::type_complexity)]
pub fn damage_over_time(
    world: &mut World,
    mobs: &mut QueryState<
        (
            Entity,
            Ref<DamageOverTime>,
            Option<&mut DamageOverTimeClock>,
        ),
        (With<MobKind>, Without<Dead>),
    >,
    mut due: Local<Vec<(Entity, Option<u32>, Option<i32>)>>,
) {
    for (entity, config, clock) in mobs.iter_mut(world) {
        let left = match &clock {
            Some(clock) if !config.is_added() => clock.0,
            _ => config.interval_ticks,
        };
        let (next, hurt) = if left <= 1 {
            (config.interval_ticks, Some(config.damage))
        } else {
            (left - 1, None)
        };
        // The clock is inserted once and stepped in place after.
        let missing = match clock {
            Some(mut clock) => {
                clock.0 = next;
                None
            }
            None => Some(next),
        };
        if missing.is_some() || hurt.is_some() {
            due.push((entity, missing, hurt));
        }
    }
    for (entity, missing, hurt) in due.drain(..) {
        if let Some(left) = missing {
            world.entity_mut(entity).insert(DamageOverTimeClock(left));
        }
        if let Some(damage) = hurt {
            hurt_mob(
                world,
                entity,
                Hit {
                    damage: damage as f32,
                    cause: ActorDamageCause::None,
                    attacker: None,
                    by_player: false,
                    knockback_from: None,
                    knockback_power: KnockbackPower::DEFAULT,
                },
            );
        }
    }
}

#[cfg(test)]
mod measured_tests;

#[cfg(test)]
mod spear_tests;

#[cfg(test)]
mod tests;
