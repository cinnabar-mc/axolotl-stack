//! Phantoms over players who do not sleep.
//!
//! A player rests by sleeping or dying; the ticks since are its
//! [`TimeSinceRest`]. Once in 60 to 120 seconds, by night, each player outdoors
//! at sea level or higher may draw phantoms: the regional difficulty must beat
//! a draw of up to 3, and a draw below its time awake must reach the days the
//! player definition gives `minecraft:insomnia` (3). From one to one more than
//! the difficulty's number then appear 20 to 34 blocks above it. The game rules
//! `doInsomnia` and `doMobSpawning` turn it off, and no more come while as many
//! are near as the phantom's spawn rule lets the surface hold.
//!
//! Provisional, no capture shows a phantom of BDS appearing: everything but
//! the days, the game rules and the limit is Java Edition's. The phantom's
//! spawn rule itself spawns none (`NativeTraits::spawn_class`): it would fill
//! every night with them. A creative player is sent phantoms too, which leave
//! it alone; a spectator is not. The time awake is saved with the player
//! (`storage::PlayerData`) and counts only while it plays.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use tracing::warn;
use unastar_data::actor_components::{body::Insomnia, decode};
use unastar_data::actor_identifiers::ActorType;

use super::{NaturalSpawnRules, SurfaceMob};
use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, Player, Position};
use crate::entity::mob::ai::solid;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::entity::player_life::{Dead, sleep::Sleeping};
use crate::world::clock::is_daytime;
use crate::world::ecs::ChunkManager;
use crate::world::regional_difficulty::regional_difficulty;
use crate::world::rules::{Difficulty, WorldTime};
use crate::world::weather::{rule_on, sky::open_to_sky};

const PHANTOM: &str = "minecraft:phantom";
const SEA_LEVEL: i32 = 63;
/// Ticks between two attempts: this many seconds, and up to as many more.
const ATTEMPT_SECONDS: u32 = 60;
/// How high above the player they appear, and how far to the side.
const HEIGHT: std::ops::Range<i32> = 20..35;
const SIDEWAYS: i32 = 10;
/// Phantoms this close to the player count towards the limit.
const CROWD_RANGE: f64 = 128.0;

/// Ticks since the player last slept or died. It is the player's, not its
/// world's: it goes where the player goes.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct TimeSinceRest(pub u32);

/// What the data says about insomnia, and when the next attempt is.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct InsomniaClock {
    /// Ticks awake from which phantoms come; `None` when the player has no
    /// `minecraft:insomnia`.
    awake: Option<u32>,
    /// Phantoms the surface around a player holds.
    crowd: usize,
    /// Ticks until the next attempt.
    pub next: u32,
}

impl InsomniaClock {
    /// Read the player definition and the phantom's spawn rule.
    pub(super) fn compile(rules: &NaturalSpawnRules) -> Self {
        let insomnia = unastar_data::actor_definitions::get("minecraft:player")
            .and_then(|player| player.components.get("minecraft:insomnia"));
        let awake = insomnia.and_then(|body| match decode::<Insomnia>(body) {
            Ok(insomnia) => {
                Some((insomnia.days_until_insomnia.max(0.0) * WorldTime::DAY_TICKS as f32) as u32)
            }
            Err(error) => {
                warn!(%error, "no phantoms: the player's insomnia does not decode");
                None
            }
        });
        let limit = rules
            .entries
            .iter()
            .find(|entry| &*entry.identifier == PHANTOM)
            .map_or(-1, |entry| entry.density[0]);
        Self {
            awake,
            crowd: usize::try_from(limit).unwrap_or(usize::MAX),
            next: ATTEMPT_SECONDS * 20,
        }
    }
}

type Rests = (Has<Sleeping>, Has<Dead>);
type WatchedPlayer = (
    Entity,
    &'static Position,
    Option<&'static GameMode>,
    Option<&'static TimeSinceRest>,
    Rests,
);

