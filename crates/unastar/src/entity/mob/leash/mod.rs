//! Leads: what holds a mob, how the lead pulls it and when it comes off.
//!
//! A mob on a lead carries [`Leashed`]. Its holder is a player, a leash knot
//! on a fence ([`knot`]) or another mob (`minecraft:leashable_to`). Players
//! put leads on and take them off through `mob::interaction::leash`.
//!
//! Every tick ([`tick_leashes`]) a lead is held against the distances of its
//! [`LeashRules`]:
//!
//! - past `soft_distance` the mob walks to its holder (`mob::ai::leash`);
//! - past `hard_distance` the lead pulls it ([`pull`]) and off what it rides,
//!   and a `quad_dampened` one turns it the way its holder faces ([`align`]);
//! - past `max_distance` the lead breaks.
//!
//! The first and the last count from the holder's feet to the mob's. What pulls is
//! the length of the lead itself, from the middle of the front of the mob's box to
//! the middle of its holder's ([`lead_way`]). Measured: BDS 1.26.51,
//! `unastar-data/data/measured/technical/lead_pull.json`.
//!
//! A lead that comes off drops as an item one block above the mob's feet,
//! its actor data `LEASH_HOLDER` is -1 again and `LEASHED` is cleared (BDS
//! 1.26.51, `testdata/bds-1.26.51-lead-name-tag.jsonl`). It comes off when it
//! breaks, when a player takes it off or cuts it, when the mob dies or stops
//! being leashable, and when its holder dies, leaves the game, turns
//! spectator, may no longer use things (a visitor) or is removed. A lead
//! shorter than the way to its holder is not put on at all.
//!
//! A holder in an unloaded chunk is none of these. A lead to a knot or a mob
//! names its holder by the id it is stored under, waits while the holder is
//! not loaded and is held again when it is. It breaks only once everything
//! within its length is loaded and the holder is not there
//! ([`find_holders`]). The same path ties a loaded mob back to its holder,
//! and drops the lead of a mob saved while a player led it.

pub mod knot;

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use jolyne::valentine::types::EnumsActorEvent;
use unastar_data::actor_components::body::LeashSpringType;

use super::MobKind;
use super::ai::{set_flag, wire_actor_id};
use super::components::leash::LostLeashableTo;
use super::components::{LeashRules, LeashableConfig};
use super::constants::PLAYER_BOX_HEIGHT;
use super::events::MobFacts;
use super::interaction::fire_self_event;
use super::interaction::interact::broadcast_actor_event;
use super::net::sound::play_level_sound;
use super::persistence::{MobUniqueId, mark_exchanged, unique_id};
use super::state::{Dead, Persistent};
use crate::ecs::TickCounter;
use crate::entity::components::{
    GameMode, Health, PhysicsBody, Player, Position, Rotation, Velocity,
};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::item_drop::PLAYER_EYE_HEIGHT;
use crate::entity::riding::{self, place::facing};
use crate::entity::send_range::chunk_of;
use crate::entity::vehicle::boat::bow;
use crate::entity::vehicle::{Vehicle, VehicleClass};
use crate::world::ChunkManager;
use crate::world::ecs::{ChunkData, PendingActorRestore};

/// The item a lead is.
pub const LEAD: &str = "minecraft:lead";

/// Height above the mob's feet its lead drops at: BDS 1.26.51 sent the lead
/// of a cow at 1.125, an item's middle being 0.125 above its feet.
const DROP_HEIGHT: f64 = 1.0;

/// Data of the `ActorEvent` LeashDestroyed of a lead whose knot broke (BDS
/// 1.26.51 recording) …
const EVENT_HOLDER_GONE: i32 = 0;
/// … and of one stretched too far. Provisional: noted in an earlier BDS
/// 1.26.51 run whose recording is not committed.
const EVENT_STRETCHED: i32 = 1;

