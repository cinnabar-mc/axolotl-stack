//! The `on_hit` effects of a projectile hit.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;
use tracing::warn;
use unastar_data::actor_components::body::ActorDamageCause;

use super::config::{ImpactDamage, ParticleOnHit, ProjectileRules, SpawnChance};
use super::enchanted::{self, ArrowEnchants};
use super::flight::Target;
use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, Health, Player, Rotation};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::mob::combat::{Hit, HurtTimer, enchant, knockback_power_of, on_hurt};
use crate::entity::mob::constants::{
    DEFAULT_POTION_COLOUR_ARGB, ICONCRACK_ITEM_SHIFT, POTION_SPLASH_LEVEL_EVENT,
    PROJECTILE_PARTICLE_LEVEL_EVENT, SHOT_DAMAGE_PER_DIFFICULTY, SHOT_DAMAGE_SPREAD,
    TIPPED_ARROW_DURATION_DIVISOR,
};
use crate::entity::mob::events::{MobFacts, fire_event};
use crate::entity::mob::net::sound::{level_event, queue_synced_sound};
use crate::entity::mob::{MobKind, MobRegistry, SpawnCause, derive_entity, spawn_mob};
use crate::entity::systems::physics::collect_block_boxes;
use crate::entity::xp_orb::spawn_experience;
use crate::registry::collision::Aabb;
use crate::server::game::client_packets::permissions::may_hurt;
use crate::server::game::types::ItemRegistryResource;

/// Run the `on_hit` effects of one hit at `at` (where the flight segment
/// starting at `origin` meets the target); returns whether the projectile
/// is removed.
pub(super) fn on_hit(
    world: &mut World,
    projectile: Entity,
    owner: Option<Entity>,
    rules: &ProjectileRules,
    origin: DVec3,
    at: DVec3,
    target: Target,
) -> bool {
    let mut removed = false;
    let broke = target == Target::Block
        && (super::breaks::strike(world, projectile, at)
            || super::breaks::prime(world, projectile, owner, at));
    if target == Target::Block && !broke {
        super::breaks::touch(world, projectile, at, at - origin);
    }
    if let (Target::Block, Some(lights)) = (target, rules.lights_blocks) {
        super::incendiary::light_block(world, projectile, lights, at, at - origin);
    }
    if rules.douse_fire {
        super::potion::douse_fire(world, projectile, at);
    }
    if let Some(range) = rules.grant_xp {
        grant_xp(world, range, at);
    }
    if let (Target::Actor(actor), Some(impact)) = (target, &rules.impact_damage) {
        // Knockback pushes away from where the projectile flew from this
        // tick.
        let (destroyed, applied) = impact_damage(world, projectile, owner, impact, origin, actor);
        removed |= destroyed;
        if !destroyed {
            rebound(world, projectile, rules, applied);
        }
        if let Some(ticks) = rules.ignites
            && applied > 0.0
        {
            super::incendiary::ignite(world, actor, ticks);
        }
    }
    if let Target::Actor(actor) = target
        && !rules.effects.is_empty()
        && owner.is_none_or(|owner| may_hurt(world, owner, actor))
    {
        super::incendiary::give_effects(world, rules, actor);
    }
    if let Target::Actor(actor) = target
        && rules.arrow_effect
        && owner.is_none_or(|owner| may_hurt(world, owner, actor))
        && let Some(potion) = world.get::<super::ArrowPotion>(projectile).copied()
    {
        arrow_effect(world, potion, actor);
    }
    // Where the block broke there is nothing to stick in: it flies on.
    if let (Target::Block, Some(shake)) = (target, rules.stick_in_ground)
        && !broke
    {
        stick(world, projectile, at, shake);
    }
    if let Some(particle) = &rules.particle {
        emit_particles(world, projectile, particle, at, target);
    }
    removed |= rules.remove_on_hit;
    if let Some(cloud) = rules.cloud {
        super::cloud::leave(world, projectile, owner, cloud, at);
    }
    if let Some(spawn) = &rules.spawn_chance {
        spawn_on_hit(world, projectile, spawn, at);
    }
    if rules.teleport_owner {
        super::pearl::teleport_owner(world, projectile, at);
    }
    if rules.thrown_potion_effect {
        super::potion::splash(world, projectile, owner, at, target);
    }
    if rules.wind_burst {
        super::wind::burst(world, projectile, owner, at);
        removed = true;
    }
    let sound = match target {
        Target::Actor(actor) => rules
            .hit_sound
            .as_ref()
            .filter(|_| world.get::<GameMode>(actor) != Some(&GameMode::Creative)),
        Target::Block => rules.hit_ground_sound.as_ref().or(rules.hit_sound.as_ref()),
    };
    // Not attributed to the projectile (no actor identifier, unique id -1)
    // and sent on the next tick, as BDS 1.26.51 sends an xp bottle's
    // `glass`. A projectile without a hit sound hitting a block sends the
    // sound `undefined` (throwables capture: snowballs and eggs on the
    // floor).
    match (sound, target) {
        (Some(sound), _) => queue_synced_sound(world, None, at, sound, -1),
        (None, Target::Block) => queue_synced_sound(world, None, at, "undefined", -1),
        (None, Target::Actor(_)) => {}
    }
    super::trident::landed(world, projectile, rules, (origin, at), target);
    if let Some(event) = &rules.hit_event {
        removed |= super::incendiary::hit_event(world, projectile, owner, event, at, target);
    }
    removed
}

