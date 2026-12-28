//! Sculk shriekers and the warnings before a warden.
//!
//! A shrieker calls when a player walks on it or a sensor near it takes what a
//! player did. It shrieks for 90 ticks. One the world grew (`can_summon`) then
//! answers: every call raises the warning of the players around it, and at the
//! fourth a warden comes out of the ground near it. Until then something
//! growls, nearer each time. The answer also brings darkness.
//!
//! Measured on BDS 1.26.71 (`measured/mobs/shrieker.json`,
//! `docs/research/warden-bds-1.26.71.md`). Not measured: that `doMobSpawning`
//! and Peaceful keep the warden away ([`answers`]), how often it looks for a
//! place ([`TRIES`]), who is darkened again ([`DARK_RENEWED`]), what the event of
//! a shriek carries ([`SHRIEK_EVENT`]) and what a shrieker broken while it
//! shrieks does ([`answer_broken`]). The definition of the warden has the event a
//! shrieker spawns it with.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::Vec3;
use jolyne::valentine::{LevelSoundEventPacket, McpePacket};
use rand::Rng;
use unastar_data::actor_identifiers::ActorType;

use super::{Block, Sculk, SculkKind};
use crate::entity::EntityRandom;
use crate::entity::components::{ActiveEffect, EffectType, Effects, GameMode, Player, Position};
use crate::entity::mob::life::suspicion;
use crate::entity::mob::net::sound::{level_event_generic, play_level_sound};
use crate::entity::mob::{ActorReference, MobKind, SpawnCause, spawn_mob_as};
use crate::entity::player_life;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::registry::block::StateValue;
use crate::registry::collision::Aabb;
use crate::server::game::vibration::{self, GameEvent, Vibration};
use crate::world::rules::{Difficulty, GameRules};

const SHRIEKING: &str = "active";
const CAN_SUMMON: &str = "can_summon";

/// How long it shrieks.
const SHRIEK_TICKS: u64 = 90;
/// `LevelEventGeneric` of a shriek, with the block's place.
const SHRIEK_EVENT: i32 = 2035;

/// The warning at which the warden comes.
const WARDEN_COMES: u8 = 4;
/// Players less than this far from the block's corner share a warning.
const WARNED_RANGE: f64 = 16.0;
/// Ticks after a warning in which nobody is warned again, and after which a
/// point of it is forgotten.
const WARNING_PAUSE: u64 = 200;
const WARNING_FADES: u64 = 12_000;
/// No warning while a warden is this near on every axis.
const WARDEN_NEAR: f64 = 24.0;

/// Where a warden may come out: tries, and blocks across, up and down.
const TRIES: u32 = 20;
const ACROSS: i32 = 5;
const UP: i32 = 6;
/// The warden's box.
const WARDEN_BOX: (f64, f64) = (0.9, 2.9);
const WARDEN: &str = "minecraft:warden";
const EMERGES: &str = "minecraft:spawn_emerging";

/// The darkness of an answer: how far, how long, and it is given again to
/// somebody who has less than this left of it.
const DARK_RANGE: f64 = 40.0;
const DARK_TICKS: u32 = 260;
const DARK_RENEWED: u32 = 200;

/// How close a player is to meeting the warden. Not saved.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WardenWarning {
    level: u8,
    /// The tick of the last one.
    at: u64,
}

impl WardenWarning {
    /// The warning left at `tick`.
    fn level(self, tick: u64) -> u8 {
        let faded = tick.saturating_sub(self.at) / WARNING_FADES;
        self.level
            .saturating_sub(u8::try_from(faded).unwrap_or(u8::MAX))
    }
}

pub(super) fn is_still(block: &Block) -> bool {
    !block.bit(SHRIEKING)
}

pub(super) fn wants(world: &World, vibration: &Vibration) -> bool {
    vibration.event == GameEvent::TendrilsClick
        && vibration
            .source
            .is_some_and(|source| super::player_behind(world, source).is_some())
}

