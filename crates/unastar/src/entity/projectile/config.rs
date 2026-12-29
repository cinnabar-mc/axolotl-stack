//! Compiling `minecraft:projectile` into [`ProjectileRules`].

use std::borrow::Cow;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body::{
    self, EffectDuration, FilterSubject, ParticleType, ShouldBounce,
};
use unastar_data::actor_components::{ActorComponent, decode};
use unastar_data::actor_identifiers::ActorType;
use unastar_rules::filter::Filter;

use crate::entity::components::EffectType;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::MobArchetype;
use crate::entity::mob::components::common::{FilterError, filter as parse_filter, insert};
use crate::entity::mob::constants::{ICONCRACK_PARTICLE, TICKS_PER_SECOND};
use crate::registry::ItemRegistry;

/// Why a `minecraft:projectile` body cannot be compiled.
#[derive(Debug, Error)]
pub enum ProjectileError {
    #[error("projectile {0} is not implemented")]
    Unsupported(&'static str),
    #[error("on_hit {0} is not implemented")]
    OnHit(&'static str),
    #[error(
        "particle type {0:?} is not implemented; only iconcrack, snowballpoof and largeexplode have measured ids"
    )]
    Particle(ParticleType),
    #[error("{0} is not a native actor type")]
    ActorType(String),
    #[error("particle item {0} is not a vanilla item")]
    Item(String),
    #[error("on_spawn event {0} targets another actor; only the spawned actor is implemented")]
    OnSpawnTarget(String),
    #[error("filter: {0}")]
    Filter(#[from] FilterError),
    #[error("definition_event {0} targets another actor than the one it is fired on")]
    HitEventTarget(String),
    #[error("mob_effect {0:?} is not a known mob effect")]
    Effect(String),
    #[error("mob_effect {0} has a duration that is not a number of ticks")]
    EffectDuration(String),
    #[error("spawn_aoe_cloud {0} is not implemented")]
    Cloud(&'static str),
    #[error("spawn_chance spawns {0}, which is not a spawnable archetype")]
    SpawnDefinition(&'static str),
    #[error("spawn_chance on_spawn event {0} is not defined by {1}")]
    SpawnEvent(Arc<str>, &'static str),
    /// The body does not decode (the generated decoder's report).
    #[error("body: {0}")]
    Decode(String),
}

impl ComponentError for ProjectileError {}

/// `minecraft:projectile`.
#[derive(Component, Debug, Clone)]
pub struct ProjectileConfig(pub Arc<ProjectileRules>);

/// Where on its shooter a projectile starts, before its `offset`.
pub use unastar_data::actor_components::body::ProjectileAnchor as Anchor;

/// The compiled projectile behaviour.
#[derive(Debug)]
pub struct ProjectileRules {
    pub anchor: Anchor,
    pub power: f64,
    pub gravity: f64,
    pub inertia: f64,
    pub liquid_inertia: f64,
    /// Degrees added to the launch pitch, scaled by `cos(pitch)`.
    pub angle_offset: f32,
    /// Spawn offset from the thrower's eye; x/z turn with the thrower's yaw.
    pub offset: DVec3,
    pub multiple_targets: bool,
    pub ignored: Box<[ActorType]>,
    pub hit_sound: Option<Arc<str>>,
    pub hit_ground_sound: Option<Arc<str>>,
    pub impact_damage: Option<ImpactDamage>,
    pub particle: Option<ParticleOnHit>,
    pub remove_on_hit: bool,
    pub spawn_chance: Option<SpawnChance>,
    /// `on_hit.stick_in_ground`: stays where it hit a block, shaking for
    /// this many ticks.
    pub stick_in_ground: Option<u32>,
    /// `should_bounce` `if_no_damage_dealt`: an actor hit that deals no
    /// damage sends it back.
    pub bounce_without_damage: bool,
    /// `stop_on_hurt`: it drops away from an actor it hurt.
    pub stop_on_hurt: bool,
    /// `on_hit.grant_xp`: `(minXP, maxXP)` experience at the hit point.
    pub grant_xp: Option<(i32, i32)>,
    /// A mob shot's spread: `uncertainty_base - difficulty ×
    /// uncertainty_multiplier` (peaceful 0 … hard 3). Players' items set
    /// their own spread at launch.
    pub uncertainty_base: f32,
    pub uncertainty_multiplier: f32,
    /// `on_hit.arrow_effect`: a tipped arrow ([`super::ArrowPotion`]) gives
    /// an actor it hits its potion's effect.
    pub arrow_effect: bool,
    /// `thrown_potion_effect`: the projectile's potion (its aux value) is
    /// applied to the actors around the hit point.
    pub thrown_potion_effect: bool,
    /// `douse_fire`: a water potion puts out fire around the hit point.
    pub douse_fire: bool,
    /// `spawn_aoe_cloud`: a cloud of the projectile's potion stays
    /// ([`super::cloud`]).
    pub cloud: Option<super::cloud::CloudRules>,
    /// `teleport_owner`: the player who threw it lands where it hits
    /// ([`super::pearl`]).
    pub teleport_owner: bool,
    /// `wind_burst_on_hit`: its `minecraft:explode` goes off as a burst of
    /// wind ([`super::wind`]).
    pub wind_burst: bool,
    /// `reflect_on_hurt`: a player's hit sends it where the player looks
    /// (`super::reflect`), once it has flown this many ticks
    /// (`reflect_immunity`).
    pub reflects_after: Option<u64>,
    /// `is_dangerous`: the blue wither skull. One a player hits back flies at a block a
    /// tick (BDS 1.26.71, `tools/bds-sweep/technical/wither_cases.js`, `backs`).
    pub dangerous: bool,
    /// `homing`: it steers itself to the shooter's target
    /// ([`super::homing`]).
    pub homing: bool,
    /// `destroy_on_hurt`: a hit breaks it, with crit particles under
    /// `crit_particle_on_hurt`.
    pub destroy_on_hurt: bool,
    pub crit_particle_on_hurt: bool,
    /// Played by the shooter as it shoots.
    pub shoot_sound: Option<Arc<str>>,
    /// Ticks an actor it hurts burns (`on_fire_time`), when any of
    /// `catch_fire`, `on_hit.catch_fire` and `impact_damage.catch_fire` is
    /// set.
    pub ignites: Option<u64>,
    /// `on_hit.catch_fire`: it lights the block it hits.
    pub lights_blocks: Option<LightsBlocks>,
    /// `on_hit.definition_event`.
    pub hit_event: Option<HitEvent>,
    /// `on_hit.mob_effect`: given to an actor it hits.
    pub effects: Box<[HitEffect]>,
}

/// `on_hit.catch_fire` for blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightsBlocks {
    /// A mob's shot lights nothing while `mobGriefing` is off.
    pub affected_by_griefing: bool,
}

/// `on_hit.definition_event`: an event fired on the actors of a hit.
#[derive(Debug)]
pub struct HitEvent {
    pub event: Arc<str>,
    pub filter: Option<Filter>,
    pub on_projectile: bool,
    pub on_shooter: bool,
    pub on_target: bool,
}

/// One effect of `on_hit.mob_effect`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HitEffect {
    pub effect: EffectType,
    pub amplifier: u8,
    /// Ticks by difficulty (peaceful, easy, normal, hard); 0 gives nothing.
    pub ticks: [u32; 4],
}

/// `on_hit.impact_damage`.
#[derive(Debug, Clone)]
pub struct ImpactDamage {
    pub min: f32,
    pub max: f32,
    pub knockback: bool,
    pub destroy_on_hit: bool,
    pub destroy_requires_damage: bool,
    /// Without damage the hit does not name the attacker.
    pub last_hurt_requires_damage: bool,
    /// Damage per block-per-tick of speed instead of `min..=max` (arrows).
    pub power_multiplier: f32,
    /// Round speed damage up before the critical bonus.
    pub ceil_pre_critical: bool,
    /// Only this actor is damaged (e.g. snowballs hurt blazes); others are
    /// hit without damage.
    pub filter: Option<Arc<str>>,
    /// How a mob's shot varies its damage with the difficulty.
    pub difficulty_randomization: DifficultyRandomization,
}

/// `impact_damage.difficulty_randomization`.
pub use unastar_data::actor_components::body::ImpactDamageDifficultyRandomization as DifficultyRandomization;

/// `on_hit.particle_on_hit`.
#[derive(Debug)]
pub struct ParticleOnHit {
    pub count: u32,
    pub on_entity_hit: bool,
    pub on_other_hit: bool,
    /// Wire particle id.
    pub particle: i32,
    /// Icon items (network id) by filter on the projectile; the first match
    /// wins, else the item named like the projectile actor.
    pub items: Box<[(i32, Filter)]>,
}

/// `on_hit.spawn_chance`.
#[derive(Debug)]
pub struct SpawnChance {
    pub first_chance: f32,
    pub first_count: u32,
    pub second_chance: f32,
    pub second_count: u32,
    pub baby: bool,
    pub definition: ActorType,
    pub on_spawn: Box<[OnSpawn]>,
}

/// One `spawn_chance.on_spawn` trigger, fired on each spawned actor.
#[derive(Debug)]
pub struct OnSpawn {
    pub event: Arc<str>,
    /// `self` is the spawned actor, `other` the projectile.
    pub filter: Option<Filter>,
}

/// Register the `minecraft:projectile` component kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
    items: &Arc<ItemRegistry>,
) -> Result<(), DefinitionError> {
    let items = Arc::clone(items);
    insert(builder, move |b: body::Projectile| {
        compile(b, &items).map(|rules| ProjectileConfig(Arc::new(rules)))
    })
}

/// A name as the packs write it, with the `minecraft:` it may leave out (the
/// wind charges' `ignored_entities` do).
pub(crate) fn namespaced(name: &str) -> Cow<'_, str> {
    if name.contains(':') {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(format!("minecraft:{name}"))
    }
}