/// `arrow_effect`: a tipped arrow gives the actor it hit its potion's
/// effect (its potion's, for an eighth of the time: [`TIPPED_ARROW_DURATION_DIVISOR`]), hurt or not
/// (BDS 1.26.51: a player under Resistance V got it from 0-damage hits).
fn arrow_effect(world: &mut World, potion: super::ArrowPotion, actor: Entity) {
    if world
        .get::<GameMode>(actor)
        .is_some_and(|mode| matches!(mode, GameMode::Creative | GameMode::Spectator))
    {
        return;
    }
    for &(effect, amplifier, duration) in tipped_arrow_effects(potion) {
        crate::entity::effects::give(
            world,
            actor,
            effect,
            crate::entity::components::ActiveEffect::new(
                amplifier,
                duration / TIPPED_ARROW_DURATION_DIVISOR,
            ),
        );
    }
}

/// The potion effects of a tipped arrow: its aux value is the potion's
/// data value plus one; aux 0 (a plain arrow) has none.
fn tipped_arrow_effects(
    potion: super::ArrowPotion,
) -> &'static [(crate::entity::components::EffectType, u8, u32)] {
    match potion.0.checked_sub(1) {
        Some(data) => crate::server::game::item_use::food::potion_effects(i16::from(data)),
        None => &[],
    }
}

/// `grant_xp`: the potion-splash level event in the default potion colour
/// at the hit, then `minXP + random(maxXP − minXP)` experience as orbs
/// there (`maxXP` itself is never granted; just `minXP` unless `maxXP` is
/// above it).
fn grant_xp(world: &mut World, (min, max): (i32, i32), at: DVec3) {
    level_event(
        world,
        at,
        POTION_SPLASH_LEVEL_EVENT,
        DEFAULT_POTION_COLOUR_ARGB,
    );
    // In i64: pack data may span the whole i32 range.
    let (min, max) = (i64::from(min), i64::from(max));
    let amount = if max > min {
        min + world
            .get_resource_or_init::<EntityRandom>()
            .0
            .gen_range(0..max - min)
    } else {
        min
    };
    if let Ok(amount) = u32::try_from(amount)
        && amount > 0
    {
        spawn_experience(world, at, amount);
    }
}