/// Whether the shrieker `block` could bring a warden now.
fn answers(world: &World, block: &Block) -> bool {
    block.bit(CAN_SUMMON)
        && world.get_resource::<Difficulty>() != Some(&Difficulty::Peaceful)
        && world
            .get_resource::<GameRules>()
            .is_none_or(|rules| rules.do_mob_spawning)
}

/// `player` makes the shrieker at `pos` shriek.
pub(super) fn call(world: &mut World, pos: IVec3, block: &Block, player: Entity) {
    if block.bit(SHRIEKING) {
        return;
    }
    let warning = if answers(world, block) {
        match warn(world, pos, player) {
            Some(level) => level,
            // Somebody was warned a moment ago, or a warden is about.
            None => return,
        }
    } else {
        0
    };
    let now = vibration::now(world);
    let mut sculk = world.resource_mut::<Sculk>();
    sculk.shrieks.insert(pos, warning);
    sculk.schedule(pos, now + SHRIEK_TICKS);
    block.set(world, pos, SHRIEKING, StateValue::Byte(1));
    let at = vibration::centre(pos);
    let origin = zuri_nbt::tag::Compound::builder()
        .with_int("originX", pos.x)
        .with_int("originY", pos.y)
        .with_int("originZ", pos.z)
        .build();
    level_event_generic(world, at, SHRIEK_EVENT, origin);
    play_level_sound(
        world,
        None,
        pos.as_dvec3(),
        "block.sculk_shrieker.shriek",
        -1,
    );
    let shriek = Vibration {
        event: GameEvent::Shriek,
        at,
        source: Some(player),
    };
    vibration::emit(world, shriek, None);
}

/// The living players within `range` blocks of `at`, spectators aside.
fn players_near(world: &mut World, pos: IVec3, range: f64) -> Vec<Entity> {
    let at = pos.as_dvec3();
    let mut players = world.query_filtered::<(Entity, &Position, Option<&GameMode>), (
        With<Player>,
        Without<player_life::Dead>,
    )>();
    players
        .iter(world)
        .filter(|(_, position, mode)| {
            position.0.distance_squared(at) < range * range && *mode != Some(&GameMode::Spectator)
        })
        .map(|(player, ..)| player)
        .collect()
}

/// Warn `player` and those around the shrieker at `pos`; the warning they all
/// have then. `None` when it is too soon, or a warden is near.
fn warn(world: &mut World, pos: IVec3, player: Entity) -> Option<u8> {
    let at = vibration::centre(pos);
    let mut mobs = world.query::<(&Position, &MobKind)>();
    let warden = mobs.iter(world).any(|(position, kind)| {
        kind.0.actor_type == Some(ActorType::Warden)
            && (position.0 - at).abs().max_element() <= WARDEN_NEAR
    });
    if warden {
        return None;
    }
    let mut warned = players_near(world, pos, WARNED_RANGE);
    if !warned.contains(&player) {
        warned.push(player);
    }
    let tick = vibration::now(world);
    let known: Vec<WardenWarning> = warned
        .iter()
        .filter_map(|&player| world.get::<WardenWarning>(player).copied())
        .collect();
    if known.iter().any(|known| tick < known.at + WARNING_PAUSE) {
        return None;
    }
    let highest = known.iter().map(|known| known.level(tick)).max();
    let level = (highest.unwrap_or(0) + 1).min(WARDEN_COMES);
    for player in warned {
        world
            .entity_mut(player)
            .insert(WardenWarning { level, at: tick });
    }
    Some(level)
}

/// The shriek of the shrieker at `pos` is over; one the chunk was saved with
/// just stops.
pub(super) fn fall_silent(world: &mut World, pos: IVec3, block: &Block) {
    if !block.bit(SHRIEKING) {
        return;
    }
    let warning = world.resource_mut::<Sculk>().shrieks.remove(&pos);
    block.set(world, pos, SHRIEKING, StateValue::Byte(0));
    if let Some(warning) = warning.filter(|_| answers(world, block)) {
        answer(world, pos, warning);
    }
}

