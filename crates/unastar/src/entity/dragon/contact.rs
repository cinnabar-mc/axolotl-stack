//! What the dragon does to what it flies into: blocks its head, neck and body pass
//! through are gone, without drops, and it strikes the players its wings, head and neck
//! touch. Other actors it does not touch at all.
//!
//! Measured on BDS 1.26.71 (`docs/research/dragon-bds-1.26.71.md`): 80 players and 64
//! cows beside a dragon that just appeared, 14,000 places of cows around flying and
//! perched ones, and every block type inside its body.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use unastar_data::actor_components::body::ActorDamageCause;

use super::Dragon;
use super::parts::{Part, Parts};
use crate::ecs::TickCounter;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{GameMode, Health, Player, Position};
use crate::entity::mob::combat::{Hit, HurtTimer};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::state::Dead;
use crate::entity::player_life::hurt_player;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::collision::Aabb;
use crate::server::game::blocks::crush_block;
use crate::world::chunk::blocks::AIR;
use crate::world::rules::GameRules;

/// How much wider than its wings their stroke is, and how far below them.
const GUST: DVec3 = DVec3::new(4.0, 2.0, 4.0);
const GUST_BELOW: f64 = 2.0;
/// How far around its head and neck it bites.
const BITE: f64 = 1.0;
/// What its wings and its bite do, on normal difficulty. The 3 of its definition is not
/// used.
const WING_DAMAGE: f32 = 5.0;
const BITE_DAMAGE: f32 = 10.0;

/// Blocks a dragon cannot break, beside those nothing can (BDS 1.26.71, every block
/// type; a moving block could not be asked for: Java Edition's list has it).
const IMMUNE: [&str; 24] = [
    "minecraft:allow",
    "minecraft:bedrock",
    "minecraft:border_block",
    "minecraft:copper_bars",
    "minecraft:crying_obsidian",
    "minecraft:deny",
    "minecraft:end_gateway",
    "minecraft:end_portal",
    "minecraft:end_portal_frame",
    "minecraft:end_stone",
    "minecraft:exposed_copper_bars",
    "minecraft:iron_bars",
    "minecraft:jigsaw",
    "minecraft:moving_block",
    "minecraft:obsidian",
    "minecraft:oxidized_copper_bars",
    "minecraft:reinforced_deepslate",
    "minecraft:respawn_anchor",
    "minecraft:structure_block",
    "minecraft:waxed_copper_bars",
    "minecraft:waxed_exposed_copper_bars",
    "minecraft:waxed_oxidized_copper_bars",
    "minecraft:waxed_weathered_copper_bars",
    "minecraft:weathered_copper_bars",
];

/// Blocks a dragon breaks although nothing else can.
const FRAIL: [&str; 2] = [
    "minecraft:client_request_placeholder_block",
    "minecraft:invisible_bedrock",
];

/// What is in the way of a dragon.
enum Obstacle {
    None,
    Breaks,
    Stops,
}

fn obstacle_in(registry: &BlockRegistry, state: u32) -> Obstacle {
    let Some(block) = registry.get_by_runtime_id(state).filter(|_| state != *AIR) else {
        return Obstacle::None;
    };
    let name = block.string_id.as_str();
    let passes = registry.liquid_state(state).is_some()
        || matches!(
            name,
            "minecraft:fire" | "minecraft:soul_fire" | "minecraft:structure_void"
        )
        || name.starts_with("minecraft:light_block");
    if passes {
        Obstacle::None
    } else if (block.hardness < 0.0 && !FRAIL.contains(&name)) || IMMUNE.contains(&name) {
        Obstacle::Stops
    } else {
        Obstacle::Breaks
    }
}

/// Break what the dragon's head, neck and body are in, looking at `cells` blocks
/// at most. Whether something it cannot break, or with `mobGriefing` off
/// anything at all, is in its way: that slows it down.
pub(super) fn crush(world: &mut World, parts: &Parts, cells: &mut usize) -> bool {
    let griefing = world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.mob_griefing);
    let mut braked = false;
    for (part, aabb) in parts {
        if !matches!(part, Part::Head | Part::Neck | Part::Body) {
            continue;
        }
        let (low, high) = (aabb.min.floor().as_ivec3(), aabb.max.floor().as_ivec3());
        for x in low.x..=high.x {
            for y in low.y..=high.y {
                for z in low.z..=high.z {
                    let Some(left) = cells.checked_sub(1) else {
                        return braked;
                    };
                    *cells = left;
                    let pos = IVec3::new(x, y, z);
                    let Some(state) = world.block_at(pos) else {
                        continue;
                    };
                    match obstacle_in(world.registry(), state) {
                        Obstacle::None => {}
                        Obstacle::Breaks if griefing => crush_block(world, pos),
                        Obstacle::Breaks | Obstacle::Stops => braked = true,
                    }
                }
            }
        }
    }
    braked
}