fn reject(unsupported: bool, what: &'static str) -> Result<(), ProjectileError> {
    if unsupported {
        Err(ProjectileError::Unsupported(what))
    } else {
        Ok(())
    }
}

fn compile(b: body::Projectile, items: &ItemRegistry) -> Result<ProjectileRules, ProjectileError> {
    // Fields with no effect on this server's projectiles: `isolated_physics`
    // only removes mob travel, which projectiles never have; `particle`,
    // `shoot_target` and `splash_range` only matter to the features rejected
    // below; how mobs react to an `is_dangerous` one (the blue wither skull) is
    // not implemented.
    // A player's throw starts at its eye whatever the anchor
    // (`super::launch`); a mob's shot reads it (`mob::combat::ranged`).
    reject(b.hit_nearest_passenger, "hit_nearest_passenger")?;
    reject(b.hit_water, "hit_water")?;
    reject(b.lightning, "lightning")?;
    reject(b.potion_effect != -1, "potion_effect")?;
    reject(
        !matches!(
            b.should_bounce,
            ShouldBounce::No | ShouldBounce::IfNoDamageDealt
        ),
        "should_bounce",
    )?;
    let ignored = b
        .ignored_entities
        .iter()
        .map(|name| {
            ActorType::from_name(&namespaced(name))
                .ok_or_else(|| ProjectileError::ActorType(name.clone()))
        })
        .collect::<Result<Box<[_]>, _>>()?;
    let offset = match b.offset {
        body::Vec3::Array([x, y, z]) => DVec3::new(f64::from(x), f64::from(y), f64::from(z)),
        body::Vec3::Vec3Object(v) => DVec3::new(f64::from(v.x), f64::from(v.y), f64::from(v.z)),
    };
    let offset = offset.clamp(
        DVec3::splat(-super::MAX_OFFSET),
        DVec3::splat(super::MAX_OFFSET),
    );
    let uncertainty = |value: f32| value.clamp(-super::MAX_UNCERTAINTY, super::MAX_UNCERTAINTY);
    let sound = |name: String| (!name.is_empty()).then(|| Arc::from(name.as_str()));
    let ticks = |seconds: f32| (seconds.max(0.0) * TICKS_PER_SECOND) as u64;
    let on_fire = ticks(b.on_fire_time);
    let mut rules = ProjectileRules {
        anchor: b.anchor,
        reflects_after: b.reflect_on_hurt.then(|| ticks(b.reflect_immunity)),
        dangerous: b.is_dangerous,
        homing: b.homing,
        destroy_on_hurt: b.destroy_on_hurt,
        crit_particle_on_hurt: b.crit_particle_on_hurt,
        shoot_sound: sound(b.shoot_sound),
        ignites: b.catch_fire.then_some(on_fire),
        lights_blocks: None,
        hit_event: None,
        effects: Box::default(),
        power: f64::from(b.power).clamp(-super::MAX_POWER, super::MAX_POWER),
        gravity: f64::from(b.gravity).clamp(-super::MAX_POWER, super::MAX_POWER),
        // The share of its speed it keeps each tick.
        inertia: f64::from(b.inertia).clamp(0.0, 1.0),
        liquid_inertia: f64::from(b.liquid_inertia).clamp(0.0, 1.0),
        angle_offset: b.angle_offset,
        offset,
        multiple_targets: b.multiple_targets,
        ignored,
        hit_sound: sound(b.hit_sound),
        hit_ground_sound: sound(b.hit_ground_sound),
        impact_damage: None,
        particle: None,
        remove_on_hit: false,
        spawn_chance: None,
        stick_in_ground: None,
        bounce_without_damage: b.should_bounce == ShouldBounce::IfNoDamageDealt,
        stop_on_hurt: b.stop_on_hurt,
        grant_xp: None,
        uncertainty_base: uncertainty(b.uncertainty_base),
        uncertainty_multiplier: uncertainty(b.uncertainty_multiplier),
        arrow_effect: false,
        thrown_potion_effect: false,
        douse_fire: false,
        cloud: None,
        teleport_owner: false,
        wind_burst: false,
    };
    let Some(on_hit) = b.on_hit else {
        return Ok(rules);
    };
    for (present, name) in [
        (on_hit.freeze_on_hit.is_some(), "freeze_on_hit"),
        (on_hit.hurt_owner.is_some(), "hurt_owner"),
        (on_hit.ignite.is_some(), "ignite"),
        (
            on_hit
                .thrown_potion_effect
                .as_ref()
                .is_some_and(|potion| potion.effect != -1),
            "thrown_potion_effect with a fixed effect",
        ),
    ] {
        if present {
            return Err(ProjectileError::OnHit(name));
        }
    }
    if let Some(fire) = on_hit.catch_fire {
        // The subcomponent's own `on_fire_time` defaults to 0: the
        // projectile's then counts (its published description).
        let own = ticks(fire.on_fire_time);
        rules.ignites = Some(if own > 0 { own } else { on_fire });
        rules.lights_blocks = Some(LightsBlocks {
            affected_by_griefing: fire.fire_affected_by_griefing,
        });
    }
    if on_hit
        .impact_damage
        .as_ref()
        .is_some_and(|impact| impact.catch_fire)
    {
        rules.ignites.get_or_insert(on_fire);
    }
    rules.hit_event = on_hit.definition_event.map(compile_hit_event).transpose()?;
    rules.effects = on_hit
        .mob_effect
        .map(|definition| definition.effects)
        .unwrap_or_default()
        .into_iter()
        .map(compile_hit_effect)
        .collect::<Result<_, _>>()?;
    rules.grant_xp = on_hit.grant_xp.map(|xp| (xp.min_xp, xp.max_xp));
    rules.impact_damage = on_hit.impact_damage.map(compile_impact).transpose()?;
    rules.particle = on_hit
        .particle_on_hit
        .map(|particle| compile_particle(particle, items))
        .transpose()?;
    rules.remove_on_hit = on_hit.remove_on_hit.is_some();
    rules.thrown_potion_effect = on_hit.thrown_potion_effect.is_some();
    rules.douse_fire = on_hit.douse_fire.is_some();
    rules.cloud = on_hit
        .spawn_aoe_cloud
        .map(super::cloud::compile)
        .transpose()?;
    rules.teleport_owner = on_hit.teleport_owner.is_some();
    rules.wind_burst = on_hit.wind_burst_on_hit.is_some();
    // Tipped arrows only: a player's from its inventory, a mob's by its
    // `minecraft:shooter`.
    rules.arrow_effect = on_hit.arrow_effect.is_some();
    rules.stick_in_ground = on_hit
        .stick_in_ground
        .map(|stick| (stick.shake_time * 20.0).round().max(0.0) as u32);
    rules.spawn_chance = on_hit.spawn_chance.map(compile_spawn_chance).transpose()?;
    Ok(rules)
}

