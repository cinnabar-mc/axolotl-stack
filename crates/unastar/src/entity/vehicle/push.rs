//! Vehicles and what they touch: the push between them
//! (`minecraft:pushable_by_entity`, whose presets carry every number), mobs
//! pulled into a free seat (`rideable.pull_in_entities`), and the vehicles a
//! vehicle rests on (`minecraft:is_stackable`).
//!
//! Every vehicle looks at each actor around it once a tick, so two boats
//! push each other twice, as two mobs do (`mob::ai::push_mobs`), and so do two
//! minecarts ([`meet`]). A boat and a minecart leave each other alone. Players are
//! moved by their own client:
//! they push a vehicle and are not pushed back.

use bevy_ecs::prelude::*;
use glam::DVec3;
use unastar_data::actor_components::body::PushMode;
use unastar_data::actor_identifiers::ActorType;

use super::{Vehicle, VehicleClass, box_of};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    GameMode, PhysicsBody, Player, PlayerState, Position, Rotation, Velocity,
};
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::armor_stand::ArmorStand;
use crate::entity::mob::components::vehicle::{PushPresets, Stackable};
use crate::entity::mob::components::{Pushable, RideableConfig};
use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::state::Dead;
use crate::entity::riding::{Boarding as Asked, Riding, mount, mount_of, riders_of};
use crate::registry::collision::Aabb;

/// How far beside its box a vehicle finds what it pushes. Provisional.
const REACH: f64 = 0.2;
/// How little lower than a vehicle's top what lies on it may be.
const ON_TOP: f64 = 1.0e-3;
/// Actors one vehicle looks at in a tick.
const MOST_TOUCHED: usize = 32;
/// Ticks before a mob that left a vehicle is pulled into it again.
/// Provisional.
const REBOARD_TICKS: u64 = 60;
/// Two carts push each other only when one is ahead of the other: the cosine
/// between the way to the other cart and the way this one faces.
const IN_LINE: f64 = 0.8;
/// The share of its own speed a cart keeps as it meets another (measured).
const KEPT_IN_LINE: f64 = 0.2;
/// Blocks a tick two carts that go along together may come to: their speed grows by a
/// fifth with each push. It is what they store; they move by their top speed. By the
/// way it went, a cart of the recording had 4.6; BDS has no limit that is known (ours).
const MOST_MET: f64 = 8.0;
/// Blocks a tick pushes may bring an actor to, however many push it: a crowd
/// is no cannon. Provisional.
const MOST_PUSHED: f64 = 1.0;

pub(super) type ActorQuery = (
    Entity,
    &'static Position,
    &'static PhysicsBody,
    Option<&'static Pushable>,
    Option<&'static Vehicle>,
    (Has<MobBrain>, Has<ArmorStand>),
    Has<Stackable>,
);
pub(super) type ActorFilter = (With<MobKind>, Without<Dead>, Without<Riding>);
pub(super) type PlayerQuery = (
    Entity,
    &'static Position,
    Option<&'static PlayerState>,
    Option<&'static GameMode>,
);
pub(super) type PlayerFilter = (With<Player>, Without<Dead>, Without<Riding>);

/// An actor a vehicle may touch, where it was before the vehicles moved.
#[derive(Debug, Clone, Copy)]
struct Near {
    entity: Entity,
    feet: DVec3,
    aabb: Aabb,
    pushable: bool,
    class: Option<VehicleClass>,
    stackable: bool,
    /// A mob with a mind of its own or an armor stand, which a free seat pulls in.
    mob: bool,
    sneaking: bool,
}

/// Every actor in the world this tick, sorted along x.
#[derive(Debug, Default)]
pub struct Nearby {
    actors: Vec<Near>,
    /// The widest box, how far before an area one that reaches it starts.
    widest: f64,
}

impl Nearby {
    pub(super) fn collect(
        &mut self,
        world: &World,
        actors: &mut QueryState<ActorQuery, ActorFilter>,
        players: &mut QueryState<PlayerQuery, PlayerFilter>,
    ) {
        self.actors.clear();
        self.actors.extend(actors.iter(world).map(
            |(entity, position, body, pushable, vehicle, (mob, stand), stackable)| Near {
                entity,
                feet: position.0,
                aabb: Aabb::from_feet(position.0, body.width, body.height),
                pushable: pushable.is_some_and(|pushable| pushable.by_entity),
                class: vehicle.map(|it| it.class),
                stackable,
                mob: mob || stand,
                sneaking: false,
            },
        ));
        self.actors.extend(
            players
                .iter(world)
                .filter(|(_, _, _, mode)| *mode != Some(&GameMode::Spectator))
                .map(|(entity, position, state, _)| {
                    let feet = position.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
                    Near {
                        entity,
                        feet,
                        aabb: Aabb::from_feet(feet, PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT),
                        pushable: false,
                        class: None,
                        stackable: false,
                        mob: false,
                        sneaking: state.is_some_and(|state| state.sneaking),
                    }
                }),
        );
        self.actors
            .sort_by(|a, b| a.aabb.min.x.total_cmp(&b.aabb.min.x));
        self.widest = self
            .actors
            .iter()
            .map(|near| near.aabb.max.x - near.aabb.min.x)
            .fold(0.0, f64::max);
    }

