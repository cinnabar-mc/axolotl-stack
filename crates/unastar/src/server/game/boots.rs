//! What enchanted boots do to the ground when a player walks on.
//!
//! - **Frost Walker** freezes the still water on the level a player walks on,
//!   under open air, as far as 2 blocks and one more for each level around it.
//!   What stands in the way of the ice keeps its water.
//! - **Soul Speed** wears the boots by 1 in one of 25 blocks walked on soul
//!   sand or soul soil.
//!
//! The speed that Soul Speed, Depth Strider and Swift Sneak give is the movement
//! simulation's (`player_life::authority`). Both rules act when a player on the
//! ground, by the server's own copy of it, comes into another block. Not
//! measured on BDS 1.26.51: the numbers are Java Edition's.
//!
//! **Cost.** A player that wears neither costs a look at its boots each tick;
//! one that freezes water reads at most 11 x 11 blocks per block walked.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use unastar_rules::ids::Enchantment;

use super::blocks::set_block;
use super::blocks::together::together;
use super::durability::wear_armour_piece;
use crate::entity::components::{
    ArmourInventory, DroppedItem, GameMode, PhysicsBody, Player, Position,
};
use crate::entity::player_life::Dead;
use crate::entity::player_life::authority::PlayerMotion;
use crate::entity::riding::Riding;
use crate::entity::systems::BlockSource;
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::registry::block::{BlockId, LiquidKind};
use crate::registry::collision::Aabb;

/// The boots among the armour slots.
const BOOTS: usize = 3;
/// Frost Walker reaches this and a block more for each level, up to a level a
/// command can give and no table does.
const FROST_REACH: i32 = 2;
const MAX_FROST_LEVEL: u8 = 3;
/// One block in this many walked with Soul Speed wears the boots.
const SOUL_WEAR: u32 = 25;
/// How far below the feet the block somebody walks on is looked for.
const UNDERFOOT: f64 = 0.2;

/// The block a player with such boots was in at its last look.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LastStep(IVec3);

type Walker = (
    Entity,
    &'static Position,
    &'static ArmourInventory,
    &'static PlayerMotion,
    Option<&'static GameMode>,
    Option<&'static LastStep>,
);
type Walking = (With<Player>, Without<Dead>, Without<Riding>);

/// Somebody who came into another block.
struct Step {
    player: Entity,
    feet: DVec3,
    frost: u8,
    soul: u8,
}

/// System (exclusive: edits chunks), after this tick's movement.
pub(crate) fn walk(world: &mut World, walkers: &mut QueryState<Walker, Walking>) {
    let steps: Vec<Step> = walkers
        .iter(world)
        .filter_map(|(player, eyes, armour, motion, mode, last)| {
            let boots = armour.boots();
            let level = |enchantment| boots.enchantment_level(enchantment);
            let (frost, soul) = (
                level(Enchantment::FrostWalker),
                level(Enchantment::SoulSpeed),
            );
            let feet = eyes.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
            let steps = (frost > 0 || soul > 0)
                && motion.body.on_ground
                && mode.is_none_or(GameMode::has_collision)
                && feet.is_finite()
                && last != Some(&LastStep(feet.floor().as_ivec3()));
            steps.then_some(Step {
                player,
                feet,
                frost,
                soul,
            })
        })
        .collect();
    if steps.is_empty() {
        return;
    }
    let mut bodies = None;
    for step in steps {
        let cell = step.feet.floor().as_ivec3();
        world.entity_mut(step.player).insert(LastStep(cell));
        if step.frost > 0 {
            let bodies = bodies.get_or_insert_with(|| bodies_in_the_world(world));
            freeze_water(world, step.feet, step.frost, bodies);
        }
        if step.soul > 0 && on_soul_ground(world, step.feet) {
            let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
            if rng.gen_ratio(1, SOUL_WEAR) {
                wear_armour_piece(world, step.player, BOOTS, 1);
            }
        }
    }
}

fn on_soul_ground(world: &World, feet: DVec3) -> bool {
    let under = (feet - DVec3::Y * UNDERFOOT).floor().as_ivec3();
    world
        .block_at(under)
        .and_then(|state| world.registry().block_id(state))
        .is_some_and(|block| matches!(block, BlockId::SOUL_SAND | BlockId::SOUL_SOIL))
}

/// The boxes of everything ice cannot form in.
fn bodies_in_the_world(world: &mut World) -> Vec<Aabb> {
    type Bodies = (&'static Position, Option<&'static PhysicsBody>, Has<Player>);
    let mut bodies = world.query_filtered::<Bodies, Without<DroppedItem>>();
    bodies
        .iter(world)
        .filter_map(|(position, body, is_player)| {
            if is_player {
                return Some(super::player_box(position.0));
            }
            body.map(|body| Aabb::from_feet(position.0, body.width, body.height))
        })
        .collect()
}

/// Freeze the water around `feet` on the level below them.
fn freeze_water(world: &mut World, feet: DVec3, level: u8, bodies: &[Aabb]) {
    let reach = FROST_REACH + i32::from(level.min(MAX_FROST_LEVEL));
    let under = feet.floor().as_ivec3() - IVec3::Y;
    let edge = f64::from(reach);
    together(world, |world| {
        for x in -reach..=reach {
            for z in -reach..=reach {
                let cell = under + IVec3::new(x, 0, z);
                let middle = cell.as_dvec3() + DVec3::splat(0.5);
                if middle.distance_squared(feet) >= edge * edge
                    || !is_still_water(world, cell)
                    || !is_air(world, cell + IVec3::Y)
                {
                    continue;
                }
                let ice = Aabb::new(cell.as_dvec3(), cell.as_dvec3() + DVec3::ONE);
                if !bodies.iter().any(|body| body.intersects(&ice)) {
                    set_block(world, cell, BlockId::FROSTED_ICE.0, false);
                }
            }
        }
    });
}

fn is_air(world: &World, pos: IVec3) -> bool {
    world
        .block_at(pos)
        .is_some_and(|state| world.registry().is(state, BlockId::AIR))
}

/// A whole block of water, not one another block keeps.
fn is_still_water(world: &World, pos: IVec3) -> bool {
    world
        .block_at(pos)
        .and_then(|state| world.registry().liquid_state(state))
        .is_some_and(|liquid| liquid.kind == LiquidKind::Water && liquid.depth == 0)
}