fn compile_impact(
    b: body::ImpactDamageSubcomponentDefinition,
) -> Result<ImpactDamage, ProjectileError> {
    // Shield blocking and critical hits do not exist for this server's
    // targets, so `apply_knockback_to_blocking_targets` and the critical
    // damage clamps never apply.
    reject(b.channeling, "impact_damage channeling")?;
    reject(
        b.difficulty_randomization == DifficultyRandomization::Additive,
        "impact_damage additive difficulty_randomization",
    )?;
    Ok(ImpactDamage {
        difficulty_randomization: b.difficulty_randomization,
        min: b.damage.min,
        max: b.damage.max.max(b.damage.min),
        knockback: b.knockback,
        destroy_on_hit: b.destroy_on_hit,
        destroy_requires_damage: b.destroy_on_hit_requires_damage,
        last_hurt_requires_damage: b.set_last_hurt_requires_damage,
        power_multiplier: b.power_multiplier,
        ceil_pre_critical: b.ceil_pre_critical_damage,
        filter: (!b.filter.is_empty()).then(|| Arc::from(&*namespaced(&b.filter))),
    })
}

fn compile_hit_event(
    b: body::ActorDefinitionEventSubcomponentDefinition,
) -> Result<HitEvent, ProjectileError> {
    if b.affect_splash_area {
        return Err(ProjectileError::OnHit(
            "definition_event affect_splash_area",
        ));
    }
    if b.event_trigger.target != FilterSubject::SelfValue {
        return Err(ProjectileError::HitEventTarget(b.event_trigger.event));
    }
    Ok(HitEvent {
        event: Arc::from(b.event_trigger.event.as_str()),
        filter: b
            .event_trigger
            .filters
            .as_ref()
            .map(parse_filter)
            .transpose()?,
        on_projectile: b.affect_projectile,
        on_shooter: b.affect_shooter,
        on_target: b.affect_target,
    })
}

