//! What the dragon does to what it flies into: blocks its head, neck and body
//! pass through are gone, without drops, and actors its wings brush are thrown
//! aside, and hurt while it flies, as is whoever its head or neck touches.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use unastar_data::actor_components::body::ActorDamageCause;

use super::Dragon;
use super::parts::{Part, Parts};
use crate::ecs::TickCounter;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{GameMode, Health, PhysicsBody, Player, Position, Velocity};
use crate::entity::mob::combat::{Hit, HurtTimer, hurt_mob};
use crate::entity::mob::components::{AttackConfig, KnockbackPower};
use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::state::Dead;
use crate::entity::player_life::hurt::push_player;
use crate::entity::player_life::hurt_player;
use crate::entity::systems::BlockSource;
use crate::registry::collision::Aabb;
use crate::server::game::blocks::crush_block;
use crate::world::chunk::blocks::AIR;
use crate::world::rules::GameRules;

/// How much wider than the wings the wind they make is, and how far below them.
const GUST: DVec3 = DVec3::new(4.0, 2.0, 4.0);
const GUST_BELOW: f64 = 2.0;
/// How far around its head and neck it bites.
const BITE: f64 = 1.0;
/// The push of a gust one block from the middle of its body, and its lift.
const PUSH: f64 = 4.0;
const PUSH_LIFT: f64 = 0.2;
/// The least squared distance it counts from there.
const NEAREST: f64 = 0.1;

/// Blocks a dragon cannot break. The packs do not say which: those of Java
/// Edition's list that Bedrock has, provisional.
const IMMUNE: [&str; 13] = [
    "minecraft:bedrock",
    "minecraft:crying_obsidian",
    "minecraft:end_gateway",
    "minecraft:end_portal",
    "minecraft:end_portal_frame",
    "minecraft:end_stone",
    "minecraft:iron_bars",
    "minecraft:jigsaw",
    "minecraft:moving_block",
    "minecraft:obsidian",
    "minecraft:reinforced_deepslate",
    "minecraft:respawn_anchor",
    "minecraft:structure_block",
];

/// What is in the way of a dragon.
enum Obstacle {
    None,
    Breaks,
    Stops,
}

fn obstacle(world: &World, state: u32) -> Obstacle {
    let registry = world.registry();
    let Some(block) = registry.get_by_runtime_id(state).filter(|_| state != *AIR) else {
        return Obstacle::None;
    };
    let name = block.string_id.as_str();
    let passes = registry.liquid_state(state).is_some()
        || matches!(name, "minecraft:fire" | "minecraft:soul_fire")
        || name.starts_with("minecraft:light_block");
    if passes {
        Obstacle::None
    } else if block.hardness < 0.0 || IMMUNE.contains(&name) {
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
                    match obstacle(world, state) {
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

/// Players and living mobs a dragon may touch.
pub type Bystander = (
    Entity,
    &'static Position,
    Option<&'static PhysicsBody>,
    Has<Player>,
    Option<&'static GameMode>,
);
pub type Hurtable = (With<Health>, Without<Dead>, Without<super::HealsDragons>);

/// Its wings throw aside whom they brush, and it hurts whom it touches, unless it
/// is reeling from a hit itself.
pub(super) fn touch(
    world: &mut World,
    dragon: Entity,
    parts: &Parts,
    bystanders: &mut QueryState<Bystander, Hurtable>,
) {
    let now = world.resource::<TickCounter>().current;
    let reeling = world
        .get::<HurtTimer>(dragon)
        .is_some_and(|timer| now < timer.until_tick);
    let perched = world
        .get::<Dragon>(dragon)
        .is_none_or(|state| state.phase.perched());
    if reeling {
        return;
    }
    let near = parts.iter().fold(parts[0].1, |all, (_, aabb)| {
        Aabb::new(all.min.min(aabb.min), all.max.max(aabb.max))
    });
    let near = near.inflate(GUST + DVec3::Y * GUST_BELOW);
    let middle = parts[2].1.feet();
    let mut brushed = Vec::new();
    for (actor, position, body, player, mode) in bystanders.iter(world) {
        let aabb = if player {
            let feet = position.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
            Aabb::from_feet(feet, PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT)
        } else if let Some(body) = body {
            Aabb::from_feet(position.0, body.width, body.height)
        } else {
            continue;
        };
        if actor == dragon
            || !near.intersects(&aabb)
            || mode.is_some_and(|mode| !mode.allows_damage())
        {
            continue;
        }
        let touches = |part: Part, reach: DVec3, below: f64| {
            parts.iter().any(|(at, wing)| {
                *at == part
                    && wing
                        .inflate(reach)
                        .offset(DVec3::NEG_Y * below)
                        .intersects(&aabb)
            })
        };
        let gust = touches(Part::Wing, GUST, GUST_BELOW);
        let bite = [Part::Head, Part::Neck]
            .into_iter()
            .any(|part| touches(part, DVec3::splat(BITE), 0.0));
        if gust || bite {
            brushed.push((actor, player, aabb.feet(), gust, bite || !perched));
        }
    }
    let damage = world
        .get::<AttackConfig>(dragon)
        .map_or(0.0, |attack| attack.damage_max);
    for (actor, player, feet, gust, hurts) in brushed {
        if hurts && damage > 0.0 {
            let hit = Hit {
                damage,
                cause: ActorDamageCause::EntityAttack,
                attacker: Some(dragon),
                by_player: false,
                knockback_from: Some(middle),
                knockback_power: KnockbackPower::DEFAULT,
            };
            if player {
                hurt_player(world, actor, &hit);
            } else {
                hurt_mob(world, actor, hit);
            }
        }
        if !gust || world.get::<Dead>(actor).is_some() {
            continue;
        }
        let away = (feet - middle).with_y(0.0);
        let push = away / away.length_squared().max(NEAREST) * PUSH + DVec3::Y * PUSH_LIFT;
        if player {
            push_player(world, actor, push);
        } else if let Some(mut velocity) = world.get_mut::<Velocity>(actor) {
            velocity.0 += push;
        }
    }
}