/// Pull of the `bouncy` spring per squared axis of the unit offset, blocks
/// per tick. Provisional: Java Edition 1.21's pull before it gained the springs.
const BOUNCY_PULL: f64 = 0.4;
/// Pull of the dampened springs per block of stretch, by axis. This and the two
/// below are measured (`technical/lead_pull.json`).
const SPRING_PULL: DVec3 = DVec3::new(0.8, 0.2, 0.8);
/// What is left of that pull unless the mob moves away from its holder. Gravity is
/// in the speed of one that stands: a camel, whose middle is over its holder's, gets
/// no more than this at rest.
const SPRING_PULL_ALONG: f64 = 0.3;
/// Share of the speed difference to the holder a dampened spring takes off.
const SPRING_DRAG: f64 = 0.11;
/// Most stretch that pulls, so a definition with a huge `max_distance` cannot fling its
/// mob (ours). The vanilla ones stretch a lead by 5 and half a mob before it breaks;
/// BDS pulled by all of 4.7.
const MAX_STRETCH: f64 = 8.0;

/// Share of the angle to its holder a mob on a `quad_dampened` lead turns a tick,
/// "gradually" in the published description. Provisional.
const ALIGNS_BY: f32 = 0.1;

/// Ticks between two searches for the holders of waiting leads.
pub(super) const HOLDER_SEARCH_TICKS: u64 = 20;
/// Farthest around the mob, in blocks, that must be loaded before a missing
/// holder counts as gone.
const HOLDER_SEARCH_REACH: f64 = 64.0;

/// The id of a lead's holder, which outlives the holder's entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderId {
    /// The id a knot or a mob is stored under: the lead waits while its
    /// holder is not loaded.
    Stored(i64),
    /// A player's actor id. Nothing is stored under it: the lead drops when
    /// the player leaves.
    Player(i64),
}

impl HolderId {
    /// The `LeasherID` a save writes.
    fn saved(self) -> i64 {
        match self {
            Self::Stored(id) | Self::Player(id) => id,
        }
    }

    fn stored(self) -> Option<i64> {
        match self {
            Self::Stored(id) => Some(id),
            Self::Player(_) => None,
        }
    }
}

/// The mob is on a lead.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[component(storage = "SparseSet")]
pub struct Leashed {
    /// The holder, or `None` while it is not loaded.
    pub holder: Option<Entity>,
    pub holder_id: HolderId,
    pub rules: LeashRules,
    /// The lead comes off when the mob loses `minecraft:leashable`.
    pub needs_component: bool,
}

/// The rules of a lead from `mob` to `holder`, if one can be put on now: the
/// mob lives and is leashable, and the holder can hold it from where it is.
pub fn lead_rules(world: &World, mob: Entity, holder: Entity) -> Option<LeashRules> {
    if mob == holder || world.get::<Dead>(mob).is_some() {
        return None;
    }
    let at = holder_feet(world, holder)?;
    let feet = world.get::<Position>(mob)?.0;
    let rules = world.get::<LeashableConfig>(mob)?.rules(&MobFacts {
        world,
        entity: mob,
        other: Some(holder),
    });
    (feet.distance(at) <= rules.max_distance).then_some(rules)
}

/// Put `mob` on a lead held by `holder`, or hand the lead it is on over to
/// it. Fires `on_leash` when the mob was on no lead. Whether it is held now.
pub fn attach(world: &mut World, mob: Entity, holder: Entity) -> bool {
    let (Some(rules), Some(config)) = (
        lead_rules(world, mob, holder),
        world.get::<LeashableConfig>(mob).cloned(),
    ) else {
        return false;
    };
    let fresh = world.get::<Leashed>(mob).is_none();
    hold(world, mob, holder, rules, config.unleash_on_removal);
    mark_exchanged(world, mob);
    // The record of `mob` names a mob that holds it (a trader), so storage must
    // have that one too.
    if world.get::<MobKind>(holder).is_some() && world.get::<MobUniqueId>(holder).is_none() {
        mark_exchanged(world, holder);
    }
    if fresh && let Some(event) = &config.on_leash {
        fire_self_event(world, mob, event, Some(holder));
    }
    true
}