fn compile_hit_effect(b: body::MobEffectInstance) -> Result<HitEffect, ProjectileError> {
    let effect = EffectType::from_name(&b.effect)
        .ok_or_else(|| ProjectileError::Effect(b.effect.clone()))?;
    let ticks = |duration: &Option<EffectDuration>| match duration {
        None => Ok(0),
        Some(EffectDuration::Int(ticks)) => Ok(u32::try_from(*ticks).unwrap_or(0)),
        Some(EffectDuration::String(_)) => Err(ProjectileError::EffectDuration(b.effect.clone())),
    };
    Ok(HitEffect {
        effect,
        amplifier: b.amplifier.clamp(0, i32::from(u8::MAX)) as u8,
        ticks: [
            0,
            ticks(&b.durationeasy)?,
            ticks(&b.durationnormal)?,
            ticks(&b.durationhard)?,
        ],
    })
}

fn compile_particle(
    b: body::ParticleOnHitSubcomponentDefinition,
    items: &ItemRegistry,
) -> Result<ParticleOnHit, ProjectileError> {
    let particle = match b.particle_type {
        ParticleType::Iconcrack => ICONCRACK_PARTICLE,
        ParticleType::Snowballpoof => crate::entity::mob::constants::SNOWBALLPOOF_PARTICLE,
        ParticleType::Largeexplode => crate::entity::mob::constants::LARGEEXPLODE_PARTICLE,
        other => return Err(ProjectileError::Particle(other)),
    };
    let items = b
        .particle_item_name
        .unwrap_or_default()
        .iter()
        .map(|(name, filter)| {
            let identifier = namespaced(name);
            let item = items
                .get_by_name(&identifier)
                .ok_or_else(|| ProjectileError::Item(identifier.to_string()))?;
            let filter = parse_filter(filter)?;
            Ok::<_, ProjectileError>((item.network_id(), filter))
        })
        .collect::<Result<Box<[_]>, _>>()?;
    Ok(ParticleOnHit {
        count: b.num_particles.max(0) as u32,
        on_entity_hit: b.on_entity_hit,
        on_other_hit: b.on_other_hit,
        particle,
        items,
    })
}

