//! `minecraft:trail`: a mob leaves blocks where it walks (the snow golem's
//! snow layers; the component is compiled in `mob::components::golem`).
//!
//! Each tick, while `mobGriefing` is on, a living mob whose `spawn_filter`
//! passes puts its `block_type` into the block at its feet plus
//! `spawn_offset`, when that block is air and what is below can hold it. What
//! holds a snow layer is measured (`minecraft:snow_layer/down` of
//! `support_holders.json`): a golem in mid-air or on ice leaves none.
//! Provisional: BDS was not asked how often it places one, nor whether it
//! covers more than the feet block (Java Edition's snow golem covers the four
//! blocks under its corners).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use crate::entity::components::{Position, Rotation};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::TrailConfig;
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::state::Dead;
use crate::entity::systems::BlockSource;
use crate::server::game::block_update::support;
use crate::server::game::blocks::set_block;
use crate::server::game::vibration::{GameEvent, to_block};
use crate::world::chunk::blocks::AIR;
use crate::world::rules::GameRules;

/// System (exclusive, `EntityLogicSet`): place the trail blocks of this
/// tick.
#[allow(clippy::type_complexity)]
pub fn tick_trails(
    world: &mut World,
    mobs: &mut QueryState<
        (Entity, &TrailConfig, &Position, &Rotation),
        (With<MobKind>, Without<Dead>),
    >,
    mut due: Local<Vec<(Entity, IVec3)>>,
) {
    if world
        .get_resource::<GameRules>()
        .is_some_and(|rules| !rules.mob_griefing)
    {
        return;
    }
    // A mob that has not left its block finds its own trail there.
    due.extend(
        mobs.iter(world)
            .map(|(mob, trail, position, rotation)| {
                let at = position.0 + turned(trail.offset, rotation.yaw);
                (mob, at.floor().as_ivec3())
            })
            .filter(|&(_, pos)| world.block_at(pos) == Some(*AIR)),
    );
    for (mob, pos) in due.drain(..) {
        let Some(trail) = world.get::<TrailConfig>(mob) else {
            continue;
        };
        let state = trail.state;
        let passes = trail.filter.as_ref().is_none_or(|filter| {
            filter.evaluate(&MobFacts {
                world,
                entity: mob,
                other: None,
            })
        });
        // Asked again: another mob may have filled the block this tick.
        let fits = world.block_at(pos) == Some(*AIR)
            && world
                .registry()
                .get_by_runtime_id(state)
                .is_some_and(|entry| {
                    // A falling block needs nothing to stay where it is set:
                    // it falls. A trail is only laid on what holds it.
                    if !entry.data.falling {
                        return support::stays(&*world, pos, entry, state);
                    }
                    world.block_at(pos - IVec3::Y).is_some_and(|below| {
                        support::holds(&*world, below, support::Face::Up, Some(&trail.holder))
                    })
                });
        if passes && fits {
            set_block(world, pos, state, false);
            to_block(world, pos, state, GameEvent::BlockPlace, Some(mob));
        }
    }
}

/// `offset` (x right, z ahead) turned to `yaw` degrees.
fn turned(offset: DVec3, yaw: f32) -> DVec3 {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    DVec3::new(
        -offset.x * cos - offset.z * sin,
        offset.y,
        -offset.x * sin + offset.z * cos,
    )
}
