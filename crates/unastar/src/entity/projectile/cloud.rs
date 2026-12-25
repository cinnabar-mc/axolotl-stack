//! Area effect clouds (`on_hit.spawn_aoe_cloud`), left by lingering potions.
//!
//! Measured on BDS 1.26.51 (a lingering potion thrown at the thrower's feet,
//! `item_use/testdata/bds-lingering-cloud.jsonl`, and the clouds of
//! `bds-throwables.jsonl`, both replayed by the item use tests): the potion
//! breaks with `LevelEvent` 2002 in its colour, and the cloud appears in the
//! middle of the block space it broke in (one that broke on the floor at
//! x 6.21 left its cloud at 6.5) with the potion, its colour, the radius and
//! the duration in its actor data. An actor inside gets the potion at a quarter
//! of its drunk duration, first 6 ticks after the hit and then every
//! `reapplication_delay` ticks. Each use changes the radius by
//! `radius_on_use`, and a use that would leave no radius does not happen: a
//! cloud of radius 3 is used five times and stays, at 0.5, until its duration
//! is over.
//!
//! Not measured: how often the cloud looks for actors (every
//! [`CHECK_INTERVAL`] ticks fits the first use), how high it reaches
//! ([`CLOUD_REACH`]), what an instant effect does ([`INSTANT_SHARE`]) and
//! whether several actors in one look shrink it once each.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use tracing::warn;
use unastar_data::actor_components::body::{
    EffectDuration, ParticleType, SpawnAoECloudSubcomponentDefinition,
};
use unastar_data::actor_identifiers::ActorType;

use super::config::ProjectileError;
use super::potion::splash_colour;
use super::{ProjectileFlight, ProjectilePotion};
use crate::ecs::resources::TickCounter;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    ActiveEffect, EffectType, GameMode, Health, PhysicsBody, Player, Position, Rotation, Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::effects::{act_instant_splash, give_from_item};
use crate::entity::mob::constants::{
    PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH, POTION_SPLASH_LEVEL_EVENT,
};
use crate::entity::mob::net::sound::level_event;
use crate::entity::mob::state::Dead;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::server::game::client_packets::permissions::may_hurt;
use crate::server::game::item_use::food::potion_effects;

/// How far back along its flight a potion looks for the block space in front of
/// the face it broke on.
const BEFORE_FACE: f64 = 1.0e-3;
/// Ticks between two looks for actors inside.
const CHECK_INTERVAL: u64 = 5;
/// A drunk effect lasts this many times as long as the cloud's.
const DURATION_DIVISOR: u32 = 4;
/// The share of a drunk instant effect the cloud gives.
const INSTANT_SHARE: f64 = 0.5;
/// An actor is inside when its body reaches this close to the cloud's height.
const CLOUD_REACH: f64 = 0.5;
/// The particle (`mobspellambient`, the component's default) on the wire.
const CLOUD_PARTICLE: i32 = 35;

/// The most clouds one thrower has at a time; one more ends its oldest. More
/// than a whole inventory of potions leaves within a cloud's life, so only a
/// client that throws without end (creative) meets it.
const MOST_PER_THROWER: usize = 64;

/// `on_hit.spawn_aoe_cloud`, in ticks and blocks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloudRules {
    pub affect_owner: bool,
    pub duration: u32,
    /// A fixed potion instead of the projectile's own.
    pub potion: Option<i16>,
    pub radius: f32,
    /// Added to the radius by each use.
    pub radius_on_use: f32,
    pub reapplication_delay: u32,
}

pub(super) fn compile(
    b: SpawnAoECloudSubcomponentDefinition,
) -> Result<CloudRules, ProjectileError> {
    let EffectDuration::Int(seconds) = b.duration else {
        return Err(ProjectileError::Cloud("duration as text"));
    };
    if !matches!(b.particle, ParticleType::Mobspellambient) {
        return Err(ProjectileError::Cloud(
            "particle (only the lingering potion's was seen on the wire)",
        ));
    }
    Ok(CloudRules {
        affect_owner: b.affect_owner,
        duration: u32::try_from(seconds).unwrap_or(0).saturating_mul(20),
        potion: i16::try_from(b.potion).ok().filter(|potion| *potion >= 0),
        radius: b.radius,
        radius_on_use: b.radius_on_use,
        reapplication_delay: u32::try_from(b.reapplication_delay).unwrap_or(0),
    })
}