/// Players a dragon may touch.
pub type Bystander = (Entity, &'static Position, Option<&'static GameMode>);
pub type Hurtable = (With<Player>, With<Health>, Without<Dead>);

/// What a dragon strikes with in a tick.
pub(super) struct Reach {
    /// Its parts as they are.
    pub wings: Parts,
    /// Its parts as it held them a tick ago, but where it is now: BDS bites with the head
    /// and the neck of the last tick, so not at all in its first.
    pub jaws: Option<Parts>,
}

fn meet(parts: &Parts, part: Part, reach: DVec3, below: f64, body: &Aabb) -> bool {
    parts.iter().any(|(at, aabb)| {
        *at == part
            && aabb
                .inflate(reach)
                .offset(DVec3::NEG_Y * below)
                .intersects(body)
    })
}

/// It strikes the players its wings and its bite reach, unless it is reeling from a hit
/// itself: each blow throws them straight away from its own place, as any mob's does.
/// Perched it only bites (provisional: of its wings then nothing was seen).
pub(super) fn touch(
    world: &mut World,
    dragon: Entity,
    reach: &Reach,
    bystanders: &mut QueryState<Bystander, Hurtable>,
) {
    let now = world.resource::<TickCounter>().current;
    let reeling = world
        .get::<HurtTimer>(dragon)
        .is_some_and(|timer| now < timer.until_tick);
    let perched = world
        .get::<Dragon>(dragon)
        .is_none_or(|state| state.phase.perched());
    let Some(feet) = world.get::<Position>(dragon).map(|at| at.0) else {
        return;
    };
    if reeling {
        return;
    }
    let mut struck = Vec::new();
    for (player, eyes, mode) in bystanders.iter(world) {
        if mode.is_some_and(|mode| !mode.allows_damage()) {
            continue;
        }
        let stands = eyes.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
        let body = Aabb::from_feet(stands, PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT);
        if !perched && meet(&reach.wings, Part::Wing, GUST, GUST_BELOW, &body) {
            struck.push((player, WING_DAMAGE));
        }
        let bites = |part| {
            let jaws = reach.jaws.as_ref();
            jaws.is_some_and(|jaws| meet(jaws, part, DVec3::splat(BITE), 0.0, &body))
        };
        if bites(Part::Head) || bites(Part::Neck) {
            struck.push((player, BITE_DAMAGE));
        }
    }
    for (player, damage) in struck {
        let hit = Hit {
            damage,
            cause: ActorDamageCause::EntityAttack,
            attacker: Some(dragon),
            by_player: false,
            knockback_from: Some(feet),
            knockback_power: KnockbackPower::DEFAULT,
        };
        hurt_player(world, player, &hit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Of every block type that stays where it is put, those BDS's dragon left are
    /// those ours does not break.
    #[test]
    fn a_dragon_breaks_the_blocks_it_breaks_on_bds() {
        let native: serde_json::Value =
            serde_json::from_str(include_str!("testdata/bds-1.26.71-blocks.json")).unwrap();
        let names = |key: &str| -> Vec<String> {
            let rows = native[key].as_array().unwrap().iter();
            rows.map(|name| format!("minecraft:{}", name.as_str().unwrap()))
                .collect()
        };
        let (left, broken) = (names("left"), names("broken"));
        assert!(left.len() == 45 && broken.len() > 1300);
        let registry = BlockRegistry::vanilla();
        // Blocks the registry does not have yet cannot be asked for.
        let known = |names: &[String]| -> Vec<(String, u32)> {
            let states = names
                .iter()
                .filter_map(|name| Some((name.clone(), registry.default_state_id_by_name(name)?)));
            states.collect()
        };
        let (left, broken) = (known(&left), known(&broken));
        assert!(left.len() == 45 && broken.len() > 1250, "{}", broken.len());
        let breaks = |state: u32| matches!(obstacle_in(registry, state), Obstacle::Breaks);
        let wrong: Vec<String> = left
            .into_iter()
            .filter(|(_, state)| breaks(*state))
            .chain(broken.into_iter().filter(|(_, state)| !breaks(*state)))
            .map(|(name, _)| name)
            .collect();
        assert!(wrong.is_empty(), "{wrong:?}");
    }
}
