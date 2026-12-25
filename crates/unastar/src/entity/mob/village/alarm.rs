//! Villagers hide (`minecraft:behavior.hide`) while they are alarmed: a rung bell
//! sends them to their beds, where each stays the goal's `duration` from when it
//! came, and a raid keeps them there until it is won (`mob::raid`). Raiders alone
//! do not.
//!
//! Measured on BDS 1.26.51 (`unastar-data/data/measured/technical/raid_bell.json`,
//! `raid_normal.json`), also from 32 blocks away. Provisional: [`BELL_REACH`] as
//! the limit.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use crate::ecs::resources::TickCounter;
use crate::entity::components::Position;
use crate::entity::mob::components::raider::HideGoal;
use crate::entity::mob::state::Dead;

/// How far a bell is heard.
const BELL_REACH: f64 = 32.0;

/// The mob goes to hide until this tick; one that hides already stays its time.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Alarmed {
    pub until: u64,
}

/// Those of `mobs` that hide do so from now on for their time.
pub fn alarm(world: &mut World, mobs: &[Entity]) {
    let now = world.resource::<TickCounter>().current;
    for &mob in mobs {
        let ticks = world.get::<HideGoal>(mob).map(|goal| goal.duration_ticks);
        if let Some(ticks) = ticks {
            let until = now + ticks;
            world.entity_mut(mob).insert(Alarmed { until });
        }
    }
}

/// The bell at `at` rang.
pub fn bell_rang(world: &mut World, at: IVec3) {
    let at = at.as_dvec3() + DVec3::splat(0.5);
    let mut mobs = world.query_filtered::<(Entity, &Position), (With<HideGoal>, Without<Dead>)>();
    let near: Vec<Entity> = mobs
        .iter(world)
        .filter(|(_, feet)| feet.0.distance(at) <= BELL_REACH)
        .map(|(mob, _)| mob)
        .collect();
    alarm(world, &near);
}
