//! The four brewed effects that do nothing until somebody is hurt or dies:
//!
//! - **Infested**: a hit that hurts lets one or two silverfish out, one time in
//!   ten; silverfish are spared.
//! - **Wind Charged**: a death ends in a burst of wind.
//! - **Weaving**: a death leaves two or three cobwebs around, a mob's only where
//!   `mobGriefing` lets it.
//! - **Oozing**: a death leaves two slimes of the middle size; slimes are spared.
//!
//! No capture shows any of them; the rules and numbers are the Minecraft Wiki's
//! and Java Edition's, listed as provisional in the parity row
//! `player.status_effects`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use tracing::warn;
use unastar_data::actor_identifiers::ActorType;

use crate::entity::EntityRandom;
use crate::entity::components::{EffectType, Effects, PhysicsBody, Player};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::geometry::feet_position;
use crate::entity::mob::components::explode::{ExplodeConfig, ExplosionLook, FuseLength};
use crate::entity::mob::constants::PLAYER_BOX_HEIGHT;
use crate::entity::mob::events::fire_event;
use crate::entity::mob::{MobKind, MobRegistry, SpawnCause, derive_entity, spawn_mob};
use crate::entity::projectile::wind;
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::server::game::blocks::set_block;
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::world::rules::GameRules;

/// The chance a hit lets silverfish out, and how many.
const INFESTED_CHANCE: f64 = 0.1;
const SILVERFISH: std::ops::RangeInclusive<u32> = 1..=2;
/// The burst of a Wind Charged death has this power and up to 2 more; its push is
/// the breeze's wind charge's, which has the same least power.
const BURST_POWER: f32 = 3.0;
const BURST_SPREAD: f32 = 2.0;
const BURST_KNOCKBACK: f32 = 0.6;
/// How many cobwebs a Weaving death leaves, in how many tries in the blocks next to
/// where it died.
const COBWEBS: std::ops::RangeInclusive<u32> = 2..=3;
const COBWEB_TRIES: u32 = 15;
const SLIMES: u32 = 2;
/// The slime's own event that makes one of the middle size.
const MEDIUM_SLIME: &str = "spawn_medium";

fn has(world: &World, actor: Entity, effect: EffectType) -> bool {
    world
        .get::<Effects>(actor)
        .is_some_and(|effects| effects.has(effect))
}

fn is(world: &World, actor: Entity, kind: ActorType) -> bool {
    world
        .get::<MobKind>(actor)
        .is_some_and(|mob| mob.0.actor_type == kind)
}

/// The middle of `actor`'s box.
fn middle(world: &World, actor: Entity) -> Option<DVec3> {
    let height = world
        .get::<PhysicsBody>(actor)
        .map_or(PLAYER_BOX_HEIGHT, |body| body.height);
    Some(feet_position(world, actor)? + DVec3::Y * (height / 2.0))
}

/// A hit hurt `actor`.
pub(crate) fn hurt(world: &mut World, actor: Entity) {
    if !has(world, actor, EffectType::INFESTED) || is(world, actor, ActorType::Silverfish) {
        return;
    }
    let count = {
        let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
        if !rng.gen_bool(INFESTED_CHANCE) {
            return;
        }
        rng.gen_range(SILVERFISH)
    };
    let Some(at) = middle(world, actor) else {
        return;
    };
    for _ in 0..count {
        let silverfish = ActorType::Silverfish.name();
        if let Err(error) = spawn_mob(world, silverfish, at, 0.0, SpawnCause::Spawned) {
            warn!(%error, "Infested could not let a silverfish out");
            return;
        }
    }
}

/// `actor` died and has dropped what it had.
pub(crate) fn died(world: &mut World, actor: Entity) {
    if has(world, actor, EffectType::WIND_CHARGED) {
        burst(world, actor);
    }
    if has(world, actor, EffectType::WEAVING) {
        weave(world, actor);
    }
    if has(world, actor, EffectType::OOZING) && !is(world, actor, ActorType::Slime) {
        ooze(world, actor);
    }
}

fn burst(world: &mut World, actor: Entity) {
    let Some(at) = middle(world, actor) else {
        return;
    };
    let more = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(0.0..BURST_SPREAD);
    let config = ExplodeConfig {
        fuse: FuseLength { min: 0.0, max: 0.0 },
        fuse_lit: false,
        power: BURST_POWER + more,
        breaks_blocks: false,
        destroy_affected_by_griefing: false,
        causes_fire: false,
        fire_affected_by_griefing: false,
        max_resistance: 0.0,
        damage_scaling: 0.0,
        knockback_scaling: BURST_KNOCKBACK,
        sound: Arc::from("breeze_wind_charge.burst"),
        look: ExplosionLook::BreezeWindBurst,
        toggles_blocks: true,
        negates_fall_damage: false,
    };
    wind::go_off(world, &config, (actor, Some(actor)), (at, at));
}

/// Whether what `actor` leaves may change blocks.
fn may_build(world: &World, actor: Entity) -> bool {
    if world.get::<Player>(actor).is_some() {
        return may(world, actor, Ability::Build);
    }
    world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.mob_griefing)
}

fn weave(world: &mut World, actor: Entity) {
    let Some(feet) = feet_position(world, actor).filter(|_| may_build(world, actor)) else {
        return;
    };
    let feet = feet.floor().as_ivec3();
    let mut left = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(COBWEBS);
    for _ in 0..COBWEB_TRIES {
        let cell = {
            let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
            feet + IVec3::new(
                rng.gen_range(-1..=1),
                rng.gen_range(-1..=1),
                rng.gen_range(-1..=1),
            )
        };
        if !holds_cobweb(world, cell) {
            continue;
        }
        set_block(world, cell, BlockId::WEB.0, false);
        left -= 1;
        if left == 0 {
            return;
        }
    }
}

/// Whether `cell` is air on top of something solid.
fn holds_cobweb(world: &World, cell: IVec3) -> bool {
    let entry = |cell| {
        world
            .block_at(cell)
            .and_then(|state| world.registry().get_by_runtime_id(state))
    };
    entry(cell).is_some_and(|block| block.block_id() == BlockId::AIR)
        && entry(cell - IVec3::Y).is_some_and(|below| below.data.blocks_motion)
}

fn ooze(world: &mut World, actor: Entity) {
    let slime = ActorType::Slime.name();
    let medium = world
        .get_resource::<MobRegistry>()
        .and_then(|registry| registry.get(slime))
        .and_then(|archetype| archetype.events.event(MEDIUM_SLIME));
    let (Some(at), Some(medium)) = (feet_position(world, actor), medium) else {
        return;
    };
    for _ in 0..SLIMES {
        // Born, not spawned: a spawned one draws its size.
        let slime = match spawn_mob(world, slime, at, 0.0, SpawnCause::Born) {
            Ok(slime) => slime,
            Err(error) => {
                warn!(%error, "Oozing could not leave a slime");
                return;
            }
        };
        if let Err(error) = fire_event(world, slime, &medium, None) {
            warn!(?error, "a slime of Oozing has no size");
        }
        apply_pending_definitions(world);
        derive_entity(world, slime);
    }
}
