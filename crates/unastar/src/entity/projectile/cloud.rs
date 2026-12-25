//! Area effect clouds (`on_hit.spawn_aoe_cloud`), left by lingering potions, and
//! by the ender dragon's fireballs and breath.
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
//!
//! No capture shows a dragon's cloud. It is taken to be the same actor with
//! another particle, without the splash of a potion, and an empty bottle used near
//! it takes some of its breath ([`bottle`]).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use tracing::warn;
use unastar_data::actor_components::body::{
    EffectDuration, ParticleType, SpawnAoECloudSubcomponentDefinition,
};
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::{NBTTag, tag};

use super::config::ProjectileError;
use super::potion::{may_give, splash_colour};
use super::{OwnerKind, ProjectileFlight, ProjectilePotion, own};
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
use crate::entity::mob::net::sound::{level_event, play_level_sound};
use crate::entity::mob::state::Dead;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::server::game::item_use::food::potion_effects;
use crate::world::rules::GameRules;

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
/// The particles `mobspellambient`, the component's default, and `dragonbreath` as
/// the public protocol documentation numbers them; BDS was seen to send the first.
const CLOUD_PARTICLE: i32 = 35;
const BREATH_PARTICLE: i32 = 49;
/// The potion of a dragon's breath: harming, as its fireball's cloud names it.
const BREATH_POTION: i16 = 23;
/// Ticks until its breath hurts an actor inside again (the fireball's cloud's).
const BREATH_DELAY: u32 = 20;
/// How far from a player a cloud may be for their bottle, and what a bottle takes
/// off its radius. Provisional: Java Edition's.
const BOTTLE_REACH: f64 = 2.0;
const BOTTLED: f32 = 0.5;
const BOTTLE_SOUND: &str = "bottle.dragonbreath";

/// The widest cloud a record may ask for: twice the dragon's.
const MOST_RADIUS: f32 = 16.0;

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
    /// A dragon's breath, by its particle: it shows no potion and can be bottled.
    pub breath: bool,
}

/// The cloud a perched dragon breathes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Breath {
    pub radius: f32,
    pub ticks: u32,
    /// ARGB.
    pub colour: i32,
}

pub(super) fn compile(
    b: SpawnAoECloudSubcomponentDefinition,
) -> Result<CloudRules, ProjectileError> {
    let EffectDuration::Int(seconds) = b.duration else {
        return Err(ProjectileError::Cloud("duration as text"));
    };
    let breath = match b.particle {
        ParticleType::Mobspellambient => false,
        ParticleType::Dragonbreath => true,
        _ => {
            return Err(ProjectileError::Cloud(
                "particle other than mobspellambient and dragonbreath",
            ));
        }
    };
    Ok(CloudRules {
        affect_owner: b.affect_owner,
        duration: u32::try_from(seconds).unwrap_or(0).saturating_mul(20),
        potion: i16::try_from(b.potion).ok().filter(|potion| *potion >= 0),
        radius: b.radius,
        radius_on_use: b.radius_on_use,
        reapplication_delay: u32::try_from(b.reapplication_delay).unwrap_or(0),
        breath,
    })
}

/// A live cloud.
#[derive(Component, Debug, Clone)]
#[component(storage = "SparseSet")]
pub struct AreaEffectCloud {
    rules: CloudRules,
    potion: i16,
    radius: f32,
    /// ARGB.
    colour: i32,
    /// Bottles filled from it.
    bottled: i32,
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
    let flight = world
        .get::<Velocity>(projectile)
        .map_or(DVec3::ZERO, |v| v.0.normalize_or_zero());
    let middle = (at - flight * BEFORE_FACE).floor() + DVec3::splat(0.5);
    // It faces the way the potion flew.
    let yaw = world.get::<Rotation>(projectile).map_or(0.0, |r| r.yaw);
    spread(world, owner, rules, (potion, colour), middle, yaw);
}

/// A perched `dragon` breathes a cloud onto the ground at `at`.
pub(crate) fn breathe(world: &mut World, dragon: Entity, at: DVec3, breath: &Breath) {
    let rules = CloudRules {
        affect_owner: false,
        duration: breath.ticks,
        potion: Some(BREATH_POTION),
        radius: breath.radius,
        radius_on_use: 0.0,
        reapplication_delay: BREATH_DELAY,
        breath: true,
    };
    let looks = (BREATH_POTION, breath.colour);
    spread(world, Some(dragon), rules, looks, at, 0.0);
}

