//! Firework rockets (`minecraft:fireworks_rocket`).
//!
//! A rocket used on a block flies up from the clicked face; one used in the
//! air by a gliding player stays with the player and pushes its glide
//! ([`super::firework_boost`]). Either is used up outside creative. One a
//! crossbow shot ([`shoot`]) flies straight on at a steady speed and goes off
//! at the first actor it meets.
//!
//! Measured on BDS 1.26.51 (a rocket on a block and two in a glide,
//! `item_use/testdata/bds-rockets.jsonl`, replayed by the item use tests, and
//! the retained summon `operator/summons/fireworks_rocket.bin`):
//! - its actor data carries the item's NBT compound (empty for a summon), the
//!   way it flies (up, or nowhere on a player) and the actor ID of the player
//!   it is on (-1 without one);
//! - it starts with about a thousandth of a block per tick in a random
//!   direction, plus 0.03 up when it is free, and every tick a free rocket's
//!   velocity becomes `v x 1.05 + 0.03 up` (all 26 recorded moves, within a
//!   rounding step). One on a player is at the player's eyes with its
//!   velocity;
//! - `launch` plays a tick after it appeared, where its first move took it (a
//!   player's: where it was launched);
//! - it lives 31, 23 and 25 ticks with flight 1, then `ActorEvent`
//!   `FireworksExplode` and it is gone.
//!
//! Not measured, from public references: the draw of its lifetime
//! ([`lifetime`]), that one with stars explodes when a block stops it, the
//! sounds of its stars and what they hurt ([`hurt_around`]), and everything
//! about a shot one.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use jolyne::valentine::types::{
    DataItemCompoundTagPayload, DataItemEntryPayload, DataItemVec3Payload, EnumsActorEvent,
    EnumsDataItemType, Vec3,
};
use rand::Rng;
use tracing::warn;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::{NBTTag, encoding::NetworkLittleEndian, tag};

use super::ProjectileFlight;
use super::launch::{gaussian, heading, view_direction};
use super::neighbours::Neighbours;
use super::segment_entry;
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{
    GameMode, Health, OnGround, PhysicsBody, Player, PlayerInput, PlayerState, Position, Rotation,
    RuntimeEntityId, Velocity,
};
use crate::entity::definition::components::RawCollisionBox;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::sensing::can_see;
use crate::entity::mob::combat::{Hit, hurt_mob, send_actor_event};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::net::network::record_spawn_state;
use crate::entity::mob::net::sound::{play_level_sound, queue_synced_sound};
use crate::entity::mob::persistence::loose::remember_owner;
use crate::entity::mob::state::Dead;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::entity::player_life::hurt_player;
use crate::entity::systems::physics::move_aabb;
use crate::item::ItemStack;
use crate::item::enchant::item_tag;
use crate::registry::collision::Aabb;
use crate::server::game::client_packets::permissions::may_hurt;

/// A free rocket's upward gain per tick, and its velocity's growth.
const THRUST: f64 = 0.03;
const GROWTH: f64 = 1.05;
/// The gaussian share of its first velocity, per axis.
const SPREAD: f64 = 0.001;
/// The first upward velocity of a summoned rocket.
const SUMMONED_RISE: f64 = 0.02;
/// The speed of a rocket a crossbow shot, blocks a tick, its spread per axis,
/// how far under the shooter's eyes it starts and how far from its middle it
/// meets an actor (Java Edition; none is measured on BDS).
const SHOT_SPEED: f64 = 1.6;
const SHOT_SPREAD: f64 = 0.0172275;
const SHOT_DROP: f64 = 0.15;
const SHOT_REACH: f64 = 0.3;

/// The most a rocket is taken to carry, whatever its NBT says: the seven
/// stars that fit a crafting grid beside the paper and one gunpowder, eight
/// dyes a star, three gunpowder.
pub(crate) const MAX_STARS: usize = 7;
pub(crate) const MAX_DYES: usize = 8;
pub(crate) const MAX_FLIGHT: u8 = 3;