fn hold(world: &mut World, mob: Entity, holder: Entity, rules: LeashRules, needs_component: bool) {
    let shown = wire_actor_id(world, holder);
    let holder_id = if world.get::<Player>(holder).is_some() {
        HolderId::Player(shown)
    } else {
        HolderId::Stored(unique_id(world, holder))
    };
    show(world, mob, shown, true);
    world.entity_mut(mob).insert((
        Leashed {
            holder: Some(holder),
            holder_id,
            rules,
            needs_component,
        },
        Persistent,
    ));
}

/// Take `mob` off its lead. The lead drops, unless `player` took it off in
/// creative mode.
pub fn release(world: &mut World, mob: Entity, player: Option<Entity>) {
    if world.get::<Leashed>(mob).is_none() {
        return;
    }
    world.entity_mut(mob).remove::<Leashed>();
    mark_exchanged(world, mob);
    show(world, mob, -1, false);
    let creative =
        player.is_some_and(|player| world.get::<GameMode>(player) == Some(&GameMode::Creative));
    if !creative
        && let Some(feet) = world.get::<Position>(mob).map(|position| position.0)
        && let Some(lead) = crate::server::game::world_stack(world, LEAD, 1)
    {
        crate::entity::spawn_item_drop(world, feet + DVec3::Y * DROP_HEIGHT, lead, None);
    }
    let event = world
        .get::<LeashableConfig>(mob)
        .filter(|config| player.is_some() || !config.on_unleash_interact_only)
        .and_then(|config| config.on_unleash.clone());
    if let Some(event) = event
        && world.get::<Dead>(mob).is_none()
    {
        fire_self_event(world, mob, &event, player);
    }
}

/// The lead of `mob` broke: viewers are told and it comes off.
pub(super) fn break_lead(world: &mut World, mob: Entity) {
    break_with(world, mob, EVENT_HOLDER_GONE);
}

fn break_with(world: &mut World, mob: Entity, data: i32) {
    broadcast_actor_event(world, mob, EnumsActorEvent::LeashDestroyed, data);
    release(world, mob, None);
}

/// The mobs `holder` holds on leads.
pub fn held_by(world: &mut World, holder: Entity) -> Vec<Entity> {
    let mut leads = world.query::<(Entity, &Leashed)>();
    leads
        .iter(world)
        .filter(|(_, lead)| lead.holder == Some(holder))
        .map(|(mob, _)| mob)
        .collect()
}

/// Hand every mob `player` leads over to `holder`, except those too far from
/// it for their lead. Whether there was one.
pub fn hand_over(world: &mut World, player: Entity, holder: Entity) -> bool {
    let mut handed = false;
    for mob in held_by(world, player) {
        handed |= attach(world, mob, holder);
    }
    handed
}

/// Where a lead ends at `holder`: its feet, if it can hold one now.
pub fn holder_feet(world: &World, holder: Entity) -> Option<DVec3> {
    let position = world.get::<Position>(holder)?.0;
    if world.get::<Player>(holder).is_none() {
        return world.get::<Dead>(holder).is_none().then_some(position);
    }
    let holds = !world.get::<Health>(holder).is_some_and(Health::is_dead)
        && world.get::<GameMode>(holder) != Some(&GameMode::Spectator);
    holds.then(|| position - DVec3::Y * PLAYER_EYE_HEIGHT)
}

/// Actor data `LEASH_HOLDER` and the `LEASHED` flag: the client draws the
/// lead from them.
fn show(world: &mut World, mob: Entity, holder: i64, leashed: bool) {
    let mut mob = world.entity_mut(mob);
    if let Some(mut metadata) = mob.get_mut::<EntityMetadata>() {
        metadata.set_long(jolyne::valentine::actor_data_i_ds::LEASH_HOLDER, holder);
    }
    set_flag(&mut mob, actor_flags::LEASHED, leashed);
}

