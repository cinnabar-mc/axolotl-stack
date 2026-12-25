//! `minecraft:behavior.harvest_farm_block` and
//! `minecraft:behavior.fertilize_farm_block`: a farmer walks to the nearest
//! block of its field that needs it and works on it (`server::game::farming`).
//!
//! It reaps ripe crops, and sows free farmland when it carries something to
//! sow; or it uses bone meal on a growing crop. Ranges, waits and speeds are
//! the definition's and the published defaults. A search reads only sections
//! whose palette lists farmland or a crop. `mobGriefing` off keeps farmers
//! from both. A block it finds no way to is left alone for [`SHUN_TICKS`], and
//! it soon looks for another one.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::carry::griefing;
use super::goals::GoalContext;
use crate::entity::mob::components::village_life::{
    FarmSearch, FertilizeFarmGoal, HarvestFarmGoal,
};
use crate::entity::mob::constants::RAID_HEAD_TURN;
use crate::entity::systems::BlockSource;
use crate::server::game::farming::{
    FarmWork, has_bone_meal, has_seed, is_farmland, is_growing, is_ripe,
};
use crate::world::chunk::blocks::AIR;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};

/// Ticks a walk to a block of the field may take.
const WALK_TICKS: u32 = 400;
/// How long a farmer does not go for a block out of its reach, and the most of
/// those it remembers.
const SHUN_TICKS: u64 = 2400;
const MAX_SHUNNED: usize = 64;
/// Ticks until it looks for another block instead.
const TRY_NEXT_TICKS: u64 = 20;

/// Runtime state of one farming goal.
#[derive(Debug, Default)]
pub struct FarmState {
    /// The next tick it looks for work; drawn when first asked.
    next: Option<u64>,
    block: Option<IVec3>,
    walked: u32,
    /// Bone meal used on the block.
    used: u32,
    /// Blocks out of reach, and until when they are left alone.
    shunned: Vec<(IVec3, u64)>,
}

impl FarmState {
    /// Leave `block` alone for a while and try the next soon, or after `rest`
    /// ticks once there are too many to remember.
    fn shun(&mut self, block: IVec3, now: u64, rest: u64) {
        let full = self.shunned.len() == MAX_SHUNNED;
        if full {
            self.shunned.remove(0);
        }
        self.shunned.push((block, now + SHUN_TICKS));
        let wait = if full {
            rest.max(TRY_NEXT_TICKS)
        } else {
            TRY_NEXT_TICKS
        };
        self.next = Some(now + wait);
    }
}

fn middle(block: IVec3) -> DVec3 {
    block.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)
}