/// A new cloud of `owner`'s at `at`.
fn spread(
    world: &mut World,
    owner: Option<Entity>,
    rules: CloudRules,
    (potion, colour): (i16, i32),
    at: DVec3,
    yaw: f32,
) {
    make_room(world, owner);
    let name = ActorType::AreaEffectCloud.name();
    let cloud = match spawn_mob(world, name, at, yaw, SpawnCause::Spawned) {
        Ok(cloud) => cloud,
        Err(error) => {
            warn!(%error, "A cloud could not appear");
            return;
        }
    };
    let state = AreaEffectCloud {
        rules,
        potion,
        radius: rules.radius,
        colour,
        bottled: 0,
        next_use: HashMap::new(),
    };
    show(world, cloud, state);
    if let Some(owner) = owner {
        own(world, cloud, owner);
    }
}

/// `cloud`, which was just made, is what `state` says.
fn show(world: &mut World, cloud: Entity, state: AreaEffectCloud) {
    let rules = state.rules;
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
        metadata.set_int(ids::EFFECT_COLOR, state.colour);
        metadata.set_short(ids::AUX_VALUE_DATA, state.potion);
        // Its definition has no box: BDS sends an actor's default one.
        metadata.set_float(ids::RESERVED_053, PLAYER_BOX_WIDTH as f32);
        metadata.set_float(ids::RESERVED_054, PLAYER_BOX_HEIGHT as f32);
        metadata.set_float(ids::DATA_RADIUS, state.radius);
        let particle = if rules.breath {
            BREATH_PARTICLE
        } else {
            CLOUD_PARTICLE
        };
        metadata.set_int(ids::DATA_PARTICLE, particle);
        metadata.set_int(
            ids::DATA_DURATION,
            i32::try_from(rules.duration).unwrap_or(i32::MAX),
        );
        // One use spread over the duration, growing: only the client reads it.
        metadata.set_float(
            ids::DATA_CHANGE_RATE,
            -rules.radius_on_use / rules.duration.max(1) as f32,
        );
        let on_pickup = if rules.breath {
            -BOTTLED
        } else {
            rules.radius_on_use
        };
        metadata.set_float(ids::DATA_CHANGE_ON_PICKUP, on_pickup);
        metadata.set_int(ids::DATA_PICKUP_COUNT, state.bottled);
    }
    entity.insert(state);
}

/// The tags `cloud` is saved with beyond a projectile's; none for any other actor. They
/// are those minecraft.wiki lists for the actor ("Bedrock Edition level format/Entity
/// format"), and two of ours: `Radius`, what is left of it, and `AffectOwner`. Whom it
/// has just affected is not kept.
pub(crate) fn saved(world: &World, cloud: Entity) -> Vec<(&'static str, NBTTag)> {
    let Some(state) = world.get::<AreaEffectCloud>(cloud) else {
        return Vec::new();
    };
    let rules = &state.rules;
    let int = |value: i64| {
        let value = value.clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        NBTTag::Int(tag::Int(value as i32))
    };
    let float = |value| NBTTag::Float(tag::Float(value));
    let particle = if rules.breath {
        BREATH_PARTICLE
    } else {
        CLOUD_PARTICLE
    };
    vec![
        ("Duration", int(rules.duration.into())),
        ("DurationOnUse", int(0)),
        ("InitialRadius", float(rules.radius)),
        ("ParticleColor", int(state.colour.into())),
        ("ParticleId", int(particle.into())),
        ("PickupCount", int(state.bottled.into())),
        ("PotionId", NBTTag::Short(tag::Short(state.potion))),
        ("RadiusOnUse", float(rules.radius_on_use)),
        ("RadiusPerTick", float(0.0)),
        ("ReapplicationDelay", int(rules.reapplication_delay.into())),
        ("Radius", float(state.radius)),
        (
            "AffectOwner",
            NBTTag::Byte(tag::Byte(u8::from(rules.affect_owner))),
        ),
    ]
}

/// A cloud as its record has it.
pub(crate) struct SavedCloud(AreaEffectCloud);