/// The way a lead goes from `mob`, with its feet at `feet`, to `holder`, whose feet are
/// at `at`: from the middle of the front of the mob's box, by the way its body faces,
/// to the middle of the holder's. A boat's front is its bow, a quarter turn from its
/// yaw. Provisional: BDS was measured with mobs.
fn lead_way(world: &World, mob: Entity, feet: DVec3, holder: Entity, at: DVec3) -> DVec3 {
    let size = |actor: Entity| {
        world
            .get::<PhysicsBody>(actor)
            .map_or((0.0, 0.0), |body| (body.width, body.height))
    };
    let (width, height) = size(mob);
    let yaw = world.get::<Rotation>(mob).map_or(0.0, |turned| turned.yaw);
    let boat = world
        .get::<Vehicle>(mob)
        .is_some_and(|vehicle| vehicle.class == VehicleClass::Boat);
    let ahead = if boat { bow(yaw) } else { facing(yaw) };
    let front = feet + ahead * (width / 2.0) + DVec3::Y * (height / 2.0);
    let tall = if world.get::<Player>(holder).is_some() {
        PLAYER_BOX_HEIGHT
    } else {
        size(holder).1
    };
    at + DVec3::Y * (tall / 2.0) - front
}

/// What a lead stretched past its hard distance adds to the velocity of a
/// mob `offset` (of length `distance`) short of its holder.
fn pull(
    rules: &LeashRules,
    offset: DVec3,
    distance: f64,
    velocity: DVec3,
    holder_velocity: DVec3,
) -> DVec3 {
    let towards = offset / distance;
    match rules.spring {
        LeashSpringType::Bouncy => towards * towards.abs() * BOUNCY_PULL,
        LeashSpringType::Dampened | LeashSpringType::QuadDampened => {
            let mut force = towards * (distance - rules.hard_distance).min(MAX_STRETCH);
            if velocity.dot(force) >= 0.0 {
                force *= SPRING_PULL_ALONG;
            }
            force * SPRING_PULL + (holder_velocity - velocity) * SPRING_DRAG
        }
    }
}

/// The yaw of a mob facing `yaw` after a tick on a `quad_dampened` lead whose
/// holder faces `holder`.
fn align(rules: &LeashRules, yaw: f32, holder: f32) -> f32 {
    let off = (holder + rules.turned - yaw + 540.0).rem_euclid(360.0) - 180.0;
    yaw + off * ALIGNS_BY
}

/// Whether the lead `mob` is on would be stretched past its hard distance with
/// the mob at `feet`.
pub(crate) fn holds_back(world: &World, mob: Entity, feet: DVec3) -> bool {
    let Some(lead) = world.get::<Leashed>(mob) else {
        return false;
    };
    lead.holder
        .and_then(|holder| {
            let at = holder_feet(world, holder)?;
            Some(lead_way(world, mob, feet, holder, at).length())
        })
        .is_some_and(|length| length > lead.rules.hard_distance)
}