impl GoalContext<'_> {
    /// The nearest block in the search's box to work at: `job` names it for a
    /// block, its own or the one above farmland. Only sections that may hold
    /// one of `kinds` are read. A search of [`FarmSearch::count`] blocks takes
    /// the first of that many random ones instead.
    fn field_block(
        &mut self,
        search: &FarmSearch,
        kinds: impl Fn(u32) -> bool,
        job: impl Fn(IVec3, u32) -> Option<IVec3>,
    ) -> Option<IVec3> {
        let origin = self.body.feet.floor().as_ivec3();
        let reach = IVec3::new(search.range, search.height, search.range);
        if search.count > 0 {
            return (0..search.count).find_map(|_| {
                let at = origin
                    + IVec3::new(
                        self.rng.gen_range(-reach.x..=reach.x),
                        self.rng.gen_range(-reach.y..=reach.y),
                        self.rng.gen_range(-reach.z..=reach.z),
                    );
                job(at, self.world.block_at(at)?)
            });
        }
        let (min, max) = (origin - reach, origin + reach);
        let first = world_to_chunk_coords(min.x, min.z);
        let last = world_to_chunk_coords(max.x, max.z);
        let chunks = self.world.get_resource::<ChunkManager>()?;
        let mut nearest: Option<(i32, IVec3)> = None;
        for cx in first.0..=last.0 {
            for cz in first.1..=last.1 {
                let chunk = chunks.get_by_coords(cx, cz);
                let Some(chunk) = chunk.and_then(|chunk| self.world.get::<ChunkData>(chunk)) else {
                    continue;
                };
                // The farmland of the lowest row lies below it.
                for y in min.y - 1..=max.y {
                    if !chunk.inner.section_may_contain(y, &kinds) {
                        continue;
                    }
                    for x in min.x.max(cx * 16)..=max.x.min(cx * 16 + 15) {
                        for z in min.z.max(cz * 16)..=max.z.min(cz * 16 + 15) {
                            let (lx, ly, lz) = world_to_local_coords(x, y, z);
                            let state = chunk.inner.get_block(lx, ly, lz);
                            if !kinds(state) {
                                continue;
                            }
                            let Some(at) = job(IVec3::new(x, y, z), state) else {
                                continue;
                            };
                            let distance = (at - origin).length_squared();
                            if (min.y..=max.y).contains(&at.y)
                                && nearest.is_none_or(|(best, _)| distance < best)
                            {
                                nearest = Some((distance, at));
                            }
                        }
                    }
                }
            }
        }
        nearest.map(|(_, at)| at)
    }

    fn at_field_block(&self, search: &FarmSearch, block: IVec3) -> bool {
        let way = middle(block) - self.body.feet;
        way.with_y(0.0).length() <= search.goal_radius && way.y.abs() <= 1.5
    }

    /// Whether the farmer can work on `block`: it stands there or knows a way.
    fn reaches(&mut self, search: &FarmSearch, block: IVec3) -> bool {
        self.at_field_block(search, block) || self.path_toward(middle(block))
    }

    /// Walk to `block`; `true` once there.
    fn walk_to_block(&mut self, search: &FarmSearch, speed: f32, block: IVec3) -> bool {
        self.look
            .look_at(middle(block) + DVec3::Y * 0.5, RAID_HEAD_TURN);
        if self.at_field_block(search, block) {
            self.nav.stop(self.movement);
            return true;
        }
        if self.nav.is_done() {
            self.repath_toward(middle(block), speed);
        }
        false
    }

    fn wait_up_to(&mut self, ticks: u64) -> u64 {
        self.tick + self.rng.gen_range(0..=ticks)
    }

    // ----- behavior.harvest_farm_block -----

    pub(super) fn harvest_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<HarvestFarmGoal>() else {
            return false;
        };
        let Some(next) = self.states.harvest.next else {
            self.states.harvest.next = Some(self.wait_up_to(goal.first_search_ticks));
            return false;
        };
        if self.tick < next || !griefing(self.world) {
            return false;
        }
        let tick = self.tick;
        let (world, sows) = (self.world, has_seed(self.world, self.entity));
        let mut shunned = std::mem::take(&mut self.states.harvest.shunned);
        shunned.retain(|(_, until)| *until > tick);
        let found = self.field_block(
            &goal.search,
            |state| is_ripe(state) || (sows && is_farmland(state)),
            |at, state| {
                let block = if is_ripe(state) {
                    at
                } else {
                    let above = at + IVec3::Y;
                    (world.block_at(above) == Some(*AIR)).then_some(above)?
                };
                let shuns = shunned.iter().any(|(known, _)| *known == block);
                (!shuns).then_some(block)
            },
        );
        self.states.harvest.shunned = shunned;
        self.states.harvest.block = None;
        self.states.harvest.walked = 0;
        let Some(block) = found else {
            self.states.harvest.next = Some(self.wait_up_to(goal.search.cooldown_ticks));
            return false;
        };
        if !self.reaches(&goal.search, block) {
            let rest = goal.search.cooldown_ticks;
            self.states.harvest.shun(block, tick, rest);
            return false;
        }
        self.states.harvest.block = Some(block);
        true
    }

    pub(super) fn harvest_can_continue(&self) -> bool {
        self.config::<HarvestFarmGoal>().is_some()
            && self.states.harvest.block.is_some()
            && self.states.harvest.walked < WALK_TICKS
    }

    pub(super) fn harvest_start(&mut self) {
        if let (Some(goal), Some(block)) =
            (self.config::<HarvestFarmGoal>(), self.states.harvest.block)
            && !self.at_field_block(&goal.search, block)
        {
            self.follow_staged(goal.base.speed_multiplier);
        }
    }

    pub(super) fn harvest_tick(&mut self) {
        let (Some(goal), Some(block)) =
            (self.config::<HarvestFarmGoal>(), self.states.harvest.block)
        else {
            return;
        };
        self.states.harvest.walked += 1;
        if self.walk_to_block(&goal.search, goal.base.speed_multiplier, block) {
            self.effects.farm = Some(FarmWork::Tend(block));
            self.states.harvest.block = None;
        }
    }

    pub(super) fn harvest_stop(&mut self) {
        self.nav.stop(self.movement);
        if let Some(goal) = self.config::<HarvestFarmGoal>() {
            self.states.harvest.next = Some(self.tick + goal.rest_ticks);
        }
        let rest = self
            .config::<HarvestFarmGoal>()
            .map_or(SHUN_TICKS, |goal| goal.search.cooldown_ticks);
        let state = &mut self.states.harvest;
        // The walk took too long: something is in the way.
        if let Some(block) = state.block.take()
            && state.walked >= WALK_TICKS
        {
            state.shun(block, self.tick, rest);
        }
    }

    // ----- behavior.fertilize_farm_block -----

    pub(super) fn fertilize_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<FertilizeFarmGoal>() else {
            return false;
        };
        let Some(next) = self.states.fertilize.next else {
            self.states.fertilize.next = Some(self.wait_up_to(goal.search.cooldown_ticks));
            return false;
        };
        if self.tick < next || !griefing(self.world) {
            return false;
        }
        self.states.fertilize.next = Some(self.wait_up_to(goal.search.cooldown_ticks));
        if goal.uses == 0 || !has_bone_meal(self.world, self.entity) {
            return false;
        }
        let found = self.field_block(&goal.search, is_growing, |at, state| {
            is_growing(state).then_some(at)
        });
        let block = found.filter(|&block| self.reaches(&goal.search, block));
        self.states.fertilize.block = block;
        self.states.fertilize.walked = 0;
        self.states.fertilize.used = 0;
        block.is_some()
    }

    pub(super) fn fertilize_can_continue(&self) -> bool {
        let state = &self.states.fertilize;
        self.config::<FertilizeFarmGoal>().is_some_and(|goal| {
            state.block.is_some() && state.walked < WALK_TICKS && state.used < goal.uses
        })
    }

    pub(super) fn fertilize_start(&mut self) {
        if let (Some(goal), Some(block)) = (
            self.config::<FertilizeFarmGoal>(),
            self.states.fertilize.block,
        ) && !self.at_field_block(&goal.search, block)
        {
            self.follow_staged(goal.base.speed_multiplier);
        }
    }

    pub(super) fn fertilize_tick(&mut self) {
        let (Some(goal), Some(block)) = (
            self.config::<FertilizeFarmGoal>(),
            self.states.fertilize.block,
        ) else {
            return;
        };
        self.states.fertilize.walked += 1;
        if self.walk_to_block(&goal.search, goal.base.speed_multiplier, block) {
            self.effects.farm = Some(FarmWork::Fertilize(block));
            self.states.fertilize.used += 1;
        }
    }

    pub(super) fn fertilize_stop(&mut self) {
        self.nav.stop(self.movement);
        self.states.fertilize.block = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_farmer_with_too_many_blocks_out_of_reach_rests() {
        let mut state = FarmState::default();
        for x in 0..MAX_SHUNNED as i32 {
            state.shun(IVec3::new(x, 64, 0), 100, 600);
            assert_eq!(state.next, Some(100 + TRY_NEXT_TICKS), "after {x}");
        }
        state.shun(IVec3::new(99, 64, 0), 100, 600);
        assert_eq!(state.next, Some(700));
        assert_eq!(state.shunned.len(), MAX_SHUNNED);
    }
}
