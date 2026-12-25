//! `minecraft:break_blocks`: a ravager breaks the leaves, crops and plants its
//! box touches, unless `mobGriefing` is off. They drop what they drop when
//! nobody breaks them by hand.
//!
//! Provisional: [`REACH`], Java Edition's; it breaks them whether it moves or
//! not, and looks for no way through leaves.

use bevy_ecs::prelude::*;
use glam::IVec3;

use crate::entity::components::{PhysicsBody, Position};
use crate::entity::mob::components::ravager::TramplesConfig;
use crate::entity::mob::state::Dead;
use crate::entity::systems::BlockSource;
use crate::server::game::blocks::destroy_block;
use crate::world::weather::rule_on;

/// How far beside its box it breaks blocks.
const REACH: f64 = 0.2;
/// The widest and highest box that is looked at, in blocks.
const MOST: i32 = 8;

type Trampling = (
    &'static TramplesConfig,
    &'static Position,
    &'static PhysicsBody,
);

/// System (exclusive, `EntityLogicSet`): break what is in the way.
pub fn trample(
    world: &mut World,
    mobs: &mut QueryState<Trampling, Without<Dead>>,
    mut broken: Local<Vec<IVec3>>,
) {
    if mobs.iter(world).next().is_none() || !rule_on(world, "mobgriefing") {
        return;
    }
    for (blocks, position, body) in mobs.iter(world) {
        let feet = position.0;
        let aside = body.width / 2.0 + REACH;
        let low = (feet - glam::DVec3::new(aside, 0.0, aside))
            .floor()
            .as_ivec3();
        let high = (feet + glam::DVec3::new(aside, body.height, aside))
            .floor()
            .as_ivec3()
            .min(low + IVec3::splat(MOST));
        for x in low.x..=high.x {
            for y in low.y..=high.y {
                for z in low.z..=high.z {
                    let at = IVec3::new(x, y, z);
                    if world
                        .block_at(at)
                        .is_some_and(|state| blocks.0.contains(state))
                    {
                        broken.push(at);
                    }
                }
            }
        }
    }
    for at in broken.drain(..) {
        destroy_block(world, at);
    }
}