/// A live cloud.
#[derive(Component, Debug, Clone)]
#[component(storage = "SparseSet")]
pub struct AreaEffectCloud {
    rules: CloudRules,
    potion: i16,
    radius: f32,
    thrower: Option<Entity>,
    /// The age each actor inside may be affected again at.
    next_use: HashMap<Entity, u64>,
}

impl AreaEffectCloud {
    /// Whether one more use leaves a radius.
    fn usable(&self) -> bool {
        self.radius + self.rules.radius_on_use > 0.0
    }

    /// Whether a body with its feet at `feet`, `height` tall, is in the cloud
    /// at `centre`.
    fn holds(&self, centre: DVec3, feet: DVec3, height: f64) -> bool {
        let across = (feet - centre).with_y(0.0).length_squared();
        let radius = f64::from(self.radius);
        across <= radius * radius
            && feet.y <= centre.y + CLOUD_REACH
            && feet.y + height >= centre.y - CLOUD_REACH
    }
}

/// `LINGERING` on a thrown lingering potion (its BDS 1.26.51 `AddActor`).
pub(crate) fn mark_lingering(world: &mut World, projectile: Entity) {
    let mut entity = world.entity_mut(projectile);
    let Some(mut flags) = entity.get_mut::<ActorFlags>() else {
        return;
    };
    flags
        .update(actor_flags::LINGERING, true)
        .expect("catalogue flag index");
    let word = flags.snapshot().words()[0];
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_long(ids::RESERVED_0, word as i64);
    }
}

/// `spawn_aoe_cloud`: the potion breaks at `at` and leaves its cloud.
pub(super) fn leave(
    world: &mut World,
    projectile: Entity,
    owner: Option<Entity>,
    rules: CloudRules,
    at: DVec3,
) {
    let potion = rules.potion.unwrap_or_else(|| {
        world
            .get::<ProjectilePotion>(projectile)
            .map_or(0, |potion| potion.0)
    });
    let colour = splash_colour(potion);
    level_event(world, at, POTION_SPLASH_LEVEL_EVENT, colour);
    make_room(world, owner);
    let flight = world
        .get::<Velocity>(projectile)
        .map_or(DVec3::ZERO, |v| v.0.normalize_or_zero());
    let middle = (at - flight * BEFORE_FACE).floor() + DVec3::splat(0.5);
    // It faces the way the potion flew.
    let yaw = world.get::<Rotation>(projectile).map_or(0.0, |r| r.yaw);
    let cloud = match spawn_mob(
        world,
        ActorType::AreaEffectCloud.name(),
        middle,
        yaw,
        SpawnCause::Spawned,
    ) {
        Ok(cloud) => cloud,
        Err(error) => {
            warn!(%error, "A lingering potion could not leave its cloud");
            return;
        }
    };
    let mut entity = world.entity_mut(cloud);
    let mut word = 0;
    if let Some(mut flags) = entity.get_mut::<ActorFlags>() {
        flags
            .update(actor_flags::FIRE_IMMUNE, true)
            .expect("catalogue flag index");
        word = flags.snapshot().words()[0];
    }
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_long(ids::RESERVED_0, word as i64);
        metadata.set_int(ids::EFFECT_COLOR, colour);
        metadata.set_short(ids::AUX_VALUE_DATA, potion);
        // Its definition has no box: BDS sends an actor's default one.
        metadata.set_float(ids::RESERVED_053, PLAYER_BOX_WIDTH as f32);
        metadata.set_float(ids::RESERVED_054, PLAYER_BOX_HEIGHT as f32);
        metadata.set_float(ids::DATA_RADIUS, rules.radius);
        metadata.set_int(ids::DATA_PARTICLE, CLOUD_PARTICLE);
        metadata.set_int(
            ids::DATA_DURATION,
            i32::try_from(rules.duration).unwrap_or(i32::MAX),
        );
        // One use spread over the duration, growing: only the client reads it.
        metadata.set_float(
            ids::DATA_CHANGE_RATE,
            -rules.radius_on_use / rules.duration.max(1) as f32,
        );
        metadata.set_float(ids::DATA_CHANGE_ON_PICKUP, rules.radius_on_use);
        metadata.set_int(ids::DATA_PICKUP_COUNT, 0);
    }
    entity.insert(AreaEffectCloud {
        rules,
        potion,
        radius: rules.radius,
        thrower: owner,
        next_use: HashMap::new(),
    });
}

