//! Behaviour-pack driven mobs (living actors such as the cow).
//!
//! A mob is an entity carrying [`MobKind`] (its compiled [`MobArchetype`]),
//! a definition stack, and the derived runtime state the rest of the server
//! already understands: `PhysicsBody` for block physics, `Health`,
//! `EntityMetadata`/`ActorFlags`/`ActorProperties`/`ActorAttributes` for the
//! client. [`spawn_mob`] is the single entry point.
//!
//! Layout:
//! - [`archetype`]: per-identifier archetypes compiled once at startup;
//!   [`derive`]: the derived body/flags/metadata/attributes; [`events`]:
//!   firing authored events; [`leash`]: leads; [`state`]: runtime state shared between the
//!   subsystems; [`constants`] and [`native`]: native behaviour the packs do
//!   not describe; [`persistence`]: saving and restoring mobs.
//! - [`components`]: the behaviour-pack component kinds, one file per family.
//! - [`ai`], [`combat`], [`life`] (ageing, breeding, egg laying, despawn),
//!   [`environment`] (air, freezing, thorns), [`boss`] (boss bars, the
//!   wither), [`interaction`] and [`net`] (replication and sounds): the
//!   systems.
//!
//! Tick order (see `server::game`): the definition apply barrier, then
//! [`derive_mob_state`] (re-derives body/flags/metadata/attributes when the
//! composition or health changed), then physics, AI and combat, then
//! `net::network::sync_mob_viewers`.

pub mod ai;
pub mod archetype;
pub mod armor_stand;
pub mod attributes;
pub mod boss;
pub mod combat;
pub mod components;
pub mod constants;
pub mod derive;
pub mod environment;
pub mod event_actions;
pub mod events;
mod facts;
pub mod gear;
mod gear_facts;
pub mod interaction;
pub mod leash;
pub mod life;
pub mod mounts;
pub mod native;
pub mod net;
pub mod npc;
pub mod persistence;
pub mod raid;
pub mod state;
pub mod trade;
pub mod village;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use thiserror::Error;
use unastar_data::actor_identifiers::ActorType;

pub use archetype::{ArchetypeError, MobArchetype, MobRegistry, MobRegistryError};
pub(crate) use derive::derive_entity;
pub use derive::derive_mob_state;
pub use events::EventError;

use crate::entity::components::{
    ActorViewers, Age, FallDistance, Health, Living, Mob, OnGround, PhysicsBody, PhysicsModel,
    Position, Rotation, RuntimeId, Velocity,
};
use crate::entity::cushion;
use crate::entity::definition::attributes::ActorAttributes;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::{ActorProperties, PropertyError};
use crate::entity::definition::{
    GroupChange, apply_pending_definitions, attach_definition, queue_group_change,
};
use crate::entity::end_crystal;
use crate::entity::item_drop::next_actor_id;
use crate::entity::projectile::config::namespaced;
use crate::entity::vehicle::Vehicle;

/// Why [`spawn_mob`] could not create a mob.
#[derive(Debug, Error)]
pub enum MobSpawnError {
    #[error("mob registry not initialised")]
    NoRegistry,
    #[error("unknown actor {0}")]
    UnknownActor(String),
    #[error("{identifier} is not supported yet: {reason}")]
    Unsupported {
        identifier: String,
        #[source]
        reason: Arc<ArchetypeError>,
    },
    /// A property default expression failed to evaluate.
    #[error(transparent)]
    Properties(#[from] PropertyError),
    /// The lifecycle event failed; the mob was removed again.
    #[error(transparent)]
    Event(#[from] EventError),
    /// The spawn event a reference names is not defined by the actor.
    #[error("{identifier} defines no event {event}")]
    UnknownEvent { identifier: String, event: String },
}

/// An actor to spawn, as definitions name one: `minecraft:drowned`, or
/// `minecraft:drowned<minecraft:as_adult>` with the event fired on it
/// instead of its lifecycle event. The `minecraft:` may be left out (the
/// wandering trader's `trader_llama`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActorReference {
    pub identifier: Arc<str>,
    pub event: Option<Arc<str>>,
}

/// An actor reference that is not `identifier` or `identifier<event>`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("malformed actor reference {0:?}")]
pub struct ActorReferenceError(pub String);

impl std::str::FromStr for ActorReference {
    type Err = ActorReferenceError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let malformed = || ActorReferenceError(text.to_owned());
        let (identifier, event) = match text.split_once('<') {
            Some((identifier, rest)) => {
                let event = rest
                    .strip_suffix('>')
                    .filter(|event| !event.is_empty())
                    .ok_or_else(malformed)?;
                (identifier, Some(Arc::from(event)))
            }
            None => (text, None),
        };
        if identifier.is_empty() {
            return Err(malformed());
        }
        Ok(Self {
            identifier: Arc::from(&*namespaced(identifier)),
            event,
        })
    }
}