fn compile_spawn_chance(
    b: body::SpawnChanceSubcomponentDefinition,
) -> Result<SpawnChance, ProjectileError> {
    let definition = ActorType::from_name(&b.spawn_definition)
        .ok_or_else(|| ProjectileError::ActorType(b.spawn_definition.clone()))?;
    let on_spawn = b
        .on_spawn
        .into_iter()
        .filter(|trigger| !trigger.event.is_empty())
        .map(|trigger| {
            if trigger.target != FilterSubject::SelfValue {
                return Err(ProjectileError::OnSpawnTarget(trigger.event));
            }
            Ok(OnSpawn {
                event: Arc::from(trigger.event.as_str()),
                filter: trigger.filters.as_ref().map(parse_filter).transpose()?,
            })
        })
        .collect::<Result<Box<[_]>, _>>()?;
    Ok(SpawnChance {
        first_chance: b.first_spawn_chance,
        first_count: b.first_spawn_count.max(0) as u32,
        second_chance: b.second_spawn_chance,
        second_count: b.second_spawn_count.max(0) as u32,
        baby: b.spawn_baby,
        definition,
        on_spawn,
    })
}

/// Startup check, once every archetype is compiled: what a projectile's
/// `spawn_chance` spawns must be spawnable and define its `on_spawn` events.
pub(crate) fn check_spawns(
    archetype: &MobArchetype,
    items: &ItemRegistry,
    get: impl Fn(&str) -> Option<Arc<MobArchetype>>,
) -> Result<(), ProjectileError> {
    let Some(body) = archetype
        .source
        .components
        .get(ActorComponent::Projectile.name())
    else {
        return Ok(());
    };
    let rules = decode::<body::Projectile>(body)
        .map_err(ProjectileError::Decode)
        .and_then(|body| compile(body, items))?;
    let Some(spawn) = rules.spawn_chance else {
        return Ok(());
    };
    let name = spawn.definition.name();
    let target = get(name).ok_or(ProjectileError::SpawnDefinition(name))?;
    for trigger in spawn.on_spawn.iter() {
        if target.events.event(&trigger.event).is_none() {
            return Err(ProjectileError::SpawnEvent(
                Arc::clone(&trigger.event),
                name,
            ));
        }
    }
    Ok(())
}