/// `impact_damage` on a hit actor: whether it destroys the projectile, and
/// the health removed.
///
/// Speed damage (`power_multiplier`, arrows) is the projectile's speed
/// times the multiplier (for `difficulty_randomization: multiplicative`,
/// a mob's arrows, scaled by `1 + SHOT_DAMAGE_PER_DIFFICULTY × difficulty`
/// and a uniform draw within ±`SHOT_DAMAGE_SPREAD`), rounded up when
/// `ceil_pre_critical_damage`, plus
/// for a critical shot a random bonus of up to half that plus one
/// (public reference; recorded as unmeasured in `docs/quirks/bds.md`).
/// Power raises the speed damage before it is rounded up; a hit that hurts
/// may set the target alight (Flame) and let the arrow through (Piercing).
fn impact_damage(
    world: &mut World,
    projectile: Entity,
    owner: Option<Entity>,
    impact: &ImpactDamage,
    at: DVec3,
    actor: Entity,
) -> (bool, f32) {
    if world.get::<MobKind>(actor).is_none() && world.get::<Player>(actor).is_none() {
        return (false, 0.0);
    }
    let enchants = world.get::<ArrowEnchants>(projectile).cloned();
    let filtered_out = impact.filter.as_deref().is_some_and(|wanted| {
        world
            .get::<MobKind>(actor)
            .is_none_or(|kind| kind.0.identifier.as_ref() != wanted)
    });
    let damage = if filtered_out {
        0.0
    } else if impact.power_multiplier > 0.0 {
        let speed = world
            .get::<crate::entity::components::Velocity>(projectile)
            .map_or(0.0, |v| v.0.length() as f32);
        let difficulty = world
            .get_resource::<crate::world::rules::Difficulty>()
            .copied()
            .unwrap_or_default();
        let draw = if impact.difficulty_randomization
            == super::config::DifficultyRandomization::Multiplicative
        {
            world
                .get_resource_or_init::<EntityRandom>()
                .0
                .gen_range(-SHOT_DAMAGE_SPREAD..SHOT_DAMAGE_SPREAD)
        } else {
            0.0
        };
        let multiplier = speed_damage_multiplier(impact, difficulty, draw);
        let mut damage =
            speed * multiplier * enchants.as_ref().map_or(1.0, ArrowEnchants::damage_factor);
        if impact.ceil_pre_critical {
            damage = damage.ceil();
        }
        if world
            .get::<super::ProjectileFlight>(projectile)
            .is_some_and(|flight| flight.critical)
        {
            let bonus = (damage / 2.0) as i32 + 2;
            damage += world
                .get_resource_or_init::<EntityRandom>()
                .0
                .gen_range(0..bonus) as f32;
        }
        damage
    } else if impact.max > impact.min {
        world
            .get_resource_or_init::<EntityRandom>()
            .0
            .gen_range(impact.min..=impact.max)
    } else {
        impact.min
    };
    let damage = damage + super::trident::bonus(world, projectile, actor);
    let owner = owner.filter(|owner| world.get_entity(*owner).is_ok());
    // A player who may not hit this actor does not hurt it from afar either.
    if owner.is_some_and(|owner| !may_hurt(world, owner, actor)) {
        return (false, 0.0);
    }
    // What a kill's loot may ask for besides the killer (`damaged_by_entity`).
    if let Some(actor_type) = world
        .get::<MobKind>(projectile)
        .map(|kind| kind.0.actor_type)
    {
        let tick = world
            .resource::<crate::ecs::resources::TickCounter>()
            .current;
        world
            .entity_mut(actor)
            .insert(crate::entity::mob::state::StruckBy {
                tick,
                actor_type,
                projectile,
            });
    }
    let names_attacker = damage > 0.0 || !impact.last_hurt_requires_damage;
    let attacker = owner.filter(|_| names_attacker);
    let hit = Hit {
        damage,
        cause: ActorDamageCause::Projectile,
        attacker,
        by_player: attacker.is_some_and(|owner| world.get::<Player>(owner).is_some()),
        knockback_from: impact.knockback.then_some(at),
        knockback_power: knockback_power_of(world, projectile, actor),
    };
    // Players take hits through the player hurt path (game mode, armour,
    // death); mobs through the mob one.
    let weapon = enchants
        .as_ref()
        .map_or_else(Default::default, ArrowEnchants::hit);
    let timer = world.get::<HurtTimer>(actor).copied();
    let applied = enchant::deal(world, actor, hit, weapon);
    // A player's throw without damage is still a player's hit to `on_hurt` (BDS 1.26.71: a
    // snowball at a pillager, an egg at either, `mob/ai/testdata/bds-1.26.71-hurts.json`).
    // Provisional: that it changes neither who gets the kill nor whom the mob turns on is
    // the vanilla pack's default (`set_last_hurt_requires_damage`), not measured on BDS.
    // A new timer tells that it landed; one that died of it fires nothing, as in `hurt_mob`.
    if let Some(player) = owner
        .filter(|_| !names_attacker)
        .filter(|owner| world.get::<Player>(*owner).is_some())
        && world.get::<HurtTimer>(actor).copied() != timer
        && world
            .get::<Health>(actor)
            .is_some_and(|health| !health.is_dead())
    {
        let thrown = Hit {
            attacker: Some(player),
            by_player: true,
            ..hit
        };
        on_hurt::fire(world, actor, &thrown);
    }
    if applied > 0.0 {
        if enchants.is_some_and(|enchants| enchants.flame) {
            enchant::ignite(world, actor, enchanted::FLAME_TICKS);
        }
        if enchanted::pierces(world, projectile, actor) {
            return (false, applied);
        }
    }
    (
        impact.destroy_on_hit && (applied > 0.0 || !impact.destroy_requires_damage),
        applied,
    )
}