    /// The actors whose box touches `area`.
    fn touching(&self, area: Aabb) -> impl Iterator<Item = &Near> {
        let first = area.min.x - self.widest;
        let from = self.actors.partition_point(|near| near.aabb.min.x < first);
        self.actors[from..]
            .iter()
            .take_while(move |near| near.aabb.min.x < area.max.x)
            .filter(move |near| area.intersects(&near.aabb))
    }

    /// The boxes of the stackable actors around `area`, where they are now:
    /// `vehicle` rests on them and stops at them. Not its own riders'.
    pub(super) fn stackable(&self, world: &World, vehicle: Entity, area: &Aabb) -> Vec<Aabb> {
        self.touching(area.inflate(DVec3::ONE))
            .filter(|near| near.stackable && near.entity != vehicle)
            .filter(|near| mount_of(world, near.entity) != Some(vehicle))
            .take(MOST_TOUCHED)
            .filter_map(|near| box_of(world, near.entity))
            .collect()
    }
}

/// Who rides a vehicle and who left it lately.
#[derive(Debug, Clone, Default)]
pub(crate) struct Boarding {
    riders: Vec<Entity>,
    left: Vec<(Entity, u64)>,
}

impl Boarding {
    /// Note who got off since `riders` were last noted.
    fn follow(&mut self, riders: &[Entity], now: u64) {
        self.left
            .retain(|(_, tick)| now.saturating_sub(*tick) < REBOARD_TICKS);
        for rider in &self.riders {
            if !riders.contains(rider) {
                self.left.push((*rider, now));
            }
        }
        if self.riders != riders {
            self.riders = riders.to_vec();
        }
    }

    fn left_lately(&self, actor: Entity) -> bool {
        self.left.iter().any(|(entity, _)| *entity == actor)
    }
}

/// Note who rides `vehicle`: before it moves, so that who a rail throws out
/// was known to ride it, and after.
pub(super) fn follow_riders(world: &mut World, vehicle: Entity, now: u64) {
    let riders = riders_of(world, vehicle).to_vec();
    if let Some(mut state) = world.get_mut::<Vehicle>(vehicle) {
        state.boarding.follow(&riders, now);
    }
}

/// `vehicle` pulls the mobs around it in, and pushes the rest.
pub(super) fn around(world: &mut World, vehicle: Entity, nearby: &Nearby, now: u64) {
    follow_riders(world, vehicle, now);
    let Some(aabb) = box_of(world, vehicle) else {
        return;
    };
    let area = aabb.inflate(DVec3::new(REACH, 0.0, REACH));
    // The other vehicles have moved since they were listed. In a heap only as many are
    // looked up as it takes.
    let touched: Vec<Near> = nearby
        .touching(area.inflate(DVec3::ONE))
        .filter(|near| near.entity != vehicle)
        .filter_map(|near| {
            let mut near = *near;
            if near.class.is_some()
                && let Some(now) = box_of(world, near.entity)
            {
                near.aabb = now;
                near.feet = now.feet();
            }
            area.intersects(&near.aabb).then_some(near)
        })
        .take(MOST_TOUCHED)
        .collect();
    for near in touched {
        // Broken or seated since the actors were listed.
        if world.get_entity(near.entity).is_err() || mount_of(world, near.entity).is_some() {
            continue;
        }
        // Who came down on a boat lies on it, and is not taken in.
        let on_top = near.aabb.min.y > aabb.max.y - ON_TOP;
        if on_top || !pull_in(world, vehicle, &near) {
            push(world, vehicle, &near);
        }
    }
}

/// Seat a mob that touches `vehicle` if there is room for it.
fn pull_in(world: &mut World, vehicle: Entity, near: &Near) -> bool {
    let pulls = near.mob
        && world
            .get::<RideableConfig>(vehicle)
            .is_some_and(|config| config.pulls_in)
        && world
            .get::<Vehicle>(vehicle)
            .is_some_and(|state| !state.boarding.left_lately(near.entity))
        // A mob that carries someone goes on carrying it.
        && riders_of(world, near.entity).is_empty()
        && !stays_out(world, vehicle, near.entity);
    pulls && mount(world, near.entity, vehicle, Asked::Placed).is_ok()
}

