//! Beehives and bee nests full of honey give honeycombs to shears and a honey
//! bottle to a glass bottle (captured: three combs popping one by one, the
//! sounds at the far corner of the block, the level back to 0).
//!
//! Bees, and their anger when nothing smokes the hive, are not here.

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::{Click, exchange, set_state, sound};
use crate::registry::block::StateValue;

const HONEY: &str = "honey_level";
const FULL: i32 = 5;
const HONEYCOMBS: usize = 3;

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    if click.int(HONEY) < FULL {
        return None;
    }
    let heard = match click.held.as_ref()?.item_id() {
        "minecraft:shears" => {
            for _ in 0..HONEYCOMBS {
                if let Some(comb) =
                    crate::server::game::world_stack(world, "minecraft:honeycomb", 1)
                {
                    crate::server::game::block_drops::pop_resource(world, click.pos, comb);
                }
            }
            crate::server::game::durability::wear_held_predicted(world, click.player, 1);
            "block.beehive.shear"
        }
        "minecraft:glass_bottle" => {
            let honey = crate::server::game::world_stack(world, "minecraft:honey_bottle", 1);
            exchange(world, click.player, honey);
            "bucket.fill.water"
        }
        _ => return None,
    };
    set_state(world, click.pos, HONEY, StateValue::Int(0));
    sound(world, click.pos.as_dvec3() + DVec3::ONE, heard, -1);
    Some(true)
}
