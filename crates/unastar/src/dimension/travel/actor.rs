//! Taking everything but players from one world into another (Q7).
//!
//! A mob goes as its saved record, the way BDS's travellers keep what a record
//! has and lose the rest: the same unique id, name, tags, health, age, gear and
//! what it carries. With it go the few things that run on and that this
//! server's record does not have ([`Running`]). An item, an experience orb and a
//! falling block have no record; their components go.
//!
//! The old one leaves its world only after the new one stands in the other, so
//! one that cannot be put there stays. No tick comes in between.
//!
//! Lost, as measured: scores and the yaw. Lost here and not measured: what it
//! is after, its anger, its home (it is where it came out) and who lit a TNT. A lead comes off and drops.

use bevy_ecs::prelude::*;

use super::{Arrival, Departing};
use crate::dimension::portal::end;
use crate::dimension::portal::link::come_out;
use crate::dimension::portal::passers::CameThrough;
use crate::dimension::{ActorRef, Dimension, within};
use crate::entity::bundles::ItemBundle;
use crate::entity::components::{
    ActorViewers, Age, AirSupply, DamageImmunity, DespawnTimer, DroppedItem, Effects, FallingBlock,
    ItemEntityStack, ItemOwner, OnFire, OnGround, PhysicsBody, PickupDelay, Position, Projectile,
    Rotation, RuntimeId, Tags, Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::effects::{EffectModifiers, EffectPhysics, EffectsChanged};
use crate::entity::mob::combat::HurtTimer;
use crate::entity::mob::components::StaysInDimension;
use crate::entity::mob::components::explode::{Explode, Fuse};
use crate::entity::mob::components::home::Home;
use crate::entity::mob::environment::exposure::Freezing;
use crate::entity::mob::leash::{self, Leashed};
use crate::entity::mob::net::network::record_spawn_state;
use crate::entity::mob::net::sound::move_synced_sounds;
use crate::entity::mob::state::Dead;
use crate::entity::mob::village::poi::Claims;
use crate::entity::mob::{MobKind, persistence};
use crate::entity::projectile::cloud::AreaEffectCloud;
use crate::entity::projectile::eye::ThrownEye;
use crate::entity::projectile::firework::Rocket;
use crate::entity::projectile::pearl::Pearl;
use crate::entity::projectile::{
    ArrowPotion, ProjectileFlight, ProjectileItem, ProjectilePotion, Stuck,
};
use crate::entity::riding::persist::PendingRiders;
use crate::entity::riding::{Riding, riders_of};
use crate::entity::systems::BlockSource;
use crate::entity::xp_orb::{XpOrb, spawn_orb};
use crate::server::game::falling::impact::Impact;
use crate::server::game::falling::spawn_falling;
use crate::world::scoreboard::{ScoreHolder, Scoreboard};
use unastar_data::actor_identifiers::ActorType;

/// Whether portals take `actor`. Not who rides or is ridden (a boat with a pig
/// in it stays, and so does the pig), not the wither, nothing bound to its
/// dimension, and not what lies still in a block or hangs on somebody.
pub(in crate::dimension) fn may_go(world: &World, actor: Entity) -> bool {
    let wither = world
        .get::<MobKind>(actor)
        .is_some_and(|kind| kind.0.actor_type == Some(ActorType::Wither));
    !wither && may_be_sent(world, actor) && rides_alone(world, actor)
}

/// Whether `actor` neither rides nor is ridden.
fn rides_alone(world: &World, actor: Entity) -> bool {
    world.get::<Riding>(actor).is_none() && riders_of(world, actor).is_empty()
}

/// Whether a command may send `actor`, which is no player, to another dimension:
/// a mob, an item, an orb or a falling block that is not bound to where it is.
pub(super) fn may_be_sent(world: &World, actor: Entity) -> bool {
    let Ok(entity) = world.get_entity(actor) else {
        return false;
    };
    let goes = entity.contains::<MobKind>()
        || entity.contains::<DroppedItem>()
        || entity.contains::<XpOrb>()
        || entity.contains::<FallingBlock>();
    goes && !(entity.contains::<Dead>()
        || entity.contains::<StaysInDimension>()
        || entity.contains::<PendingRiders>()
        || entity.contains::<Stuck>()
        || entity.contains::<AreaEffectCloud>()
        || entity.contains::<ThrownEye>()
        || entity.get::<Rocket>().is_some_and(Rocket::is_ridden))
}

/// Lists the components of [`Running`].
macro_rules! running {
    ($($field:ident: $component:ty),* $(,)?) => {
        /// What goes on from where it was and is in no record.
        struct Running {
            $($field: Option<$component>),*
        }

        impl Running {
            fn take(actor: &mut EntityWorldMut<'_>) -> Self {
                Self {
                    $($field: actor.take()),*
                }
            }

            fn put(self, actor: &mut EntityWorldMut<'_>) {
                $(if let Some(component) = self.$field {
                    actor.insert(component);
                })*
            }
        }
    };
}

running! {
    age: Age,
    effects: Effects,
    effect_modifiers: EffectModifiers,
    effect_physics: EffectPhysics,
    fuse: Fuse,
    on_fire: OnFire,
    air: AirSupply,
    freezing: Freezing,
    hurt_timer: HurtTimer,
    damage_immunity: DamageImmunity,
    // Of a projectile.
    flight: ProjectileFlight,
    pearl: Pearl,
    rocket: Rocket,
    item: ProjectileItem,
    potion: ProjectilePotion,
    arrow_potion: ArrowPotion,
}

/// What a projectile's item and launch made of it, instead of its definition.
struct Launched {
    flags: Option<ActorFlags>,
    metadata: Option<EntityMetadata>,
    explode: Option<Explode>,
    rotation: Rotation,
}

/// What of an actor its own kind decides.
enum Kind {
    Mob {
        id: i64,
        record: Vec<u8>,
        running: Box<Running>,
        launched: Option<Box<Launched>>,
    },
    Item {
        stack: ItemEntityStack,
        delay: PickupDelay,
        owner: ItemOwner,
        timer: DespawnTimer,
        age: Age,
    },
    Orb {
        orb: XpOrb,
        age: Age,
    },
    /// The block that falls. One that lands leaves its component behind at once, so
    /// none is both on the ground and on its way.
    Falling {
        state: u32,
        /// What it does where it lands, and the height it is at.
        impact: Option<(Impact, f64)>,
    },
}

/// An actor on its way.
struct Packed {
    was: Entity,
    arrival: Arrival,
    runtime_id: RuntimeId,
    velocity: Velocity,
    /// Of `/tag`; a mob's record has them too.
    tags: Option<Tags>,
    kind: Kind,
}

/// One that goes now.
pub(super) struct Going {
    pub actor: ActorRef,
    pub to: Dimension,
    pub arrival: Arrival,
}

/// Moves everybody in `going`, whose destinations are in memory and have a
/// portal. However many go, each way costs three switches of worlds.
pub(super) fn cross(world: &mut World, going: &[Going]) {
    for from in Dimension::ALL {
        for to in Dimension::ALL {
            let group: Vec<&Going> = going
                .iter()
                .filter(|one| one.actor.dimension() == from && one.to == to)
                .collect();
            if !group.is_empty() {
                cross_together(world, from, to, &group);
            }
        }
    }
}

fn cross_together(world: &mut World, from: Dimension, to: Dimension, group: &[&Going]) {
    let packed = within(world, from, |world| {
        let packed = group
            .iter()
            .filter_map(|one| pack(world, one.actor.entity(), one.arrival));
        packed.collect::<Vec<_>>()
    });
    let Some(packed) = packed.filter(|packed| !packed.is_empty()) else {
        return;
    };
    let arrived = within(world, to, |world| {
        let arrived = packed
            .into_iter()
            .map(|one| (one.was, one.kind.id(), unpack(world, one)));
        arrived.collect::<Vec<_>>()
    })
    .expect("only a dimension the server runs has portals");
    within(world, from, |world| {
        for (was, id, arrived) in arrived {
            match arrived {
                Ok(()) => {
                    if let Some(id) = id {
                        persistence::left_dimension(world, was, id);
                    }
                    world.despawn(was);
                }
                Err(packed) => stay(world, *packed),
            }
        }
    });
}

impl Kind {
    /// The unique id it is stored under.
    fn id(&self) -> Option<i64> {
        match self {
            Self::Mob { id, .. } => Some(*id),
            Self::Item { .. } | Self::Orb { .. } | Self::Falling { .. } => None,
        }
    }
}

/// Takes from `actor` what goes along. `None`, and it stays, when something
/// holds it back that was not so when it set out.
fn pack(world: &mut World, actor: Entity, arrival: Arrival) -> Option<Packed> {
    world.get_entity_mut(actor).ok()?.take::<Departing>()?;
    let goes = match arrival {
        Arrival::At { .. } => may_be_sent(world, actor) && rides_alone(world, actor),
        _ => may_go(world, actor),
    };
    if !goes {
        return None;
    }
    if world.get::<Leashed>(actor).is_some() {
        leash::release(world, actor, None);
    }
    let runtime_id = *world.get::<RuntimeId>(actor)?;
    let velocity = *world.get::<Velocity>(actor)?;
    let kind = if world.get::<MobKind>(actor).is_some() {
        let (id, record) = persistence::take_record(world, actor);
        let mut entity = world.entity_mut(actor);
        let launched = entity.contains::<Projectile>().then(|| {
            Box::new(Launched {
                flags: entity.take(),
                metadata: entity.take(),
                explode: entity.take(),
                rotation: entity.get().copied().unwrap_or_default(),
            })
        });
        let mut running = Box::new(Running::take(&mut entity));
        // Its thrower is not where it goes. A pearl knows its own by name.
        if let Some(flight) = &mut running.flight {
            flight.owner = None;
            flight.bounced_off = None;
        }
        Kind::Mob {
            id,
            record,
            running,
            launched,
        }
    } else if let Some(orb) = world.get::<XpOrb>(actor).copied() {
        let age = world.get::<Age>(actor).copied().unwrap_or_default();
        Kind::Orb { orb, age }
    } else if let Some(falling) = world.get::<FallingBlock>(actor) {
        let height = world.get::<Position>(actor)?.0.y;
        Kind::Falling {
            state: falling.state,
            impact: world.get::<Impact>(actor).map(|impact| (*impact, height)),
        }
    } else {
        Kind::Item {
            stack: world.get::<ItemEntityStack>(actor)?.clone(),
            delay: *world.get::<PickupDelay>(actor)?,
            owner: *world.get::<ItemOwner>(actor)?,
            timer: *world.get::<DespawnTimer>(actor)?,
            age: world.get::<Age>(actor).copied().unwrap_or_default(),
        }
    };
    Some(Packed {
        was: actor,
        arrival,
        runtime_id,
        velocity,
        tags: world.get::<Tags>(actor).cloned(),
        kind,
    })
}

/// Puts an actor into the current world, where its portal leads. What cannot
/// be put there comes back whole.
fn unpack(world: &mut World, packed: Packed) -> Result<(), Box<Packed>> {
    let feet = match packed.arrival {
        Arrival::NetherPortal(passage) => come_out(world, &passage).feet,
        Arrival::EndPlatform => end::platform(world),
        Arrival::At { feet, .. } => feet,
        Arrival::EndExit | Arrival::Respawn => end::way_out(world),
    };
    let Packed {
        was,
        arrival,
        runtime_id,
        velocity,
        tags,
        kind,
    } = packed;
    let actor = match kind {
        Kind::Mob {
            id,
            record,
            running,
            launched,
        } => match persistence::restore_mob(world, &record) {
            Ok(mob) => {
                arrive(world, mob, *running, launched);
                if world.get::<Projectile>(mob).is_some() {
                    move_synced_sounds(world, mob, feet);
                }
                // Its scores do not come with it (measured, under the same id).
                let holder = ScoreHolder::Entity(ActorRef::of(world, mob));
                if let Some(mut board) = world.get_resource_mut::<Scoreboard>() {
                    board.reset_scores(&holder);
                }
                // Its chunk is saved in one pass with the one it left.
                persistence::mark_exchanged(world, mob);
                mob
            }
            Err(error) => {
                tracing::error!(id, %error, "An actor could not change dimension; it stays");
                return Err(Box::new(Packed {
                    was,
                    arrival,
                    runtime_id,
                    velocity,
                    tags,
                    kind: Kind::Mob {
                        id,
                        record,
                        running,
                        launched,
                    },
                }));
            }
        },
        Kind::Item {
            stack,
            delay,
            owner,
            timer,
            age,
        } => world
            .spawn(ItemBundle {
                dropped_item: DroppedItem,
                stack,
                position: Position(feet),
                velocity,
                rotation: Rotation::default(),
                on_ground: OnGround(false),
                physics: PhysicsBody::ITEM,
                runtime_id,
                pickup_delay: delay,
                item_owner: owner,
                despawn_timer: timer,
                age,
                viewers: ActorViewers::default(),
            })
            .id(),
        Kind::Orb { orb, age } => {
            let actor = spawn_orb(world, feet, orb.value);
            world.entity_mut(actor).insert(age);
            actor
        }
        Kind::Falling { state, impact } => {
            // It fell as far as it did before.
            let impact = impact.map(|(impact, height)| impact.moved(feet.y - height));
            spawn_falling(world, feet.floor().as_ivec3(), state, impact)
        }
    };
    let mut placed = world.entity_mut(actor);
    placed.insert((Position(feet), velocity, runtime_id));
    match arrival {
        Arrival::At { yaw, pitch, .. } => placed.insert(Rotation::new(yaw, pitch)),
        _ => placed.insert(CameThrough::NOW),
    };
    if let Some(tags) = tags {
        world.entity_mut(actor).insert(tags);
    }
    // The home of its record is a place in the dimension it left.
    if let Some(mut home) = world.get_mut::<Home>(actor) {
        home.0 = feet;
    }
    // So are the bed, job site and bell of a villager's.
    if world.get::<Claims>(actor).is_some() {
        world.entity_mut(actor).insert(Claims::default());
    }
    if world.get::<MobKind>(actor).is_some() || world.get::<XpOrb>(actor).is_some() {
        // Its first viewers see it where it came out.
        record_spawn_state(world, actor, None);
    }
    Ok(())
}

/// Gives a restored `mob` what its record does not have, and the yaw BDS's
/// travellers arrive with.
fn arrive(world: &mut World, mob: Entity, running: Running, launched: Option<Box<Launched>>) {
    let mut entity = world.entity_mut(mob);
    let affected = running.effects.is_some();
    running.put(&mut entity);
    if affected {
        entity.insert(EffectsChanged);
    }
    match launched {
        Some(launched) => {
            let Launched {
                flags,
                metadata,
                explode,
                rotation,
            } = *launched;
            entity.insert(rotation);
            if let Some(flags) = flags {
                entity.insert(flags);
            }
            if let Some(metadata) = metadata {
                entity.insert(metadata);
            }
            if let Some(explode) = explode {
                entity.insert(explode);
            }
        }
        None => {
            if let Some(rotation) = entity.get::<Rotation>().copied() {
                entity.insert(Rotation::new(0.0, rotation.pitch));
            }
        }
    }
}

/// Makes the `was` of a failed crossing what it was before.
fn stay(world: &mut World, packed: Packed) {
    let Kind::Mob {
        id,
        running,
        launched,
        ..
    } = packed.kind
    else {
        return;
    };
    persistence::give_back_id(world, packed.was, id);
    let mut entity = world.entity_mut(packed.was);
    running.put(&mut entity);
    if let Some(launched) = launched {
        let Launched {
            flags,
            metadata,
            explode,
            ..
        } = *launched;
        if let Some(flags) = flags {
            entity.insert(flags);
        }
        if let Some(metadata) = metadata {
            entity.insert(metadata);
        }
        if let Some(explode) = explode {
            entity.insert(explode);
        }
    }
    // Not again in every tick.
    entity.insert(CameThrough::NOW);
}
