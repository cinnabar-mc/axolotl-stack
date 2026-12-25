//! The wandering trader's visits.
//!
//! Once a day of play one attempt is made: with a chance of 25 percent, 25 more
//! after each attempt up to 75, and then one time in ten, a trader appears near
//! a random player. It comes within 48 blocks of a bell that villagers near the
//! player claimed, or of the player, on the highest block of a random column
//! with room for it. Its llamas, its goods and when it leaves again are its
//! definition's (`spawn_entity`, `economy_trade_table`, `timer`, `despawn`); the
//! event `minecraft:scheduled` marks it as one the world sent.
//!
//! `/mobevent minecraft:wandering_trader_event`, `/mobevent events_enabled` and
//! `doMobSpawning` turn the visits off. Only the overworld has any.
//!
//! While one the world sent (`minecraft:managed_wandering_trader`) is around,
//! without a name tag, no other comes: ours, so that they do not pile up. A
//! summoned one does not count.
//!
//! Provisional: all numbers are the Minecraft Wiki's, whose chances are Java
//! Edition's too; no capture has a visit. The clock is not saved: a server that
//! restarts begins a new day.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use tracing::warn;

use crate::command::exec::MobEvents;
use crate::entity::components::{GameMode, Player, Position};
use crate::entity::mob::components::trader::SentByTheWorld;
use crate::entity::mob::interaction::naming::CustomName;
use crate::entity::mob::state::Dead;
use crate::entity::mob::village::census::highest_floor;
use crate::entity::mob::village::poi::Claims;
use crate::entity::mob::{ActorReference, SpawnCause, spawn_mob_as};
use crate::entity::systems::physics::{collides_with_blocks, living_liquid};
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::registry::collision::Aabb;
use crate::world::ecs::ChunkManager;
use crate::world::weather::rule_on;

/// Ticks between two attempts.
const ATTEMPT_TICKS: u32 = 24_000;
/// The chance of the first attempt, what a visit that did not happen adds, and
/// the highest, in percent.
const CHANCE: u32 = 25;
const CHANCE_STEP: u32 = 25;
const MAX_CHANCE: u32 = 75;
/// Of the attempts that pass the chance, one in this many brings a trader.
const VISIT_ROLL: u32 = 10;
/// How far from the player or the bell it appears, on every axis.
const RANGE: i32 = 48;
/// Random columns tried.
const COLUMNS: usize = 10;
/// The room it needs: its collision box.
const ROOM: DVec3 = DVec3::new(0.6, 1.9, 0.6);
const EVENT: &str = "minecraft:wandering_trader_event";
const TRADER: (&str, &str) = ("minecraft:wandering_trader", "minecraft:scheduled");

/// When the next attempt is, and how likely it is.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraderVisits {
    /// Ticks of play until the next attempt.
    pub next: u32,
    chance: u32,
}

impl Default for TraderVisits {
    fn default() -> Self {
        Self {
            next: ATTEMPT_TICKS,
            chance: CHANCE,
        }
    }
}

/// System (exclusive, `EntityLogicSet`): send a trader when its day has come.
pub fn send_traders(
    world: &mut World,
    players: &mut QueryState<(&Position, Option<&GameMode>), With<Player>>,
    mut hosts: Local<Vec<DVec3>>,
) {
    hosts.clear();
    hosts.extend(
        players
            .iter(world)
            .filter(|(_, mode)| *mode != Some(&GameMode::Spectator))
            .map(|(eyes, _)| eyes.0 - DVec3::Y * PLAYER_EYE_HEIGHT),
    );
    let Some(mut visits) = world.get_resource_mut::<TraderVisits>() else {
        return;
    };
    // The day passes only while somebody plays.
    if hosts.is_empty() {
        return;
    }
    if visits.next > 0 {
        visits.next -= 1;
        return;
    }
    visits.next = ATTEMPT_TICKS;
    if !allowed(world) {
        return;
    }
    let chance = world.resource::<TraderVisits>().chance;
    let random = &mut world.resource_mut::<EntityRandom>().0;
    let comes = random.gen_range(0..100) < chance && random.gen_ratio(1, VISIT_ROLL);
    let host = hosts[random.gen_range(0..hosts.len())];
    let arrived = comes && !one_is_here(world) && visit(world, host);
    world.resource_mut::<TraderVisits>().chance = if arrived {
        CHANCE
    } else {
        (chance + CHANCE_STEP).min(MAX_CHANCE)
    };
}

/// Whether a living trader the world sent is loaded that nobody named.
fn one_is_here(world: &mut World) -> bool {
    let mut traders =
        world.query_filtered::<(), (With<SentByTheWorld>, Without<Dead>, Without<CustomName>)>();
    traders.iter(world).next().is_some()
}

fn allowed(world: &World) -> bool {
    let events = world
        .get_resource::<MobEvents>()
        .copied()
        .unwrap_or_default();
    let overworld = world
        .get_resource::<ChunkManager>()
        .is_some_and(|chunks| chunks.dimension() == 0);
    events.allows(EVENT) && overworld && rule_on(world, "domobspawning")
}

/// Have a trader appear near the player who stands at `host`, if one of the
/// columns tried has a place for it.
fn visit(world: &mut World, host: DVec3) -> bool {
    let host = host.floor().as_ivec3();
    let centre = bell_near(world, host).unwrap_or(host);
    let Some((feet, yaw)) = (0..COLUMNS).find_map(|_| place(world, centre)) else {
        return false;
    };
    let (identifier, event) = TRADER;
    let reference = ActorReference {
        identifier: identifier.into(),
        event: Some(event.into()),
    };
    match spawn_mob_as(world, &reference, feet, yaw, SpawnCause::Spawned) {
        Ok(_) => true,
        Err(error) => {
            warn!(%error, "the wandering trader did not appear");
            false
        }
    }
}

/// The nearest bell villagers meet at within [`RANGE`] of `host`.
fn bell_near(world: &mut World, host: IVec3) -> Option<IVec3> {
    let mut villagers = world.query::<&Claims>();
    villagers
        .iter(world)
        .filter_map(|claims| claims.bell)
        .filter(|bell| (*bell - host).abs().cmple(IVec3::splat(RANGE)).all())
        .min_by_key(|bell| bell.distance_squared(host))
}

/// Try one random column around `centre`: where a trader's feet can be there,
/// and which way it faces.
fn place(world: &mut World, centre: IVec3) -> Option<(DVec3, f32)> {
    let random = &mut world.resource_mut::<EntityRandom>().0;
    let top = centre
        + IVec3::new(
            random.gen_range(-RANGE..=RANGE),
            RANGE,
            random.gen_range(-RANGE..=RANGE),
        );
    let yaw = random.gen_range(0.0f32..360.0);
    let ground = highest_floor(world, top, 2 * RANGE + 1)?;
    let feet = ground.as_dvec3() + DVec3::new(0.5, 1.0, 0.5);
    let half = ROOM.with_y(0.0) / 2.0;
    let room = Aabb::new(feet - half, feet + half + DVec3::Y * ROOM.y);
    let free = !collides_with_blocks(&*world, room) && living_liquid(&*world, room).is_none();
    free.then_some((feet, yaw))
}