/// System (exclusive, `PhysicsSet`, between the mobs' AI and their move):
/// pull, break and re-tie leads (see the module docs). Costs nothing for
/// mobs on no lead.
pub fn tick_leashes(
    world: &mut World,
    leashed: &mut QueryState<(Entity, &Leashed)>,
    mut leads: Local<Vec<(Entity, Leashed)>>,
    mut waiting: Local<Vec<(Entity, Leashed)>>,
) {
    leads.extend(leashed.iter(world).map(|(mob, lead)| (mob, *lead)));
    if leads.is_empty() {
        return;
    }
    let search = world
        .resource::<TickCounter>()
        .current
        .is_multiple_of(HOLDER_SEARCH_TICKS);
    for (mob, lead) in leads.drain(..) {
        // An event of an earlier lead may have changed this one.
        if world.get::<Leashed>(mob) != Some(&lead) {
            continue;
        }
        if world.get::<Dead>(mob).is_some()
            || (lead.needs_component && world.get::<LeashableConfig>(mob).is_none())
        {
            release(world, mob, None);
            continue;
        }
        let Some(holder) = lead.holder else {
            if search {
                waiting.push((mob, lead));
            }
            continue;
        };
        if world.get_entity(holder).is_err() && lead.holder_id.stored().is_some() {
            // Unloaded, or removed: the search tells.
            let lead = Leashed {
                holder: None,
                ..lead
            };
            world.entity_mut(mob).insert(lead);
            waiting.push((mob, lead));
            continue;
        }
        if world.get::<LostLeashableTo>(holder).is_some() {
            release(world, mob, None);
            continue;
        }
        let (Some(at), Some(feet)) = (
            holder_feet(world, holder),
            world.get::<Position>(mob).map(|position| position.0),
        ) else {
            break_lead(world, mob);
            continue;
        };
        let apart = feet.distance(at);
        let offset = lead_way(world, mob, feet, holder, at);
        let distance = offset.length();
        // A position that is not a number holds nothing.
        if apart.is_nan() || apart > lead.rules.max_distance {
            break_with(world, mob, EVENT_STRETCHED);
            play_level_sound(world, None, at, "lead.break", -1);
        } else if distance > lead.rules.hard_distance {
            riding::dismount(world, mob, riding::Leave::Unseated);
            if lead.rules.spring == LeashSpringType::QuadDampened
                && let Some(holder) = world.get::<Rotation>(holder).map(|turned| turned.yaw)
                && let Some(mut rotation) = world.get_mut::<Rotation>(mob)
            {
                rotation.yaw = align(&lead.rules, rotation.yaw, holder);
            }
            let holder_velocity = world
                .get::<Velocity>(holder)
                .map_or(DVec3::ZERO, |velocity| velocity.0);
            if let Some(mut velocity) = world.get_mut::<Velocity>(mob) {
                let pull = pull(&lead.rules, offset, distance, velocity.0, holder_velocity);
                velocity.0 += pull;
            }
        }
    }
    if !waiting.is_empty() {
        find_holders(world, &mut waiting);
    }
}

/// Tie the `waiting` mobs to their holders that are loaded again. The lead of
/// a mob whose holder is not there breaks once everything it could reach is
/// loaded.
fn find_holders(world: &mut World, waiting: &mut Vec<(Entity, Leashed)>) {
    let wanted: HashSet<i64> = waiting
        .iter()
        .filter_map(|(_, lead)| lead.holder_id.stored())
        .collect();
    let mut ids = world.query::<(Entity, &MobUniqueId)>();
    let loaded: HashMap<i64, Entity> = ids
        .iter(world)
        .filter(|(_, id)| wanted.contains(&id.0))
        .map(|(entity, id)| (id.0, entity))
        .collect();
    for (mob, lead) in waiting.drain(..) {
        // Breaking an earlier lead fires events that may remove this mob.
        if world.get::<Leashed>(mob) != Some(&lead) {
            continue;
        }
        let holder = lead
            .holder_id
            .stored()
            .and_then(|id| loaded.get(&id).copied())
            .filter(|&holder| holder != mob && holder_feet(world, holder).is_some());
        if let Some(holder) = holder {
            let rules = world
                .get::<LeashableConfig>(mob)
                .map_or(lead.rules, |config| {
                    config.rules(&MobFacts {
                        world,
                        entity: mob,
                        other: Some(holder),
                    })
                });
            hold(world, mob, holder, rules, lead.needs_component);
        } else if surroundings_loaded(world, mob, lead.rules.max_distance) {
            break_lead(world, mob);
        }
    }
}