/// The width and height of a rocket (its `minecraft:collision_box`), and what
/// is kept between it and the block it is launched from.
const ROCKET_SIZE: f64 = 0.25;
const CLEARANCE: f64 = 1.0e-3;

/// How far a rocket's stars hurt, and how hard: 5, and 2 a star.
const BLAST_RADIUS: f64 = 5.0;
const BLAST_DAMAGE: f32 = 5.0;
const STAR_DAMAGE: f32 = 2.0;

/// One firework star.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Star {
    pub(crate) dyes: Vec<u8>,
    pub(crate) fade: Vec<u8>,
    pub(crate) flicker: bool,
    pub(crate) trail: bool,
    pub(crate) shape: u8,
}

/// The large ball's shape number.
const LARGE_BALL: u8 = 1;

impl Star {
    /// The star a firework star item's compound carries.
    pub(crate) fn of(item: &tag::Compound) -> Option<Self> {
        match item.0.get("FireworksItem") {
            Some(NBTTag::Compound(star)) => Some(Self::read(star)),
            _ => None,
        }
    }

    fn read(star: &tag::Compound) -> Self {
        let byte = |key: &str| match star.0.get(key) {
            Some(NBTTag::Byte(value)) => value.0,
            _ => 0,
        };
        let dyes = |key: &str| match star.0.get(key) {
            Some(NBTTag::ByteArray(dyes)) => dyes.0.iter().copied().take(MAX_DYES).collect(),
            _ => Vec::new(),
        };
        Self {
            dyes: dyes("FireworkColor"),
            fade: dyes("FireworkFade"),
            flicker: byte("FireworkFlicker") != 0,
            trail: byte("FireworkTrail") != 0,
            shape: byte("FireworkType"),
        }
    }

    pub(crate) fn tag(&self) -> NBTTag {
        let byte = |value: u8| NBTTag::Byte(tag::Byte(value));
        compound([
            (
                "FireworkColor",
                NBTTag::ByteArray(tag::ByteArray(self.dyes.clone())),
            ),
            (
                "FireworkFade",
                NBTTag::ByteArray(tag::ByteArray(self.fade.clone())),
            ),
            ("FireworkFlicker", byte(u8::from(self.flicker))),
            ("FireworkTrail", byte(u8::from(self.trail))),
            ("FireworkType", byte(self.shape)),
        ])
    }
}

fn compound<const N: usize>(entries: [(&str, NBTTag); N]) -> NBTTag {
    NBTTag::Compound(tag::Compound(
        entries
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    ))
}

/// What a rocket item carries (its `Fireworks` compound), cut to what a
/// crafted one can hold.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Fireworks {
    pub flight: u8,
    pub stars: Vec<Star>,
}

impl Fireworks {
    /// `None` for an item without the compound.
    pub fn of(stack: &ItemStack) -> Option<Self> {
        Self::in_tag(&item_tag(stack)?)
    }

    /// What the user data `tag` of a rocket item carries.
    pub(crate) fn in_tag(tag: &tag::Compound) -> Option<Self> {
        match tag.0.get("Fireworks") {
            Some(NBTTag::Compound(fireworks)) => Some(Self::read(fireworks)),
            _ => None,
        }
    }