/// Whether `vehicle` leaves `mob` where it is although it touches it and would
/// fit: which kinds is all that is known, BDS 1.26.51's definitions do not say
/// it (`data/measured/mobs/pushed.json`, `seats`). A boat does not fish.
fn stays_out(world: &World, vehicle: Entity, mob: Entity) -> bool {
    let Some(kind) = world.get::<MobKind>(mob) else {
        return true;
    };
    let cart = world
        .get::<Vehicle>(vehicle)
        .is_some_and(|it| it.class == VehicleClass::Minecart);
    // An actor of a pack is none of the game's own.
    let Some(actor_type) = kind.0.actor_type else {
        return false;
    };
    match actor_type {
        ActorType::Cod
        | ActorType::Salmon
        | ActorType::Tropicalfish
        | ActorType::Pufferfish
        | ActorType::Dolphin
        | ActorType::Bat
        | ActorType::Creaking
        | ActorType::Warden
        | ActorType::Npc
        | ActorType::Tnt
        | ActorType::Wither
        | ActorType::SulfurCube => true,
        ActorType::Squid
        | ActorType::GlowSquid
        | ActorType::Tadpole
        | ActorType::Guardian
        | ActorType::Nautilus
        | ActorType::ZombieNautilus
        | ActorType::ArmorStand => !cart,
        ActorType::WanderingTrader => cart,
        _ => false,
    }
}

fn push(world: &mut World, vehicle: Entity, near: &Near) {
    let own = world.get::<Vehicle>(vehicle).map(|state| state.class);
    // A cart that ran into a boat stood at it, and neither moved again (measured).
    if near.class.is_some() && near.class != own {
        return;
    }
    let Some(presets) = world.get::<PushPresets>(vehicle).cloned() else {
        return;
    };
    let facts = MobFacts {
        world,
        entity: vehicle,
        other: Some(near.entity),
    };
    let Some(preset) = presets.0.iter().find(|preset| {
        preset
            .filter
            .as_ref()
            .is_none_or(|filter| filter.evaluate(&facts))
    }) else {
        return;
    };
    let cancelled = match preset.mode {
        // "Sneak-based cancellation" of the published preset.
        PushMode::LegacyBoat => near.sneaking,
        PushMode::LegacyMinecart => false,
        PushMode::None | PushMode::Default | PushMode::Ball => true,
    };
    let Some(feet) = world.get::<Position>(vehicle).map(|position| position.0) else {
        return;
    };
    let way = (near.feet - feet).with_y(0.0);
    let distance = way.length();
    if cancelled || distance < preset.min_distance || distance == 0.0 {
        return;
    }
    let toward = way / distance;
    let force = toward * (1.0 / distance).min(1.0) * preset.strength;
    if preset.mode == PushMode::LegacyMinecart && near.class.is_some() {
        let part = force * preset.own_share;
        meet(world, vehicle, near.entity, toward, part);
        return;
    }
    add(world, vehicle, -force * preset.own_share);
    if near.pushable {
        add(world, near.entity, force * preset.other_share);
    }
}

/// Push `actor` along the ground by `by`, to no more than [`MOST_PUSHED`] or
/// the speed it has.
fn add(world: &mut World, actor: Entity, by: DVec3) {
    if let Some(mut velocity) = world.get_mut::<Velocity>(actor) {
        let before = velocity.0.with_y(0.0);
        let most = before.length().max(MOST_PUSHED);
        let after = (before + by.with_y(0.0)).clamp_length_max(most);
        velocity.0 = after.with_y(velocity.0.y);
    }
}

/// Two carts in line: each keeps a fifth of its speed, gets the mean of both, and is
/// pushed off the other. Measured (BDS 1.26.51, `data/measured/mobs/pushed.json`, `run
/// into`): each of the two does this to both once a tick. Two at rest part at 0.06; two
/// that go along together get faster and faster.
fn meet(world: &mut World, cart: Entity, other: Entity, toward: DVec3, force: DVec3) {
    // Either may still lie as it was set down, across its rails.
    let in_line = [cart, other].into_iter().any(|cart| {
        let faces = world
            .get::<Rotation>(cart)
            .map_or(DVec3::X, |rotation| super::boat::bow(rotation.yaw));
        toward.dot(faces).abs() >= IN_LINE
    });
    if !in_line {
        return;
    }
    let speed = |world: &World, cart| world.get::<Velocity>(cart).map(|velocity| velocity.0);
    let (Some(own), Some(theirs)) = (speed(world, cart), speed(world, other)) else {
        return;
    };
    let mean = ((own + theirs) / 2.0).with_y(0.0);
    for (cart, before, part) in [(cart, own, -force), (other, theirs, force)] {
        let kept = before.with_y(0.0) * KEPT_IN_LINE;
        let after = (kept + mean + part).clamp_length_max(MOST_MET);
        if let Some(mut velocity) = world.get_mut::<Velocity>(cart) {
            velocity.0 = after.with_y(before.y);
        }
    }
}