/// Whether every chunk within `reach` blocks of `mob` is loaded with its
/// stored actors.
fn surroundings_loaded(world: &World, mob: Entity, reach: f64) -> bool {
    let (Some(position), Some(chunks)) = (
        world.get::<Position>(mob),
        world.get_resource::<ChunkManager>(),
    ) else {
        return false;
    };
    let reach = DVec3::splat(reach.min(HOLDER_SEARCH_REACH));
    let (min_x, min_z) = chunk_of(position.0 - reach);
    let (max_x, max_z) = chunk_of(position.0 + reach);
    (min_x..=max_x).all(|x| {
        (min_z..=max_z).all(|z| {
            chunks.get_by_coords(x, z).is_some_and(|chunk| {
                world.get::<ChunkData>(chunk).is_some()
                    && world.get::<PendingActorRestore>(chunk).is_none()
            })
        })
    })
}

/// The `LeasherID` a save writes for the lead `mob` is on: the id its holder
/// is stored under, or the actor id of the player leading it, who may have
/// left since the last tick. Nothing is stored under a player's id, so a mob
/// that loads with one drops its lead.
pub(super) fn stored_holder(world: &World, mob: Entity) -> Option<i64> {
    Some(world.get::<Leashed>(mob)?.holder_id.saved())
}

/// Put a loaded mob back on the lead its record names; [`tick_leashes`] finds
/// the holder. A mob without `minecraft:leashable` was saved on a lead that
/// does not need it (the angry wolf's), and stays on it.
pub(super) fn restore(world: &mut World, mob: Entity, holder_id: i64) {
    let needs_component = world
        .get::<LeashableConfig>(mob)
        .is_some_and(|config| config.unleash_on_removal);
    world.entity_mut(mob).insert(Leashed {
        holder: None,
        holder_id: HolderId::Stored(holder_id),
        rules: LeashRules::DEFAULT,
        needs_component,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(spring: LeashSpringType) -> LeashRules {
        LeashRules {
            spring,
            ..LeashRules::DEFAULT
        }
    }

    #[test]
    fn a_dampened_lead_pulls_harder_the_more_it_is_stretched_up_to_a_limit() {
        let rules = rules(LeashSpringType::Dampened);
        let at = |distance: f64| {
            pull(
                &rules,
                DVec3::X * distance,
                distance,
                DVec3::ZERO,
                DVec3::ZERO,
            )
            .x
        };
        let (near, far) = (at(rules.hard_distance + 1.0), at(rules.hard_distance + 2.0));
        assert!(0.0 < near && near < far, "{near} < {far}");
        assert_eq!(at(1.0e6), at(rules.hard_distance + MAX_STRETCH));
    }

    #[test]
    fn a_quad_dampened_lead_turns_the_mob_the_short_way_to_its_holder() {
        let mut rules = rules(LeashSpringType::QuadDampened);
        let rest =
            |rules: &LeashRules, from: f32| (0..200).fold(from, |yaw, _| align(rules, yaw, 170.0));
        assert!(align(&rules, -170.0, 170.0) < -170.0, "over 180, not back");
        assert!((rest(&rules, -170.0) + 190.0).abs() < 1.0e-2);
        // A boat lies across.
        rules.turned = 90.0;
        assert!((rest(&rules, 200.0) - 260.0).abs() < 1.0e-2);
    }

    #[test]
    fn a_dampened_lead_slows_a_mob_that_already_comes_and_a_bouncy_one_does_not() {
        let offset = DVec3::X * 9.0;
        let coming = DVec3::X * 0.5;
        for (spring, slows) in [
            (LeashSpringType::Dampened, true),
            (LeashSpringType::Bouncy, false),
        ] {
            let rules = rules(spring);
            let still = pull(&rules, offset, 9.0, DVec3::ZERO, DVec3::ZERO);
            let moving = pull(&rules, offset, 9.0, coming, DVec3::ZERO);
            assert_eq!(moving.x < still.x, slows, "{spring:?}");
        }
    }
}
