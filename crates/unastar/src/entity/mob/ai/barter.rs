//! `minecraft:barter` with `minecraft:behavior.barter`: a mob that finished
//! admiring currency rolls its barter table once and throws what it rolled
//! to the nearest player within [`BARTER_THROW_RANGE`], or ahead of itself.
//!
//! The table is the pack's. The throw (from the eyes less
//! [`BARTER_THROW_DROP`], at [`BARTER_THROW_SPEED`] toward the player's
//! feet) is Java Edition's; BDS's is not measured.

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use tracing::warn;

use super::admire::OwesTrade;
use super::goals::GoalContext;
use crate::entity::components::{GameMode, PhysicsBody, Player, Position, Rotation, Velocity};
use crate::entity::mob::components::{BarterConfig, BarterGoal};
use crate::entity::mob::constants::{
    BARTER_THROW_DROP, BARTER_THROW_RANGE, BARTER_THROW_SPEED, MOB_EYE_HEIGHT_RATIO,
};
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT, spawn_item_drop};
use crate::item::ItemStack;
use crate::registry::tables::Tables;
use crate::server::game::types::ItemRegistryResource;
use crate::server::game::{LootContext, loot_stacks};

impl GoalContext<'_> {
    pub(super) fn barter_can_start(&self) -> bool {
        self.config::<BarterGoal>().is_some() && self.config::<OwesTrade>().is_some()
    }
}

/// Settle the trade `mob` owes.
pub(super) fn trade(world: &mut World, mob: Entity) {
    if world.entity_mut(mob).take::<OwesTrade>().is_none() {
        return;
    }
    let Some(table) = world
        .get::<BarterConfig>(mob)
        .map(|config| config.table.clone())
    else {
        return;
    };
    let Some(feet) = world.get::<Position>(mob).map(|position| position.0) else {
        return;
    };
    let toward = customer(world, feet);
    tell(world, feet);
    let stacks = roll(world, &table);
    throw(world, mob, toward, stacks);
}

/// Tells the player nearest to `feet` of the trade. BDS tells the one that gave the gold;
/// that this is the one it throws to is provisional.
fn tell(world: &mut World, feet: DVec3) {
    let gold = world
        .get_resource::<ItemRegistryResource>()
        .and_then(|items| items.0.get_by_name("minecraft:gold_ingot"))
        .map(|item| item.network_id());
    let mut players = world.query_filtered::<(Entity, &Position), With<Player>>();
    let nearest = players
        .iter(world)
        .map(|(player, eyes)| (player, eyes.0.distance_squared(feet)))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let (Some(gold), Some((player, _))) = (gold, nearest) {
        crate::server::game::telemetry::bartered(world, player, gold);
    }
}

/// `mob` throws `stacks` toward the feet `toward`, or ahead of itself. The
/// items they became.
pub(super) fn throw(
    world: &mut World,
    mob: Entity,
    toward: Option<DVec3>,
    stacks: Vec<ItemStack>,
) -> Vec<Entity> {
    let Some(feet) = world.get::<Position>(mob).map(|position| position.0) else {
        return Vec::new();
    };
    let height = world
        .get::<PhysicsBody>(mob)
        .map_or(0.0, |body| body.height);
    let from = feet + DVec3::Y * (height * MOB_EYE_HEIGHT_RATIO - BARTER_THROW_DROP);
    let toward = toward.unwrap_or_else(|| {
        let yaw = world
            .get::<Rotation>(mob)
            .map_or(0.0, |rotation| f64::from(rotation.yaw))
            .to_radians();
        feet + DVec3::new(-yaw.sin(), 0.0, yaw.cos())
    });
    let velocity = (toward - from).normalize_or_zero() * BARTER_THROW_SPEED;
    let mut thrown = Vec::new();
    for stack in stacks {
        if let Some(item) = spawn_item_drop(world, from, stack, None) {
            world.entity_mut(item).insert(Velocity(velocity));
            thrown.push(item);
        }
    }
    thrown
}

/// The feet of the player nearest to `feet` that the mob throws to.
fn customer(world: &mut World, feet: DVec3) -> Option<DVec3> {
    let mut players = world.query_filtered::<(&Position, &GameMode), With<Player>>();
    players
        .iter(world)
        .filter(|(_, mode)| **mode != GameMode::Spectator)
        .map(|(position, _)| position.0 - DVec3::Y * PLAYER_EYE_HEIGHT)
        .filter(|at| at.distance_squared(feet) <= BARTER_THROW_RANGE * BARTER_THROW_RANGE)
        .min_by(|a, b| {
            a.distance_squared(feet)
                .total_cmp(&b.distance_squared(feet))
        })
}

/// One roll of the barter table `name`.
pub(crate) fn roll(world: &mut World, name: &str) -> Vec<ItemStack> {
    let Some(table) = Tables::of(world).loot_table(name) else {
        warn!(table = %name, "barter table is not in the loot registry");
        return Vec::new();
    };
    let seed = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .r#gen::<u64>();
    let items = world
        .get_resource::<ItemRegistryResource>()
        .map(|items| items.0.clone());
    let ctx = LootContext {
        items: items.as_deref(),
        ..LootContext::default()
    };
    match unastar_rules::loot::roll(
        Tables::of(world).loot,
        table,
        &ctx,
        &mut StdRng::seed_from_u64(seed),
    ) {
        Ok(drops) => loot_stacks(world, drops),
        Err(error) => {
            warn!(table = %name, %error, "barter table cannot be evaluated");
            Vec::new()
        }
    }
}
