//! `minecraft:behavior.avoid_block`: walk away from the nearest listed block.
//!
//! Every `tick_interval` ticks the goal looks for the nearest listed block
//! within `search_range` across and `search_height` up and down; chunk
//! sections whose palette names none are skipped whole. The mob then walks
//! to a random position up to [`AVOID_BLOCK_FLEE_XZ`] away that is not
//! toward the block and at least `search_range` from it, at the sprint speed
//! while the block is within [`AVOID_BLOCK_SPRINT_DISTANCE`], repeating its
//! sound. It forgets its target when it starts and when it stops, and its
//! `on_escape` events fire when it stops.
//!
//! Measured on BDS 1.26.71 (`mob/testdata/bds-1.26.71-nether.json`): a hoglin
//! minds a warped fungus 8 blocks off and 4 up, not 9 off or 5 up; its flights
//! end 8.6 to 21 blocks from the block; one that hunted a player forgot it in
//! the tick it set off and again as it arrived, with `on_escape`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::goals::GoalContext;
use crate::entity::components::RuntimeId;
use crate::entity::mob::components::{AvoidBlockGoal, FleeSound};
use crate::entity::mob::constants::{
    AVOID_BLOCK_FLEE_XZ, AVOID_BLOCK_FLEE_Y, AVOID_BLOCK_SPRINT_DISTANCE, TICKS_PER_SECOND,
};
use crate::entity::mob::state::Dead;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_local_coords};

/// Runtime state of the flee goals.
#[derive(Debug, Default)]
pub struct FleeState {
    /// The centre of the block being avoided.
    block: Option<DVec3>,
    /// The tick the flee sound may play again.
    next_sound: u64,
}

/// The centre of the block nearest to `feet`, at most `reach` from its block
/// on each axis, whose state is `wanted`.
pub(super) fn nearest_block(
    world: &World,
    feet: DVec3,
    reach: IVec3,
    wanted: impl Fn(u32) -> bool,
) -> Option<DVec3> {
    let origin = feet.floor().as_ivec3();
    let (min, max) = (origin - reach, origin + reach);
    let chunks = world.get_resource::<ChunkManager>()?;
    let mut nearest: Option<(f64, DVec3)> = None;
    for cx in (min.x >> 4)..=(max.x >> 4) {
        for cz in (min.z >> 4)..=(max.z >> 4) {
            let Some(chunk) = chunks
                .get_by_coords(cx, cz)
                .and_then(|chunk| world.get::<ChunkData>(chunk))
            else {
                continue;
            };
            for section in (min.y >> 4)..=(max.y >> 4) {
                if !chunk.inner.section_may_hold(section, &wanted) {
                    continue;
                }
                let low = IVec3::new(cx, section, cz) * 16;
                let from = min.max(low);
                let to = max.min(low + IVec3::splat(15));
                for y in from.y..=to.y {
                    for x in from.x..=to.x {
                        for z in from.z..=to.z {
                            let (lx, ly, lz) = world_to_local_coords(x, y, z);
                            if !wanted(chunk.inner.get_block(lx, ly, lz)) {
                                continue;
                            }
                            let centre = IVec3::new(x, y, z).as_dvec3() + DVec3::splat(0.5);
                            let distance = centre.distance_squared(feet);
                            if nearest.is_none_or(|(best, _)| distance < best) {
                                nearest = Some((distance, centre));
                            }
                        }
                    }
                }
            }
        }
    }
    nearest.map(|(_, centre)| centre)
}

impl GoalContext<'_> {
    /// Whether this is one of the mob's own ticks of an `interval`: mobs
    /// take turns by their runtime id.
    pub(super) fn on_interval(&self, interval: u64) -> bool {
        self.world
            .get::<RuntimeId>(self.entity)
            .map_or(0, |id| id.0 as u64)
            .wrapping_add(self.tick)
            .is_multiple_of(interval)
    }

    /// Play the flee sound unless its interval still runs.
    pub(super) fn flee_sound(&mut self, sound: &FleeSound) {
        let Some(name) = &sound.name else {
            return;
        };
        if self.tick < self.states.flee.next_sound {
            return;
        }
        let (min, max) = sound.interval;
        let wait = min + (max - min) * self.rng.r#gen::<f32>();
        self.states.flee.next_sound = self.tick + (wait * TICKS_PER_SECOND) as u64;
        self.effects.sounds.push(name.clone());
    }

    /// The mob died and its goals only stop: it escapes nothing and keeps its
    /// target.
    pub(super) fn dying(&self) -> bool {
        self.config::<Dead>().is_some()
    }

    /// Forget the attack target, if there is one.
    pub(super) fn forget_target(&mut self) {
        if self.states.targets.target.is_some() {
            self.set_target(None);
        }
    }

    pub(super) fn avoid_block_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<AvoidBlockGoal>() else {
            return false;
        };
        if !self.on_interval(goal.tick_interval) {
            return false;
        }
        let reach = IVec3::new(goal.search_range, goal.search_height, goal.search_range);
        let wanted = |state| goal.avoids(state);
        let Some(block) = nearest_block(self.world, self.body.feet, reach, wanted) else {
            return false;
        };
        let far_enough = self
            .prepare_random_path(AVOID_BLOCK_FLEE_XZ, AVOID_BLOCK_FLEE_Y, Some(block))
            .is_some_and(|target| target.distance(block) >= f64::from(goal.search_range));
        if far_enough {
            self.states.flee.block = Some(block);
        }
        far_enough
    }

    pub(super) fn avoid_block_start(&mut self) {
        let speed = self
            .config::<AvoidBlockGoal>()
            .map_or(1.0, |goal| goal.walk_speed);
        self.follow_staged(speed);
        self.forget_target();
    }

    pub(super) fn avoid_block_tick(&mut self) {
        let (Some(goal), Some(block)) = (self.config::<AvoidBlockGoal>(), self.states.flee.block)
        else {
            return;
        };
        let close = self.body.feet.distance(block) < AVOID_BLOCK_SPRINT_DISTANCE;
        self.nav.set_speed(if close {
            goal.sprint_speed
        } else {
            goal.walk_speed
        });
        self.flee_sound(&goal.sound);
    }

    pub(super) fn avoid_block_stop(&mut self) {
        self.states.flee.block = None;
        self.nav.stop(self.movement);
        if self.dying() {
            return;
        }
        self.forget_target();
        if let Some(goal) = self.config::<AvoidBlockGoal>() {
            self.effects.events.extend(goal.on_escape.iter().cloned());
        }
    }
}