impl SavedCloud {
    /// Reads [`saved`] through `int`, `short` and `float`, which find a tag by its name.
    pub(crate) fn read<E>(
        int: impl Fn(&'static str) -> Result<Option<i32>, E>,
        potion: Option<i16>,
        float: impl Fn(&'static str) -> Result<Option<f32>, E>,
        affect_owner: Option<bool>,
    ) -> Result<Self, E> {
        let count = |name| int(name).map(|n| u32::try_from(n.unwrap_or(0)).unwrap_or(0));
        // Not a number is no radius.
        let size = |value: f32| {
            if value.is_finite() {
                value.clamp(0.0, MOST_RADIUS)
            } else {
                0.0
            }
        };
        let radius = size(float("InitialRadius")?.unwrap_or(0.0));
        let on_use = float("RadiusOnUse")?.unwrap_or(0.0);
        let potion = potion.unwrap_or(0);
        Ok(Self(AreaEffectCloud {
            rules: CloudRules {
                affect_owner: affect_owner.unwrap_or(true),
                duration: count("Duration")?,
                potion: Some(potion),
                radius,
                // One that grew with each use would never end being used.
                radius_on_use: if on_use.is_finite() {
                    on_use.min(0.0)
                } else {
                    0.0
                },
                reapplication_delay: count("ReapplicationDelay")?,
                breath: int("ParticleId")? == Some(BREATH_PARTICLE),
            },
            potion,
            radius: float("Radius")?.map_or(radius, size),
            colour: int("ParticleColor")?.unwrap_or_else(|| splash_colour(potion)),
            bottled: int("PickupCount")?.unwrap_or(0),
            next_use: HashMap::new(),
        }))
    }

    pub(crate) fn apply(self, world: &mut World, cloud: Entity) {
        show(world, cloud, self.0);
    }
}

/// `player` fills an empty bottle: from the dragon's breath nearest to them, if
/// their box is within [`BOTTLE_REACH`] of it. Whether there was some.
pub(crate) fn bottle(world: &mut World, player: Entity) -> bool {
    let Some(eyes) = world.get::<Position>(player).map(|eyes| eyes.0) else {
        return false;
    };
    let feet = eyes - DVec3::Y * PLAYER_EYE_HEIGHT;
    let mut clouds = world.query::<(Entity, &AreaEffectCloud, &Position)>();
    let cloud = clouds
        .iter(world)
        .filter(|(_, state, centre)| {
            let across = (centre.0 - feet).with_y(0.0).length();
            let reach = BOTTLE_REACH + PLAYER_BOX_WIDTH / 2.0;
            let below = feet.y - BOTTLE_REACH;
            let above = feet.y + PLAYER_BOX_HEIGHT + BOTTLE_REACH;
            state.rules.breath
                && across <= f64::from(state.radius) + reach
                && (below..=above).contains(&centre.0.y)
        })
        .map(|(cloud, _, centre)| (cloud, centre.0.distance_squared(feet)))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let Some((cloud, _)) = cloud else {
        return false;
    };
    let mut entity = world.entity_mut(cloud);
    let Some((radius, bottled)) = entity.get_mut::<AreaEffectCloud>().map(|mut state| {
        state.radius -= BOTTLED;
        state.bottled += 1;
        (state.radius, state.bottled)
    }) else {
        return false;
    };
    if radius < BOTTLED {
        entity.despawn();
    } else if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_float(ids::DATA_RADIUS, radius);
        metadata.set_int(ids::DATA_PICKUP_COUNT, bottled);
    }
    play_level_sound(world, Some(player), eyes, BOTTLE_SOUND, -1);
    true
}

/// End `thrower`'s oldest cloud if it has [`MOST_PER_THROWER`].
fn make_room(world: &mut World, thrower: Option<Entity>) {
    let Some(thrower) = thrower else {
        return;
    };
    let mut clouds = world.query::<(Entity, &AreaEffectCloud, &ProjectileFlight)>();
    let left: Vec<(u64, Entity)> = clouds
        .iter(world)
        .filter(|(.., flight)| flight.owner == Some(thrower))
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
    let thrower = world
        .get::<ProjectileFlight>(cloud)
        .and_then(|flight| flight.owner);
    // A player's whose thrower is not here is still an attack on other players.
    let pvp = world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.pvp);
    let spares_players = !pvp
        && thrower.is_none_or(|thrower| world.get_entity(thrower).is_err())
        && world.get::<OwnerKind>(cloud) == Some(&OwnerKind::Player);
    // Only actors still waiting are remembered.
    state.next_use.retain(|_, next| *next > age);
    for &(actor, feet, height) in bodies {
        if !state.usable() {
            break;
        }
        if (!state.rules.affect_owner && thrower == Some(actor))
            || state.next_use.contains_key(&actor)
            || !state.holds(centre, feet, height)
            || (spares_players && world.get::<Player>(actor).is_some())
            || thrower.is_some_and(|thrower| {
                !may_give(world, thrower, actor, potion_effects(state.potion))
            })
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