/// The speed damage multiplier: `power_multiplier`, for
/// `difficulty_randomization: multiplicative` scaled by `1 +
/// SHOT_DAMAGE_PER_DIFFICULTY × difficulty + draw` (`draw` uniform within
/// ±`SHOT_DAMAGE_SPREAD`).
pub(crate) fn speed_damage_multiplier(
    impact: &ImpactDamage,
    difficulty: crate::world::rules::Difficulty,
    draw: f32,
) -> f32 {
    if impact.difficulty_randomization != super::config::DifficultyRandomization::Multiplicative {
        return impact.power_multiplier;
    }
    impact.power_multiplier
        * (1.0 + SHOT_DAMAGE_PER_DIFFICULTY * f32::from(difficulty as u8) + draw)
}

/// A projectile that hit an actor without being destroyed: one that dealt
/// no damage bounces back (`should_bounce`), one that hurt drops away
/// (`stop_on_hurt`, tridents).
fn rebound(world: &mut World, projectile: Entity, rules: &ProjectileRules, applied: f32) {
    let Some(mut velocity) = world.get_mut::<crate::entity::components::Velocity>(projectile)
    else {
        return;
    };
    if applied <= 0.0 && rules.bounce_without_damage {
        velocity.0 *= -0.1;
    } else if applied > 0.0 && rules.stop_on_hurt {
        velocity.0 *= DVec3::new(-0.01, -0.1, -0.01);
    }
}

/// `stick_in_ground`: stop at the hit point and shake for `shake` ticks
/// (`ActorEvent` 39 with the shake time, as BDS sends for arrows). From the
/// tick of the hit the projectile is on the ground with no motion (BDS
/// 1.26.51: falling and dispensed arrows stop exactly where their flight met
/// the block, to 1e-6, grounded, and send one zero `SetActorMotion`).
fn stick(world: &mut World, projectile: Entity, at: DVec3, shake: u32) {
    let now = world
        .resource::<crate::ecs::resources::TickCounter>()
        .current;
    world.entity_mut(projectile).insert((
        super::Stuck { since: now },
        crate::entity::components::Position(at),
        crate::entity::components::Velocity(DVec3::ZERO),
        crate::entity::components::OnGround(true),
    ));
    crate::entity::mob::combat::send_actor_event(
        world,
        projectile,
        jolyne::valentine::types::EnumsActorEvent::Shake,
        i32::try_from(shake).unwrap_or(i32::MAX),
    );
}