    fn read(fireworks: &tag::Compound) -> Self {
        let flight = match fireworks.0.get("Flight") {
            Some(NBTTag::Byte(flight)) => ((flight.0 as i8).max(0) as u8).min(MAX_FLIGHT),
            _ => 0,
        };
        let stars = match fireworks.0.get("Explosions") {
            Some(NBTTag::List(stars)) => stars
                .0
                .iter()
                .take(MAX_STARS)
                .filter_map(|star| match star {
                    NBTTag::Compound(star) => Some(Star::read(star)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        Self { flight, stars }
    }

    /// The compound of the rocket's item.
    pub(crate) fn tag(&self) -> NBTTag {
        compound([("Fireworks", self.body())])
    }

    fn body(&self) -> NBTTag {
        compound([
            (
                "Explosions",
                NBTTag::List(tag::List(self.stars.iter().map(Star::tag).collect())),
            ),
            ("Flight", NBTTag::Byte(tag::Byte(self.flight))),
        ])
    }
}

/// Ticks a rocket of `flight` lives: ten for each flight and one more ten,
/// and two draws of up to 5 and 6 (public reference; the three recorded
/// rockets are inside).
pub fn lifetime(flight: u8, rng: &mut impl Rng) -> u64 {
    10 * (u64::from(flight) + 1) + rng.gen_range(0..6u64) + rng.gen_range(0..7u64)
}

/// The most [`lifetime`] draws.
const LONGEST_LIFE: u64 = 10 * (MAX_FLIGHT as u64 + 1) + 5 + 6;

/// A flying rocket.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct Rocket {
    /// Ticks after its launch it explodes.
    life: u64,
    /// The player it is on.
    rider: Option<Entity>,
    stars: Vec<Star>,
    /// A crossbow shot it: it flies straight and goes off at an actor.
    shot: bool,
}

impl Rocket {
    /// Whether a crossbow shot it.
    pub(crate) fn is_shot(&self) -> bool {
        self.shot
    }

    /// Whether it is on a gliding player.
    pub fn is_ridden(&self) -> bool {
        self.rider.is_some()
    }
}

/// Turn a rocket that just spawned into one of `fireworks`, on `rider`, free
/// or `shot`. A summoned one has no item.
fn fit(
    world: &mut World,
    rocket: Entity,
    fireworks: Option<&Fireworks>,
    rider: Option<Entity>,
    velocity: DVec3,
    shot: bool,
) -> u64 {
    let way = if rider.is_some() {
        DVec3::ZERO
    } else if shot {
        velocity.normalize_or_zero()
    } else {
        DVec3::Y
    };
    let rider_id = rider
        .and_then(|rider| world.get::<RuntimeEntityId>(rider))
        .map_or(-1, |id| id.0);
    let flight = fireworks.map_or(0, |fireworks| fireworks.flight);
    let life = lifetime(flight, &mut world.get_resource_or_init::<EntityRandom>().0);
    let tag = fireworks.map_or_else(|| compound([]), Fireworks::tag);
    let mut nbt = Vec::new();
    if let Err(error) = tag.write(&mut nbt, NetworkLittleEndian) {
        warn!(%error, "A rocket's fireworks did not encode");
        nbt = b"\n\0\0".to_vec();
    }
    let mut entity = world.entity_mut(rocket);
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_payload(
            ids::DISPLAY_TILE_RUNTIME_ID,
            DataItemEntryPayload::DataItemCompoundTagPayload(DataItemCompoundTagPayload {
                type_: EnumsDataItemType::Compoundtag,
                value: jolyne::valentine::bedrock::codec::Nbt(nbt.into()),
            }),
        );
        metadata.set_payload(
            ids::DISPLAY_OFFSET,
            DataItemEntryPayload::DataItemVec3Payload(DataItemVec3Payload {
                type_: EnumsDataItemType::Vec3,
                value: Vec3 {
                    x: way.x as f32,
                    y: way.y as f32,
                    z: way.z as f32,
                },
            }),
        );
        metadata.set_long(ids::CUSTOM_DISPLAY, rider_id);
    }
    entity.insert((
        Velocity(velocity),
        Rocket {
            life,
            rider,
            stars: fireworks.map_or_else(Vec::new, |fireworks| fireworks.stars.clone()),
            shot,
        },
    ));
    life
}

/// A rocket as `/summon` makes it: free, without an item.
pub(super) fn fit_summoned(world: &mut World, rocket: Entity) {
    if world.get::<Rocket>(rocket).is_none() {
        fit(world, rocket, None, None, DVec3::Y * SUMMONED_RISE, false);
    }
}

/// The ticks `rocket` lives and its stars as its item has them, for its saved
/// record. Its flight only counted for how long it lives.
pub(crate) fn saved(world: &World, rocket: Entity) -> Option<(u64, NBTTag)> {
    let rocket = world.get::<Rocket>(rocket)?;
    let fireworks = Fireworks {
        flight: 0,
        stars: rocket.stars.clone(),
    };
    Some((rocket.life, fireworks.body()))
}

/// Make a loaded `rocket` fly on as it was saved, on nobody.
pub(crate) fn restore(
    world: &mut World,
    rocket: Entity,
    life: Option<u64>,
    fireworks: Option<&tag::Compound>,
    shot: bool,
) {
    let velocity = world.get::<Velocity>(rocket).map_or(DVec3::ZERO, |v| v.0);
    let fireworks = fireworks.map(Fireworks::read);
    let drawn = fit(world, rocket, fireworks.as_ref(), None, velocity, shot);
    if let Some(mut rocket) = world.get_mut::<Rocket>(rocket) {
        rocket.life = life.map_or(drawn, |life| life.min(LONGEST_LIFE));
    }
}

/// Launch a rocket that carries `fireworks` at `at`, on `rider` or free; the
/// ticks it lives.
fn launch(
    world: &mut World,
    fireworks: Option<&Fireworks>,
    at: DVec3,
    rider: Option<Entity>,
) -> Option<u64> {
    let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
    let mut velocity = DVec3::new(gaussian(rng), gaussian(rng), gaussian(rng)) * SPREAD;
    if rider.is_none() {
        velocity.y += THRUST;
    }
    let (_, life) = set_off(world, fireworks, at, rider, velocity, false)?;
    Some(life)
}

/// `shooter`'s crossbow shoots a rocket of `fireworks`, turned `turn` degrees
/// from where it looks; whether it flew.
pub(crate) fn shoot(
    world: &mut World,
    shooter: Entity,
    fireworks: Option<&Fireworks>,
    turn: f32,
) -> bool {
    let (Some(eyes), Some(look)) = (
        world.get::<Position>(shooter).map(|eyes| eyes.0),
        world.get::<Rotation>(shooter).copied(),
    ) else {
        return false;
    };
    let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
    let spread = DVec3::new(gaussian(rng), gaussian(rng), gaussian(rng)) * SHOT_SPREAD;
    let velocity = (view_direction(look.yaw + turn, look.pitch) + spread) * SHOT_SPEED;
    let start = eyes - DVec3::Y * SHOT_DROP;
    let Some((rocket, _)) = set_off(world, fireworks, start, None, velocity, true) else {
        return false;
    };
    if let Some(mut flight) = world.get_mut::<ProjectileFlight>(rocket) {
        flight.owner = Some(shooter);
    }
    remember_owner(world, rocket, shooter);
    true
}

/// Spawn a rocket at `at` with its first `velocity`; it and the ticks it lives.
fn set_off(
    world: &mut World,
    fireworks: Option<&Fireworks>,
    at: DVec3,
    rider: Option<Entity>,
    velocity: DVec3,
    shot: bool,
) -> Option<(Entity, u64)> {
    let rocket = match spawn_mob(
        world,
        ActorType::FireworksRocket.name(),
        at,
        0.0,
        SpawnCause::Spawned,
    ) {
        Ok(rocket) => rocket,
        Err(error) => {
            warn!(%error, "Launching a firework rocket failed");
            return None;
        }
    };
    let life = fit(world, rocket, fireworks, rider, velocity, shot);
    let (yaw, pitch) = heading(velocity);
    world
        .entity_mut(rocket)
        .insert(Rotation::with_head_yaw(yaw, pitch, 0.0));
    // Its first viewers see it as launched.
    record_spawn_state(world, rocket, Some(false));
    Some((rocket, life))
}

/// Launch a rocket of `stack` from the middle of the face of `block` towards
/// `out`; whether it flew. BDS 1.26.51 launched one from (0.5, -60, 2.5) for
/// a click on the top of the block below; from the other faces it starts just
/// clear of the block, and where a click off the middle launches is not
/// measured.
pub fn launch_from_block(world: &mut World, stack: &ItemStack, block: IVec3, out: IVec3) -> bool {
    let (up, down) = (out == IVec3::Y, out == IVec3::NEG_Y);
    let clear = match (up, down) {
        (true, _) => 0.0,
        (_, true) => ROCKET_SIZE + CLEARANCE,
        _ => ROCKET_SIZE / 2.0 + CLEARANCE,
    };
    let middle = block.as_dvec3() + DVec3::splat(0.5);
    let at = middle + out.as_dvec3() * (0.5 + clear);
    launch(world, Fireworks::of(stack).as_ref(), at, None).is_some()
}

/// Let a rocket off at `at` that comes from no item (a villager's).
pub(crate) fn launch_free(world: &mut World, fireworks: Fireworks, at: DVec3) {
    launch(world, Some(&fireworks), at, None);
}

/// Use a rocket of `stack` in the air: a gliding player is pushed by it,
/// anyone else keeps it. Whether it flew.
pub fn launch_from_hand(world: &mut World, player: Entity, stack: &ItemStack) -> bool {
    if !world
        .get::<PlayerState>(player)
        .is_some_and(|state| state.gliding)
    {
        return false;
    }
    let Some(eyes) = world.get::<Position>(player).map(|eyes| eyes.0) else {
        return false;
    };
    let Some(life) = launch(world, Fireworks::of(stack).as_ref(), eyes, Some(player)) else {
        return false;
    };
    super::firework_boost::start(world, player, life);
    true
}

/// A rocket this tick: the player it is on, its age, and whether its time is
/// over.
type Flown = (Entity, Option<Entity>, u64, bool);

/// Whom a shot rocket may meet.
pub type Meets = (
    Entity,
    &'static Position,
    Option<&'static PhysicsBody>,
    Option<&'static GameMode>,
    Has<Player>,
);
pub type Living = (
    Or<(
        With<Player>,
        (With<MobKind>, With<PhysicsBody>, With<Health>),
    )>,
    Without<Dead>,
);

/// Reused per-tick buffers.
#[derive(Default)]
pub struct Scratch {
    due: Vec<Flown>,
    neighbours: Neighbours,
    near: Vec<Entity>,
}

/// The living actors of this tick, by chunk.
struct Targets<'a, 'w> {
    living: &'a mut QueryState<Meets, Living>,
    scratch: &'w mut Scratch,
}

/// System (exclusive): fly every rocket one tick and explode those whose
/// time is over.
pub fn tick_rockets(
    world: &mut World,
    rockets: &mut QueryState<(Entity, &Rocket, &ProjectileFlight)>,
    living: &mut QueryState<Meets, Living>,
    mut scratch: Local<Scratch>,
) {
    let now = world.resource::<TickCounter>().current;
    let mut due = std::mem::take(&mut scratch.due);
    due.extend(rockets.iter(world).map(|(rocket, state, flight)| {
        let age = now.saturating_sub(flight.launched_tick);
        (rocket, state.rider, age, age >= state.life)
    }));
    // Once for all rockets, and only when a crossbow shot one of them.
    if rockets.iter(world).any(|(_, rocket, _)| rocket.shot) {
        let met = living.iter(world).map(|(actor, at, body, _, player)| {
            let aabb = box_of(at, body, player);
            (actor, at.0, aabb.max.x - aabb.min.x)
        });
        scratch.neighbours.gather(met);
    }
    let mut targets = Targets {
        living,
        scratch: &mut scratch,
    };
    for (rocket, rider, age, spent) in due.drain(..) {
        if spent {
            explode(world, rocket);
            continue;
        }
        let Some(start) = world.get::<Position>(rocket).map(|p| p.0) else {
            continue;
        };
        let shot = world.get::<Rocket>(rocket).is_some_and(Rocket::is_shot);
        let met = match rider {
            Some(rider) => {
                follow(world, rocket, rider);
                Met::Nothing
            }
            None => fly(world, rocket, shot, &mut targets),
        };
        if age == 0 {
            let at = match rider {
                Some(_) => start,
                None => world.get::<Position>(rocket).map_or(start, |p| p.0),
            };
            queue_synced_sound(world, None, at, "launch", -1);
        }
        let goes_off = match met {
            Met::Nothing => false,
            Met::Block => world
                .get::<Rocket>(rocket)
                .is_some_and(|rocket| !rocket.stars.is_empty()),
            Met::Actor => true,
        };
        if goes_off {
            explode(world, rocket);
        }
    }
    targets.scratch.due = due;
}

/// Keep a rocket at its player's eyes, with its velocity and, as BDS reports
/// it, on the ground. One whose player left stays where it is until it
/// explodes.
fn follow(world: &mut World, rocket: Entity, rider: Entity) {
    let Some(eyes) = world.get::<Position>(rider).copied() else {
        return;
    };
    let velocity = world
        .get::<PlayerInput>(rider)
        .map_or(DVec3::ZERO, |input| input.velocity);
    world
        .entity_mut(rocket)
        .insert((Position(eyes.0), Velocity(velocity), OnGround(true)));
}

/// What a rocket's flight of a tick ended at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Met {
    Nothing,
    Block,
    Actor,
}

/// Fly a free or `shot` rocket one tick.
fn fly(world: &mut World, rocket: Entity, shot: bool, targets: &mut Targets<'_, '_>) -> Met {
    let (Some(feet), Some(velocity)) = (
        world.get::<Position>(rocket).map(|p| p.0),
        world.get::<Velocity>(rocket).map(|v| v.0),
    ) else {
        return Met::Nothing;
    };
    let velocity = if shot {
        velocity
    } else {
        velocity * GROWTH + DVec3::Y * THRUST
    };
    let (width, height) = world
        .get::<RawCollisionBox>(rocket)
        .map_or((0.0, 0.0), |b| (f64::from(b.width), f64::from(b.height)));
    let moved = move_aabb(
        world,
        Aabb::from_feet(feet, width, height),
        velocity,
        0.0,
        false,
    );
    let struck = shot
        .then(|| {
            let middle = feet + DVec3::Y * (height / 2.0);
            first_met(world, rocket, middle, moved.moved, targets)
        })
        .flatten();
    let end = struck.map_or_else(|| moved.aabb.feet(), |share| feet + moved.moved * share);
    // It keeps the rotation it was launched with.
    world
        .entity_mut(rocket)
        .insert((Position(end), Velocity(velocity)));
    if struck.is_some() {
        Met::Actor
    } else if moved.moved.distance_squared(velocity) > 1.0e-9 {
        Met::Block
    } else {
        Met::Nothing
    }
}

/// How far along `way` from `from` a shot rocket meets the first living actor
/// but its shooter, as a share of the way.
fn first_met(
    world: &World,
    rocket: Entity,
    from: DVec3,
    way: DVec3,
    targets: &mut Targets<'_, '_>,
) -> Option<f64> {
    let shooter = world
        .get::<ProjectileFlight>(rocket)
        .and_then(|flight| flight.owner);
    let reach = DVec3::splat(SHOT_REACH);
    let path = Aabb::new(from.min(from + way), from.max(from + way)).inflate(reach);
    let Scratch {
        neighbours, near, ..
    } = &mut *targets.scratch;
    neighbours.around(&path, near);
    near.iter()
        .filter(|actor| Some(**actor) != shooter)
        .filter_map(|actor| {
            // One that died or left since they were gathered is met no more.
            let (_, at, body, mode, player) = targets.living.get(world, *actor).ok()?;
            if player && mode.is_some_and(|mode| !mode.has_collision()) {
                return None;
            }
            let aabb = box_of(at, body, player);
            segment_entry(&aabb.inflate(reach), from, way)
        })
        .min_by(f64::total_cmp)
}

/// The box a rocket meets of an actor.
fn box_of(at: &Position, body: Option<&PhysicsBody>, player: bool) -> Aabb {
    match body.filter(|_| !player) {
        Some(body) => Aabb::from_feet(at.0, body.width, body.height),
        None => crate::server::game::player_box(at.0),
    }
}

/// The rocket goes off: its event, its stars' sounds and damage, and it is
/// gone.
fn explode(world: &mut World, rocket: Entity) {
    send_actor_event(world, rocket, EnumsActorEvent::FireworksExplode, 0);
    let state = world.get::<Rocket>(rocket).cloned();
    let at = world.get::<Position>(rocket).map(|p| p.0);
    let shooter = world
        .get::<ProjectileFlight>(rocket)
        .and_then(|flight| flight.owner)
        .filter(|shooter| world.get_entity(*shooter).is_ok());
    world.despawn(rocket);
    let (Some(state), Some(at)) = (state, at) else {
        return;
    };
    for star in &state.stars {
        let sound = if star.shape == LARGE_BALL {
            "large.blast"
        } else {
            "blast"
        };
        play_level_sound(world, None, at, sound, -1);
        if star.flicker {
            play_level_sound(world, None, at, "twinkle", -1);
        }
    }
    if !state.stars.is_empty() {
        let damage = BLAST_DAMAGE + STAR_DAMAGE * state.stars.len() as f32;
        hurt_around(world, at, (state.rider, shooter), damage);
    }
}

/// The stars of a rocket at `at` hurt the player it is on in full and every
/// living actor within [`BLAST_RADIUS`] that they see, by `damage` times the
/// root of the share of the radius left (public reference, not measured on
/// BDS). `shooter` is who shot it with a crossbow: the hits are theirs.
fn hurt_around(
    world: &mut World,
    at: DVec3,
    (rider, shooter): (Option<Entity>, Option<Entity>),
    damage: f32,
) {
    let mut hurt: Vec<(Entity, bool, f32)> = Vec::new();
    let mut reached = |world: &World, actor, player, feet: DVec3, height: f64| {
        let distance = feet.distance(at);
        if Some(actor) == rider {
            hurt.push((actor, player, damage));
        } else if distance <= BLAST_RADIUS
            && [0.0, 0.5]
                .iter()
                .any(|share| can_see(world, at, feet + DVec3::Y * (height * share)))
        {
            let share = ((BLAST_RADIUS - distance) / BLAST_RADIUS).sqrt() as f32;
            hurt.push((actor, player, damage * share));
        }
    };
    let mut players = world
        .query_filtered::<(Entity, &Position, Option<&GameMode>), (With<Player>, Without<Dead>)>();
    let mut mobs = world.query_filtered::<(Entity, &Position, &PhysicsBody), (With<MobKind>, With<Health>, Without<Dead>)>();
    let world_ref: &World = world;
    for (player, eyes, mode) in players.iter(world_ref) {
        if mode.is_none_or(GameMode::allows_damage) {
            let feet = eyes.0 - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
            let height = crate::entity::mob::constants::PLAYER_BOX_HEIGHT;
            reached(world_ref, player, true, feet, height);
        }
    }
    for (mob, feet, body) in mobs.iter(world_ref) {
        reached(world_ref, mob, false, feet.0, body.height);
    }
    // The rider answers for the rocket it rides, and a player for the one it shot.
    let answers = rider.or(shooter);
    hurt.retain(|(actor, ..)| answers.is_none_or(|by| by == *actor || may_hurt(world, by, *actor)));
    for (actor, player, damage) in hurt {
        let attacker = shooter.filter(|shooter| *shooter != actor);
        let hit = Hit {
            damage,
            cause: ActorDamageCause::Fireworks,
            attacker,
            by_player: attacker.is_some_and(|by| world.get::<Player>(by).is_some()),
            knockback_from: (Some(actor) != rider).then_some(at),
            knockback_power: KnockbackPower::DEFAULT,
        };
        if player {
            hurt_player(world, actor, &hit);
        } else {
            hurt_mob(world, actor, hit);
        }
    }
}