/// A shrieker broken in the middle of its shriek is answered at once.
pub(super) fn answer_broken(world: &mut World) {
    let shrieking: Vec<(IVec3, u8)> = world
        .resource::<Sculk>()
        .shrieks
        .iter()
        .map(|(pos, warning)| (*pos, *warning))
        .collect();
    for (pos, warning) in shrieking {
        let stands = Block::at(world, pos)
            .is_some_and(|block| block.kind == SculkKind::Shrieker && block.bit(SHRIEKING));
        if stands {
            continue;
        }
        world.resource_mut::<Sculk>().shrieks.remove(&pos);
        // With its chunk gone nobody is there to answer.
        let peaceful = world.get_resource::<Difficulty>() == Some(&Difficulty::Peaceful);
        if world.block_at(pos).is_some() && !peaceful {
            answer(world, pos, warning);
        }
    }
}

/// What a shriek with `warning` brings.
fn answer(world: &mut World, pos: IVec3, warning: u8) {
    if warning == 0 {
        return;
    }
    if warning < WARDEN_COMES || !summon(world, pos) {
        growl(world, pos, warning);
    }
    let Some(darkness) = EffectType::from_name("darkness") else {
        return;
    };
    for player in players_near(world, pos, DARK_RANGE) {
        let dark = world
            .get::<Effects>(player)
            .and_then(|effects| effects.get(darkness))
            .is_some_and(|effect| effect.infinite || effect.duration_ticks >= DARK_RENEWED);
        if !dark {
            let effect = ActiveEffect::new(0, DARK_TICKS);
            crate::entity::effects::give(world, player, darkness, effect);
        }
    }
}

/// The voice of a warden that did not come, from somewhere around `pos`.
fn growl(world: &mut World, pos: IVec3, warning: u8) {
    let sound = match warning {
        1 => "nearby_close",
        2 => "nearby_closer",
        3 => "nearby_closest",
        _ => "listening_angry",
    };
    let mut random = world.resource_mut::<EntityRandom>();
    let mut off = || f64::from(random.0.gen_range(-10..=10));
    let at = pos.as_dvec3() + DVec3::new(off(), off(), off());
    warden_sound(world, pos, at, sound);
}

/// Play `sound` of the warden at `at`, to those who have `pos` loaded.
fn warden_sound(world: &mut World, pos: IVec3, at: DVec3, sound: &str) {
    let packet = McpePacket::from(LevelSoundEventPacket {
        sound_event: sound.into(),
        position: Vec3 {
            x: at.x as f32,
            y: at.y as f32,
            z: at.z as f32,
        },
        data: -1,
        actor_identifier: WARDEN.into(),
        is_baby: false,
        is_global: false,
        actor_unique_id: -1,
        fire_at_position: None,
    });
    crate::server::game::block_actors::broadcast(world, pos, &packet, None);
}

/// A warden comes out of the ground near `pos`; whether there was a place.
fn summon(world: &mut World, pos: IVec3) -> bool {
    let reference = ActorReference {
        identifier: Arc::from(WARDEN),
        event: Some(Arc::from(EMERGES)),
    };
    for _ in 0..TRIES {
        let mut random = world.resource_mut::<EntityRandom>();
        let x = pos.x + random.0.gen_range(-ACROSS..=ACROSS);
        let z = pos.z + random.0.gen_range(-ACROSS..=ACROSS);
        let floor = (pos.y - UP..=pos.y + UP).rev().find_map(|y| {
            let feet = DVec3::new(f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5);
            let room = Aabb::from_feet(feet, WARDEN_BOX.0, WARDEN_BOX.1);
            // A hair under the feet: what it would stand on.
            let ground = Aabb::from_feet(feet - DVec3::Y * 0.1, WARDEN_BOX.0, 0.05);
            (!collides_with_blocks(&*world, room) && collides_with_blocks(&*world, ground))
                .then_some(feet)
        });
        let Some(feet) = floor else {
            continue;
        };
        match spawn_mob_as(world, &reference, feet, 0.0, SpawnCause::Spawned) {
            Ok(warden) => {
                warden_sound(world, pos, feet.floor(), "agitated");
                suspicion::rouse(world, warden);
                return true;
            }
            Err(error) => {
                tracing::warn!(%error, "a shrieker could not summon its warden");
                return false;
            }
        }
    }
    false
}