/// Spawn `reference` at `position`: its event, when it names one, replaces
/// the lifecycle event of `cause`.
pub fn spawn_mob_as(
    world: &mut World,
    reference: &ActorReference,
    position: DVec3,
    yaw: f32,
    cause: SpawnCause,
) -> Result<Entity, MobSpawnError> {
    spawn_mob_as_with(world, reference, position, yaw, cause, None)
}

/// Spawn `reference` as what the mob `from` transforms into: its event sees
/// `from` as its `other` subject (a baby pig becomes a baby zombified
/// piglin).
pub fn spawn_transformed(
    world: &mut World,
    reference: &ActorReference,
    position: DVec3,
    yaw: f32,
    from: Entity,
) -> Result<Entity, MobSpawnError> {
    let cause = SpawnCause::Transformed;
    spawn_mob_as_with(world, reference, position, yaw, cause, Some(from))
}

fn spawn_mob_as_with(
    world: &mut World,
    reference: &ActorReference,
    position: DVec3,
    yaw: f32,
    cause: SpawnCause,
    other: Option<Entity>,
) -> Result<Entity, MobSpawnError> {
    let Some(name) = &reference.event else {
        return spawn_mob_with(
            world,
            &reference.identifier,
            position,
            yaw,
            cause,
            other,
            Inherited::default(),
        );
    };
    let event = archetype_of(world, &reference.identifier)?
        .events
        .event(name)
        .ok_or_else(|| MobSpawnError::UnknownEvent {
            identifier: reference.identifier.to_string(),
            event: name.to_string(),
        })?;
    let entity = spawn_mob(
        world,
        &reference.identifier,
        position,
        yaw,
        SpawnCause::Event,
    )?;
    if let Err(error) = events::fire_event(world, entity, &event, other) {
        world.despawn(entity);
        return Err(error.into());
    }
    apply_pending_definitions(world);
    derive_entity(world, entity);
    Ok(entity)
}

/// The compiled archetype of a mob entity.
#[derive(Component, Clone)]
pub struct MobKind(pub Arc<MobArchetype>);

/// Why a mob is being created; selects the lifecycle event fired on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnCause {
    /// `/summon`, spawn eggs and natural spawning: `minecraft:entity_spawned`.
    Spawned,
    /// Breeding: `minecraft:entity_born`.
    Born,
    /// Restored from storage: no event; the saved groups are re-applied.
    Loaded,
    /// Another mob's `minecraft:transformation`:
    /// `minecraft:entity_transformed`.
    Transformed,
    /// The caller fires a named spawn event instead (`/summon … <event>`,
    /// [`spawn_mob_as`]): no lifecycle event.
    Event,
}

/// Create a mob of `identifier` with its feet at `position`, fire its
/// lifecycle event and materialise the resulting composition, so the entity
/// is complete (body, health, metadata) before the next network sync.
pub fn spawn_mob(
    world: &mut World,
    identifier: &str,
    position: DVec3,
    yaw: f32,
    cause: SpawnCause,
) -> Result<Entity, MobSpawnError> {
    spawn_mob_with(
        world,
        identifier,
        position,
        yaw,
        cause,
        None,
        Inherited::default(),
    )
}