/// End `thrower`'s oldest cloud if it has [`MOST_PER_THROWER`].
fn make_room(world: &mut World, thrower: Option<Entity>) {
    let Some(thrower) = thrower else {
        return;
    };
    let mut clouds = world.query::<(Entity, &AreaEffectCloud, &ProjectileFlight)>();
    let left: Vec<(u64, Entity)> = clouds
        .iter(world)
        .filter(|(_, state, _)| state.thrower == Some(thrower))
        .map(|(cloud, _, flight)| (flight.launched_tick, cloud))
        .collect();
    if left.len() >= MOST_PER_THROWER
        && let Some((_, oldest)) = left.into_iter().min()
    {
        world.despawn(oldest);
    }
}

/// A body a cloud can affect: its feet and height.
type Body = (Entity, DVec3, f64);

/// Players and living mobs, for one look of the clouds due this tick.
type Players = (
    Entity,
    &'static Position,
    &'static Health,
    Option<&'static GameMode>,
);
type Mobs = (Entity, &'static Position, &'static PhysicsBody);
type LivingMobs = (With<MobKind>, With<Health>, Without<Dead>);

/// System (exclusive, after the projectiles flew): remove the clouds whose
/// duration is over and let the others affect the actors inside. The actors
/// are read once, and only in a tick some cloud looks for them.
pub fn tick_clouds(
    world: &mut World,
    clouds: &mut QueryState<(Entity, &AreaEffectCloud, &ProjectileFlight, &Position)>,
    players: &mut QueryState<Players, (With<Player>, Without<Dead>)>,
    mobs: &mut QueryState<Mobs, LivingMobs>,
    mut due: Local<Vec<(Entity, DVec3, u64)>>,
    mut over: Local<Vec<Entity>>,
    mut bodies: Local<Vec<Body>>,
) {
    let now = world.resource::<TickCounter>().current;
    for (cloud, state, flight, position) in clouds.iter(world) {
        // Its own first tick is the one after it appeared.
        let Some(age) = now.checked_sub(flight.launched_tick + 1) else {
            continue;
        };
        if age > u64::from(state.rules.duration) {
            over.push(cloud);
        } else if age > 0
            && age.is_multiple_of(CHECK_INTERVAL)
            && state.usable()
            && !potion_effects(state.potion).is_empty()
        {
            due.push((cloud, position.0, age));
        }
    }
    for cloud in over.drain(..) {
        world.despawn(cloud);
    }
    if due.is_empty() {
        return;
    }
    bodies.clear();
    for (player, eyes, health, mode) in players.iter(world) {
        if !health.is_dead() && mode != Some(&GameMode::Spectator) {
            let feet = eyes.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
            bodies.push((player, feet, PLAYER_BOX_HEIGHT));
        }
    }
    for (mob, feet, body) in mobs.iter(world) {
        bodies.push((mob, feet.0, body.height));
    }
    for (cloud, centre, age) in due.drain(..) {
        look(world, cloud, centre, age, &bodies);
    }
}

/// One look of `cloud`: every actor inside that is not waiting gets the
/// potion, as long as the radius lasts.
fn look(world: &mut World, cloud: Entity, centre: DVec3, age: u64, bodies: &[Body]) {
    let Some(mut state) = world.entity_mut(cloud).take::<AreaEffectCloud>() else {
        return;
    };
    let before = state.radius;
    // Only actors still waiting are remembered.
    state.next_use.retain(|_, next| *next > age);
    for &(actor, feet, height) in bodies {
        if !state.usable() {
            break;
        }
        if (!state.rules.affect_owner && state.thrower == Some(actor))
            || state.next_use.contains_key(&actor)
            || !state.holds(centre, feet, height)
            || state
                .thrower
                .is_some_and(|thrower| !may_hurt(world, thrower, actor))
        {
            continue;
        }
        affect(world, actor, state.potion);
        state
            .next_use
            .insert(actor, age + u64::from(state.rules.reapplication_delay));
        state.radius += state.rules.radius_on_use;
    }
    let mut entity = world.entity_mut(cloud);
    if state.radius != before
        && let Some(mut metadata) = entity.get_mut::<EntityMetadata>()
    {
        metadata.set_float(ids::DATA_RADIUS, state.radius);
    }
    entity.insert(state);
}

/// Give `actor` the cloud's share of `potion`.
fn affect(world: &mut World, actor: Entity, potion: i16) {
    for &(effect, amplifier, duration) in potion_effects(potion) {
        if matches!(
            effect,
            EffectType::INSTANT_HEALTH | EffectType::INSTANT_DAMAGE
        ) {
            act_instant_splash(world, actor, effect, amplifier, INSTANT_SHARE);
        } else {
            give_from_item(
                world,
                actor,
                effect,
                ActiveEffect::new(amplifier, duration / DURATION_DIVISOR),
            );
        }
    }
}
