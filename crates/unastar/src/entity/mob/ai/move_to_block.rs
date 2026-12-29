//! `minecraft:behavior.move_to_block`: a mob seeks a block and goes there
//! (the bee its flowers and its hive).
//!
//! The mob looks for the block every `tick_interval` ticks, at most once in
//! [`BLOCK_SEARCH_TICKS`], and then with a chance of `start_chance`: the nearest
//! one it seeks, or any with `random`, within `search_range` blocks across
//! and `search_height` up and down. It is there once its feet are within
//! `goal_radius` of the block's cell; `on_reach` fires, it stays for
//! `stay_duration` seconds (BDS 1.26.71: a bee 400 ticks at its flower), and `on_stay_completed` fires.
//!
//! Provisional, no capture shows one: where `goal_radius` is measured from
//! (from the middle of a solid block a bee could not come within its hive's
//! 0.633) and that a mob gives a block up after [`TRIES`] failed paths.

use glam::{DVec3, IVec3};
use rand::Rng;

use super::goals::GoalContext;
use crate::entity::mob::components::MoveToBlockGoal;
use crate::entity::mob::components::block_trigger::block_passes;
use crate::entity::mob::constants::{BLOCK_SEARCH_TICKS, LOOK_AT_PLAYER_HEAD_TURN};
use crate::entity::systems::BlockSource;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};

/// Paths to the block that may fail in a row.
const TRIES: u32 = 3;

/// Runtime state of the goal.
#[derive(Debug, Default)]
pub struct ToBlockState {
    /// The next tick the mob looks for a block; drawn when first asked, so
    /// mobs that appear together do not all look in one tick.
    search_at: Option<u64>,
    block: Option<IVec3>,
    reached: bool,
    /// Ticks it has stayed.
    stayed: u32,
    failed: u32,
}

impl GoalContext<'_> {
    /// Every block the goal seeks within its reach, read only from sections
    /// whose palette lists one.
    fn each_sought(&self, goal: &MoveToBlockGoal, mut found: impl FnMut(IVec3)) {
        let origin = self.body.feet.floor().as_ivec3();
        let reach = IVec3::new(goal.search_range, goal.search_height, goal.search_range);
        let (min, max) = (origin - reach, origin + reach);
        let Some(chunks) = self.world.get_resource::<ChunkManager>() else {
            return;
        };
        let (first, last) = (
            world_to_chunk_coords(min.x, min.z),
            world_to_chunk_coords(max.x, max.z),
        );
        for cx in first.0..=last.0 {
            for cz in first.1..=last.1 {
                let Some(chunk) = chunks
                    .get_by_coords(cx, cz)
                    .and_then(|chunk| self.world.get::<ChunkData>(chunk))
                else {
                    continue;
                };
                for y in min.y..=max.y {
                    if !chunk
                        .inner
                        .section_may_contain(y, |state| goal.seeks(state))
                    {
                        continue;
                    }
                    for x in min.x.max(cx * 16)..=max.x.min(cx * 16 + 15) {
                        for z in min.z.max(cz * 16)..=max.z.min(cz * 16 + 15) {
                            let (lx, ly, lz) = world_to_local_coords(x, y, z);
                            if goal.seeks(chunk.inner.get_block(lx, ly, lz)) {
                                found(IVec3::new(x, y, z));
                            }
                        }
                    }
                }
            }
        }
    }

    /// Whether the block at `pos` is still one the mob seeks.
    fn sought(&self, goal: &MoveToBlockGoal, pos: IVec3) -> bool {
        self.world
            .block_at(pos)
            .is_some_and(|state| goal.seeks(state))
            && goal
                .filter
                .as_ref()
                .is_none_or(|filter| block_passes(self.world, self.entity, pos, filter))
    }

    fn find_sought(&mut self, goal: &MoveToBlockGoal) -> Option<IVec3> {
        let mut found = Vec::new();
        self.each_sought(goal, |pos| found.push(pos));
        found.retain(|pos| self.sought(goal, *pos));
        if goal.random {
            return (!found.is_empty()).then(|| found[self.rng.gen_range(0..found.len())]);
        }
        let origin = self.body.feet.floor().as_ivec3();
        found
            .into_iter()
            .min_by_key(|pos| (*pos - origin).length_squared())
    }

    fn at_block(&self, goal: &MoveToBlockGoal, pos: IVec3) -> bool {
        let (feet, cell) = (self.body.feet, pos.as_dvec3());
        feet.distance(feet.clamp(cell, cell + DVec3::ONE)) <= goal.goal_radius
    }

    /// Stage a path to the block at `pos`.
    fn path_to_block(&mut self, goal: &MoveToBlockGoal, pos: IVec3) -> bool {
        self.path_toward(pos.as_dvec3() + DVec3::new(0.5, 0.0, 0.5) + goal.offset)
    }

    pub(super) fn go_to_block_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<MoveToBlockGoal>() else {
            return false;
        };
        let Some(next) = self.states.to_block.search_at else {
            let wait = self.rng.gen_range(1..=BLOCK_SEARCH_TICKS);
            self.states.to_block.search_at = Some(self.tick + wait);
            return false;
        };
        if self.tick < next || !self.may_search() {
            return false;
        }
        self.states.to_block.search_at =
            Some(self.tick + goal.tick_interval.max(BLOCK_SEARCH_TICKS));
        if self.rng.r#gen::<f32>() >= goal.start_chance {
            return false;
        }
        let Some(block) = self.find_sought(goal) else {
            return false;
        };
        self.states.staging.clear();
        if !self.at_block(goal, block) && !self.path_to_block(goal, block) {
            return false;
        }
        self.states.to_block = ToBlockState {
            search_at: self.states.to_block.search_at,
            block: Some(block),
            ..ToBlockState::default()
        };
        true
    }

    pub(super) fn go_to_block_start(&mut self) {
        let speed = self
            .config::<MoveToBlockGoal>()
            .map_or(1.0, |goal| goal.speed_multiplier);
        self.follow_staged(speed);
    }

    pub(super) fn go_to_block_can_continue(&self) -> bool {
        self.config::<MoveToBlockGoal>().is_some_and(|goal| {
            self.states
                .to_block
                .block
                .is_some_and(|block| self.sought(goal, block))
        })
    }

    pub(super) fn go_to_block_tick(&mut self) {
        let (Some(goal), Some(block)) =
            (self.config::<MoveToBlockGoal>(), self.states.to_block.block)
        else {
            return;
        };
        if !self.at_block(goal, block) {
            if self.nav.is_done() && self.may_search() {
                if self.path_to_block(goal, block) {
                    self.follow_staged(goal.speed_multiplier);
                }
                // A path that ends short of the block counts as well: the
                // next one from there would too.
                self.states.to_block.failed += 1;
                if self.states.to_block.failed >= TRIES {
                    self.states.to_block.block = None;
                }
            }
            return;
        }
        // It goes on to the end of its path, in the middle of the cell.
        self.look.look_at(
            block.as_dvec3() + DVec3::splat(0.5),
            LOOK_AT_PLAYER_HEAD_TURN,
        );
        if !std::mem::replace(&mut self.states.to_block.reached, true) {
            self.fire_at_block(&goal.on_reach, block);
        }
        self.states.to_block.stayed += 1;
        if self.states.to_block.stayed >= goal.stay_ticks {
            if goal.stay_ticks > 0 {
                self.fire_at_block(&goal.on_stay_completed, block);
            }
            self.states.to_block.block = None;
        }
    }

    pub(super) fn go_to_block_stop(&mut self) {
        self.nav.stop(self.movement);
        self.states.to_block.block = None;
    }
}