/// What a baby has from its parents before `minecraft:entity_born` fires,
/// whose filters see it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Inherited<'a> {
    /// Component groups of the baby's definition: a parent's coat and
    /// markings, and a strength.
    pub groups: [Option<&'a str>; 3],
    /// A pet's baby belongs to the pet's owner, so it is born tame.
    pub owner: Option<life::pets::PetOwner>,
}

/// [`spawn_mob`] with `SpawnCause::Born` for a baby that inherits. Its genes
/// are the caller's to give ([`life::genetics`]).
pub fn spawn_offspring(
    world: &mut World,
    identifier: &str,
    position: DVec3,
    inherited: Inherited<'_>,
) -> Result<Entity, MobSpawnError> {
    spawn_mob_with(
        world,
        identifier,
        position,
        0.0,
        SpawnCause::Born,
        None,
        inherited,
    )
}

/// [`spawn_mob`] with `SpawnCause::Spawned` whose `minecraft:entity_spawned`
/// sees `other` as its `other` subject: the shooter of a projectile (the
/// arrow's spawn event picks its group by the shooter's family and hand).
pub fn spawn_mob_by(
    world: &mut World,
    identifier: &str,
    position: DVec3,
    yaw: f32,
    other: Entity,
) -> Result<Entity, MobSpawnError> {
    spawn_mob_with(
        world,
        identifier,
        position,
        yaw,
        SpawnCause::Spawned,
        Some(other),
        Inherited::default(),
    )
}

/// The archetype of `identifier`, or why it cannot be spawned.
fn archetype_of(world: &World, identifier: &str) -> Result<Arc<MobArchetype>, MobSpawnError> {
    let registry = world
        .get_resource::<MobRegistry>()
        .ok_or(MobSpawnError::NoRegistry)?;
    match registry.get(identifier) {
        Some(archetype) => Ok(Arc::clone(archetype)),
        None => Err(match registry.unsupported(identifier) {
            Some(reason) => MobSpawnError::Unsupported {
                identifier: identifier.to_owned(),
                reason: Arc::clone(reason),
            },
            None => MobSpawnError::UnknownActor(identifier.to_owned()),
        }),
    }
}

fn spawn_mob_with(
    world: &mut World,
    identifier: &str,
    position: DVec3,
    yaw: f32,
    cause: SpawnCause,
    other: Option<Entity>,
    inherited: Inherited<'_>,
) -> Result<Entity, MobSpawnError> {
    let archetype = archetype_of(world, identifier)?;
    let entity = spawn_unattached(world, &archetype, position, yaw)?;
    if cause == SpawnCause::Loaded {
        // The spawn bonuses were rolled once and saved; restoring puts them
        // back (BDS 1.26.51 keeps them across a save and load).
        world
            .entity_mut(entity)
            .insert(persistence::Restoring)
            .remove::<attributes::KnockbackResistance>()
            .remove::<attributes::FollowRange>();
    }
    attach_definition(world, entity, Arc::clone(&archetype.definition))
        .expect("a freshly spawned mob exists and has no definition stack");
    for group in inherited
        .groups
        .into_iter()
        .flatten()
        .filter_map(|name| archetype.definition.group(name))
    {
        queue_group_change(world, entity, GroupChange::Add(group))
            .expect("the group comes from the mob's own definition");
    }
    if let Some(owner) = inherited.owner {
        life::pets::adopt(world, entity, owner);
    }
    apply_pending_definitions(world);
    let event = match cause {
        SpawnCause::Spawned => archetype.lifecycle.spawned.as_ref(),
        SpawnCause::Born => archetype.lifecycle.born.as_ref(),
        // Provisional: an actor without the transformed event (the stray)
        // runs its spawn event, or it would have nothing to attack with.
        SpawnCause::Transformed => {
            let events = &archetype.lifecycle;
            events.transformed.as_ref().or(events.spawned.as_ref())
        }
        SpawnCause::Loaded | SpawnCause::Event => None,
    };
    if let Some(event) = event
        && let Err(error) = events::fire_event(world, entity, event, other)
    {
        world.despawn(entity);
        return Err(error.into());
    }
    // A restored mob keeps the groups its genes gave it; a born one gets its
    // genes from its parents.
    if !matches!(cause, SpawnCause::Loaded | SpawnCause::Born) {
        life::genetics::draw_genes(world, entity);
    }
    apply_pending_definitions(world);
    if archetype.native.wither {
        boss::wither::born(world, entity, cause == SpawnCause::Loaded);
    }
    if let Some(class) = archetype.actor_type {
        crate::entity::dragon::born(world, entity, class);
    }
    derive_entity(world, entity);
    // What the mob spawned with is what `UpdateAttributes` reports as the
    // defaults; its viewers get every attribute once more after the
    // `AddActor`, as BDS 1.26.51 sends them.
    if let Some(mut attributes) = world.get_mut::<ActorAttributes>(entity) {
        attributes.reset_defaults();
        attributes.mark_all_changed();
    }
    let falls = world
        .get::<PhysicsBody>(entity)
        .is_some_and(|body| body.model == PhysicsModel::Living && body.gravity > 0.0);
    if cause != SpawnCause::Loaded
        && falls
        && let Some(mut velocity) = world.get_mut::<Velocity>(entity)
    {
        velocity.0.y = constants::MOB_SPAWN_VELOCITY_Y;
    }
    // BDS reports a new living mob on the ground until its first move, also
    // in mid-air, so the first update of one spawned in the air is a change
    // of ground contact (BDS 1.26.51 replication captures).
    let reported_on_ground = if cause == SpawnCause::Loaded {
        None
    } else {
        Some(falls)
    };
    net::network::record_spawn_state(world, entity, reported_on_ground);
    Ok(entity)
}