fn emit_particles(
    world: &World,
    projectile: Entity,
    particle: &ParticleOnHit,
    at: DVec3,
    target: Target,
) {
    let wanted = match target {
        Target::Actor(_) => particle.on_entity_hit,
        Target::Block => particle.on_other_hit,
    };
    if !wanted || particle.count == 0 {
        return;
    }
    let facts = MobFacts {
        world,
        entity: projectile,
        other: None,
    };
    let item = particle
        .items
        .iter()
        .find(|(_, filter)| filter.evaluate(&facts))
        .map(|(item, _)| *item)
        .or_else(|| {
            let kind = world.get::<MobKind>(projectile)?;
            world
                .resource::<ItemRegistryResource>()
                .0
                .get_by_name(&kind.0.identifier)
                .map(|item| item.network_id())
        })
        .unwrap_or(0);
    // Only the item-crack particle names an item.
    let data = if particle.particle == crate::entity::mob::constants::ICONCRACK_PARTICLE {
        particle.particle | (item << ICONCRACK_ITEM_SHIFT)
    } else {
        particle.particle
    };
    for _ in 0..particle.count {
        level_event(world, at, PROJECTILE_PARTICLE_LEVEL_EVENT, data);
    }
}

/// How many actors one `spawn_chance` roll spawns.
pub(crate) fn spawn_count(spawn: &SpawnChance, rng: &mut impl Rng) -> u32 {
    if rng.r#gen::<f32>() > spawn.first_chance {
        return 0;
    }
    if rng.r#gen::<f32>() <= spawn.second_chance {
        spawn.second_count
    } else {
        spawn.first_count
    }
}

fn spawn_on_hit(world: &mut World, projectile: Entity, spawn: &SpawnChance, at: DVec3) {
    let count = spawn_count(spawn, &mut world.get_resource_or_init::<EntityRandom>().0);
    if count == 0 {
        return;
    }
    let mut feet = at;
    let mut boxes = Vec::new();
    collect_block_boxes(
        world,
        Aabb::new(at, at).inflate(DVec3::splat(1e-7)),
        &mut boxes,
    );
    if let Some(top) = boxes
        .iter()
        .filter(|b| (b.min.cmple(at) & at.cmplt(b.max)).all())
        .map(|b| b.max.y)
        .reduce(f64::max)
    {
        feet.y = top;
    }
    let yaw = world.get::<Rotation>(projectile).map_or(0.0, |r| r.yaw);
    let cause = if spawn.baby {
        SpawnCause::Born
    } else {
        SpawnCause::Spawned
    };
    let Some(archetype) = world
        .get_resource::<MobRegistry>()
        .and_then(|registry| registry.get(spawn.definition.name()))
        .map(Arc::clone)
    else {
        return;
    };
    for _ in 0..count {
        let spawned = match spawn_mob(world, &archetype.identifier, feet, yaw, cause) {
            Ok(spawned) => spawned,
            Err(error) => {
                warn!(%error, "spawn_chance could not spawn");
                return;
            }
        };
        for trigger in spawn.on_spawn.iter() {
            let passes = trigger.filter.as_ref().is_none_or(|filter| {
                filter.evaluate(&MobFacts {
                    world,
                    entity: spawned,
                    other: Some(projectile),
                })
            });
            let Some(event) = passes
                .then(|| archetype.events.event(&trigger.event))
                .flatten()
            else {
                continue;
            };
            if let Err(error) = fire_event(world, spawned, &event, Some(projectile)) {
                warn!(%error, event = %trigger.event, "spawn_chance on_spawn event failed");
            }
        }
        apply_pending_definitions(world);
        derive_entity(world, spawned);
    }
}