/// A player as the attempt sees it.
pub struct Awake {
    player: Entity,
    eye: DVec3,
    ticks: u32,
    spectator: bool,
}

/// System (exclusive, `EntityLogicSet`): count every player's time awake and
/// make the attempt when it is due.
pub fn spawn_phantoms(
    world: &mut World,
    players: &mut QueryState<WatchedPlayer, With<Player>>,
    mut awake: Local<Vec<Awake>>,
) {
    awake.clear();
    awake.extend(players.iter(world).map(|(player, eye, mode, rest, rests)| {
        let rested = rests.0 || rests.1;
        Awake {
            player,
            eye: eye.0,
            ticks: match rest {
                Some(rest) if !rested => rest.0.saturating_add(1),
                _ => 0,
            },
            spectator: mode == Some(&GameMode::Spectator),
        }
    }));
    for player in awake.iter() {
        let rest = TimeSinceRest(player.ticks);
        world.entity_mut(player.player).insert(rest);
    }
    let Some(mut clock) = world.get_resource_mut::<InsomniaClock>() else {
        return;
    };
    if clock.next > 0 {
        clock.next -= 1;
        return;
    }
    clock.next = ATTEMPT_SECONDS * 20;
    let InsomniaClock {
        awake: due, crowd, ..
    } = *clock;
    let sleepless =
        |player: &&Awake| !player.spectator && due.is_some_and(|due| player.ticks >= due.max(1));
    // Nothing is drawn for a world whose players all sleep.
    if !awake.iter().any(|player| sleepless(&player)) {
        return;
    }
    let more = world
        .resource_mut::<EntityRandom>()
        .0
        .gen_range(0..ATTEMPT_SECONDS);
    world.resource_mut::<InsomniaClock>().next += more * 20;
    // Only the overworld has nights.
    let overworld = world.resource::<ChunkManager>().dimension() == 0;
    if !overworld
        || is_daytime(world)
        || !rule_on(world, "doinsomnia")
        || !rule_on(world, "domobspawning")
    {
        return;
    }
    for player in awake.iter().filter(sleepless) {
        visit(world, player, due.unwrap_or(0), crowd);
    }
}

/// Maybe send phantoms to `player`.
fn visit(world: &mut World, player: &Awake, due: u32, crowd: usize) {
    let feet = player.eye - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
    let block = feet.floor().as_ivec3();
    if block.y < SEA_LEVEL || !open_to_sky(world, block) {
        return;
    }
    let regional = regional_difficulty(world);
    let difficulty = *world.resource::<Difficulty>();
    let (comes, offset, count) = {
        let random = &mut world.resource_mut::<EntityRandom>().0;
        let comes = regional > random.r#gen::<f32>() * 3.0
            && random.gen_range(0..player.ticks.max(1)) >= due;
        let offset = IVec3::new(
            random.gen_range(-SIDEWAYS..=SIDEWAYS),
            random.gen_range(HEIGHT),
            random.gen_range(-SIDEWAYS..=SIDEWAYS),
        );
        (comes, offset, 1 + random.gen_range(0..=difficulty.wire()))
    };
    if !comes {
        return;
    }
    let place = block + offset;
    // `None` in a chunk that is not loaded.
    if solid(world, place) != Some(false) {
        return;
    }
    let near = world
        .query::<(&MobKind, &Position)>()
        .iter(world)
        .filter(|(kind, position)| {
            kind.0.actor_type == ActorType::Phantom && position.0.distance(feet) <= CROWD_RANGE
        })
        .count();
    let room = crowd.saturating_sub(near);
    for _ in 0..usize::try_from(count).unwrap_or(1).min(room) {
        let at = place.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
        match spawn_mob(world, PHANTOM, at, 0.0, SpawnCause::Spawned) {
            Ok(phantom) => {
                world.entity_mut(phantom).insert(SurfaceMob);
            }
            Err(error) => warn!(%error, "a phantom did not appear"),
        }
    }
}