/// The archetype-independent part of a mob: identity, transform, wire state.
fn spawn_unattached(
    world: &mut World,
    archetype: &Arc<MobArchetype>,
    position: DVec3,
    yaw: f32,
) -> Result<Entity, PropertyError> {
    let runtime_id = next_actor_id(world);
    let seed = {
        use rand::Rng;
        world
            .resource_mut::<crate::entity::EntityRandom>()
            .0
            .r#gen::<u64>()
    };
    let mut molang = PropertyDefaults(rand::SeedableRng::seed_from_u64(seed));
    let properties = ActorProperties::new(Arc::clone(&archetype.properties), &mut molang)?;
    // The native class's spawn bonuses, from the mob's own seed so the
    // shared random sequence is unchanged; the definition's components set
    // the bases when it applies.
    let knockback_resistance =
        archetype
            .native
            .knockback_resistance_bonus
            .map(|max| attributes::KnockbackResistance {
                spawn_bonus: Some(attributes::KnockbackResistance::roll_bonus(
                    &mut molang.0,
                    max,
                )),
                ..attributes::KnockbackResistance::NONE
            });
    let follow_range = archetype
        .native
        .follow_range_bonus
        .then(|| attributes::FollowRange {
            spawn_bonus: attributes::FollowRange::roll_bonus(&mut molang.0),
            ..attributes::FollowRange::DEFAULT
        });
    let attributes = ActorAttributes::new(
        Arc::clone(&archetype.attributes),
        archetype.attribute_seed.clone(),
    )
    .expect("an archetype's attribute seed is built with its layout");
    // The native health, for a definition without `minecraft:health` (the
    // NPC's); the component replaces it.
    let native_health = archetype.health_attribute.as_ref().map(|id| {
        let health = attributes.get(id).expect("archetype attribute layout");
        Health {
            current: health.current,
            max: health.max,
        }
    });
    let mut flags = ActorFlags::default();
    if archetype.legacy_friction {
        flags
            .update(actor_flags::USES_LEGACY_FRICTION, true)
            .expect("catalogue flag index");
    }
    if archetype.native.bat.is_some() {
        // A bat is born resting (its BDS 1.26.51 summon's `AddActor`).
        flags
            .update(actor_flags::RESTING, true)
            .expect("catalogue flag index");
    }
    if archetype.native.guardian.is_some_and(|class| class.elder) {
        flags
            .update(actor_flags::ELDER, true)
            .expect("catalogue flag index");
    }
    let stand = archetype.actor_type == Some(ActorType::ArmorStand);
    let metadata = if archetype.projectile {
        // Turned invisible once its definition applies
        // (`projectile::derive_projectile`).
        EntityMetadata::actor_base()
    } else if let (Some(class), Some(actor)) = (archetype.vehicle, archetype.actor_type) {
        class.actor_data(actor)
    } else if archetype.actor_type == Some(end_crystal::CRYSTAL) {
        end_crystal::actor_data()
    } else if archetype.actor_type == Some(cushion::CUSHION) {
        cushion::mark(&mut flags);
        EntityMetadata::actor_base()
    } else {
        let mut metadata = EntityMetadata::living_base();
        metadata.set_float(
            jolyne::valentine::actor_data_i_ds::AMBIENT_SOUND_INTERVAL,
            archetype.native.ambient_sound_interval,
        );
        if let Some(kind) = archetype.native.aux_value {
            metadata.set_short(jolyne::valentine::actor_data_i_ds::AUX_VALUE_DATA, kind);
        }
        if let Some(kind) = archetype.native.variant {
            metadata.set_int(jolyne::valentine::actor_data_i_ds::VARIANT, kind);
        }
        if let Some(horns) = archetype.native.horns {
            metadata.set_int(jolyne::valentine::actor_data_i_ds::GOAT_HORN_COUNT, horns);
        }
        if archetype.native.carried_block_data {
            let air = *crate::world::chunk::blocks::AIR;
            let hash = crate::registry::BlockRegistry::vanilla()
                .network_hash(air)
                .expect("air has a network hash");
            metadata.set_int(
                jolyne::valentine::actor_data_i_ds::DEPRECATED_CARRY_BLOCK_RUNTIME_ID,
                hash as i32,
            );
        }
        if matches!(
            archetype.actor_type,
            Some(ActorType::VillagerV2 | ActorType::WanderingTrader)
        ) {
            // The trader classes' summons carry it at 0 (no customer).
            metadata.set_long(jolyne::valentine::actor_data_i_ds::TRADE_TARGET, 0);
        }
        if archetype.native.puffs {
            metadata.set_byte(jolyne::valentine::actor_data_i_ds::PUFFED_STATE, 0);
        }
        if archetype.native.poses {
            use jolyne::valentine::actor_data_i_ds as ids;
            for amount in [
                ids::SITTING_AMOUNT,
                ids::SITTING_AMOUNT_PREVIOUS,
                ids::LAYING_AMOUNT,
                ids::LAYING_AMOUNT_PREVIOUS,
            ] {
                metadata.set_float(amount, 0.0);
            }
        }
        if archetype.native.witch.is_some() {
            metadata.set_byte(jolyne::valentine::actor_data_i_ds::USING_ITEM, 0);
        }
        if archetype.actor_type == Some(ActorType::Warden) {
            // Of the living mobs' summons only the warden's carries it, at 0.
            metadata.set_int(jolyne::valentine::actor_data_i_ds::HURT, 0);
        }
        if archetype.native.rears {
            mounts::actor_data(&mut metadata);
        }
        if archetype.native.shell {
            life::shulker::actor_data(&mut metadata, position);
        }
        if archetype.native.wither {
            boss::wither::actor_data(&mut metadata);
        }
        if archetype.actor_type == Some(ActorType::EnderDragon) {
            crate::entity::dragon::actor_data(&mut metadata);
        }
        if archetype.native.slime.is_some() {
            // The slime classes' summons carry it at 0 (nothing yet).
            metadata.set_byte(jolyne::valentine::actor_data_i_ds::CLIENT_EVENT, 0);
        }
        if stand {
            armor_stand::actor_data(&mut metadata);
        }
        metadata
    };
    let launched_tick = world
        .get_resource::<crate::ecs::resources::TickCounter>()
        .map_or(0, |tick| tick.current);
    let mut entity = world.spawn((
        (
            MobKind(Arc::clone(archetype)),
            Position(position),
            // A projectile's and a vehicle's head yaw is 0 (their BDS
            // 1.26.51 `AddActor`).
            if archetype.projectile || archetype.vehicle.is_some() {
                Rotation::with_head_yaw(yaw, 0.0, 0.0)
            } else {
                Rotation::new(yaw, 0.0)
            },
            Velocity::default(),
            OnGround(false),
            Age::default(),
            RuntimeId(runtime_id),
            ActorViewers::default(),
            net::network::MobNetState::default(),
        ),
        (metadata, flags, properties, attributes),
    ));
    if archetype.projectile {
        // Projectiles fly by their own rules (`entity::projectile`), not the living
        // physics step, and have no brain.
        entity.insert((
            crate::entity::components::Projectile,
            crate::entity::projectile::ProjectileFlight {
                owner: None,
                bounced_off: None,
                launched_tick,
                critical: false,
            },
        ));
    } else if let Some(class) = archetype.vehicle {
        // Its box is derived with the composition (`derive_mob_state`).
        entity.insert((Vehicle::new(class), class.body(0.0, 0.0)));
    } else {
        entity.insert((
            Mob,
            Living,
            // Replaced by `derive_mob_state` once the composition applies.
            PhysicsBody::living(0.0, 0.0),
            FallDistance::default(),
            crate::entity::components::WallClimbing::default(),
            crate::entity::systems::physics::contact::BlockContact::default(),
        ));
        if let Some(health) = native_health {
            entity.insert(health);
        }
        if stand {
            entity.insert(armor_stand::ArmorStand::default());
        } else if archetype.actor_type != Some(ActorType::EnderDragon) {
            // The dragon thinks for itself (`entity::dragon`).
            entity.insert(ai::MobBrain::default());
        }
        if archetype.native.allay {
            entity.insert(life::allay::Allay::default());
        }
        if archetype.native.imitates {
            entity.insert(life::imitation::Imitates);
        }
        if archetype.native.happy_ghast {
            entity.insert(life::happy_ghast::HappyGhast);
        }
        if let Some(dance) = archetype.native.dance {
            entity.insert(life::dancing::Dances(dance));
        }
        if let Some(resistance) = knockback_resistance {
            entity.insert(resistance);
        }
        if let Some(range) = follow_range {
            entity.insert(range);
        }
        if archetype.native.shell {
            entity.insert(life::shulker::Shell::default());
        }
        if archetype.actor_type == Some(end_crystal::CRYSTAL) {
            // It only stands there.
            entity.insert(end_crystal::EndCrystal);
            entity.remove::<ai::MobBrain>();
        }
        if archetype.actor_type == Some(cushion::CUSHION) {
            entity.insert(cushion::Cushion);
            entity.remove::<ai::MobBrain>();
        }
    }
    Ok(entity.id())
}

/// Molang context for property default expressions: random only.
struct PropertyDefaults(rand::rngs::StdRng);

impl unastar_rules::molang::eval::MolangContext for PropertyDefaults {
    fn query(
        &mut self,
        _: unastar_rules::molang::QueryId,
        _: &[unastar_rules::molang::eval::Value],
    ) -> Option<unastar_rules::molang::eval::Value> {
        None
    }
    fn variable(&self, _: &str) -> Option<unastar_rules::molang::eval::Value> {
        None
    }
    fn set_variable(&mut self, _: &str, _: unastar_rules::molang::eval::Value) {}
    fn context(&self, _: &str) -> Option<unastar_rules::molang::eval::Value> {
        None
    }
    fn this(&self) -> unastar_rules::molang::eval::Value {
        unastar_rules::molang::eval::Value::Num(0.0)
    }
    fn enter(&mut self, _: u64) -> bool {
        false
    }
    fn leave(&mut self) {}
    fn random(&mut self) -> f32 {
        use rand::Rng;
        self.0.r#gen()
    }
}
