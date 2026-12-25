//! Blocks a projectile breaks by hitting them: chorus flowers, which drop
//! themselves, decorated pots, which fall apart into what a pickaxe makes of
//! them, and pointed dripstone, by tridents only; and those that only feel the
//! hit ([`touch`]), or are lit by one that burns; TNT goes off ([`prime`]).
//!
//! `projectilesCanBreakBlocks` turns it off. A player's projectile breaks what
//! the player may break, a mob's what `mobGriefing` allows, and nobody's (a
//! dispenser's) everything. Which projectiles
//! do it, and that a trident needs some speed, is Java Edition's; nothing of it
//! is measured on BDS 1.26.51.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use unastar_data::actor_identifiers::ActorType;

use super::enchanted::ArrowEnchants;
use super::incendiary::BEFORE_FACE;
use crate::entity::components::Velocity;
use crate::entity::mob::MobKind;
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::server::game::blocks::destroy_block_by;
use crate::server::game::client_packets::permissions::Ability;
use crate::server::game::explosion::light_tnt;
use crate::server::game::item_use::on_block;
use crate::server::game::nature::zones::owner_may_change;
use crate::world::weather::rule_on;

/// The projectiles that break flowers and pots.
const HEAVY: [ActorType; 10] = [
    ActorType::Arrow,
    ActorType::BreezeWindChargeProjectile,
    ActorType::DragonFireball,
    ActorType::Egg,
    ActorType::Fireball,
    ActorType::SmallFireball,
    ActorType::Snowball,
    ActorType::ThrownTrident,
    ActorType::WindChargeProjectile,
    ActorType::WitherSkull,
];
/// The least a trident flies, in blocks a tick, to break dripstone.
const SPIKE_SPEED: f64 = 0.6;
/// What pots fall apart as if broken with.
const PICKAXE: &str = "minecraft:diamond_pickaxe";

/// `projectile` hit a block at `at`. Whether it broke the block.
pub(super) fn strike(
    world: &mut World,
    projectile: Entity,
    owner: Option<Entity>,
    at: DVec3,
) -> bool {
    let flight = world
        .get::<Velocity>(projectile)
        .map_or(DVec3::ZERO, |velocity| velocity.0);
    let Some(kind) = world
        .get::<MobKind>(projectile)
        .map(|kind| kind.0.actor_type)
        .filter(|kind| HEAVY.contains(kind))
    else {
        return false;
    };
    let cell = (at + flight.normalize_or_zero() * BEFORE_FACE)
        .floor()
        .as_ivec3();
    let block = world
        .block_at(cell)
        .and_then(|state| world.registry().block_id(state));
    let spears = kind == ActorType::ThrownTrident && flight.length() > SPIKE_SPEED;
    let breaks = match block {
        Some(BlockId::CHORUS_FLOWER | BlockId::DECORATED_POT) => true,
        Some(BlockId::POINTED_DRIPSTONE) => spears,
        _ => false,
    };
    if !breaks
        || !rule_on(world, "projectilesCanBreakBlocks")
        || !owner_may_change(world, owner, Ability::Mine, cell)
    {
        return false;
    }
    let tool = (block == Some(BlockId::DECORATED_POT))
        .then(|| crate::server::game::world_stack(world, PICKAXE, 1))
        .flatten();
    destroy_block_by(world, cell, tool.as_ref());
    true
}

/// `projectile` of `owner`, flying along `flight`, hit a block at `at` that it did
/// not break: a target gives power, a big dripleaf tips over, a fireball lights a
/// campfire (Java Edition) and a flaming arrow a campfire or candle, where its owner
/// may build.
pub(super) fn touch(
    world: &mut World,
    projectile: Entity,
    owner: Option<Entity>,
    at: DVec3,
    flight: DVec3,
) {
    let Some(kind) = world
        .get::<MobKind>(projectile)
        .map(|kind| kind.0.actor_type)
    else {
        return;
    };
    let cell = (at + flight.normalize_or_zero() * BEFORE_FACE)
        .floor()
        .as_ivec3();
    let arrow = matches!(kind, ActorType::Arrow | ActorType::ThrownTrident);
    crate::server::game::redstone::target::struck(world, cell, at, arrow);
    crate::server::game::block_update::stepped::shot(world, cell);
    let fireball = matches!(kind, ActorType::Fireball | ActorType::SmallFireball);
    // A flaming arrow lights candles too (Minecraft Wiki "Flame").
    let lights = is_flaming(world, projectile) || (fireball && is_campfire(world, cell));
    if lights && owner_may_change(world, owner, Ability::Build, cell) {
        on_block::light_at(world, cell);
    }
}

fn is_campfire(world: &World, pos: IVec3) -> bool {
    let block = world.block_at(pos);
    let block = block.and_then(|state| world.registry().block_id(state));
    matches!(block, Some(BlockId::CAMPFIRE | BlockId::SOUL_CAMPFIRE))
}

fn is_flaming(world: &World, projectile: Entity) -> bool {
    world
        .get::<ArrowEnchants>(projectile)
        .is_some_and(|enchants| enchants.flame)
}

/// A flaming `arrow` met a block at `at`: TNT goes off under it (Minecraft Wiki
/// "Flame"; not measured on BDS). Whether it did, so that the block is gone.
pub(super) fn prime(world: &mut World, arrow: Entity, owner: Option<Entity>, at: DVec3) -> bool {
    let Some(igniter) = owner.filter(|_| is_flaming(world, arrow)) else {
        return false;
    };
    let flight = world
        .get::<Velocity>(arrow)
        .map_or(DVec3::ZERO, |velocity| velocity.0);
    let cell = (at + flight.normalize_or_zero() * BEFORE_FACE)
        .floor()
        .as_ivec3();
    owner_may_change(world, owner, Ability::Build, cell) && light_tnt(world, cell, igniter)
}
