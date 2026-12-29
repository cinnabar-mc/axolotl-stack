//! `minecraft:behavior.random_search_and_dig`: the sniffer smells out a place
//! and digs up a seed.
//!
//! - Every tick it tries `find_valid_position_retries` random columns within
//!   `search_range_xz` blocks for a target block it did not dig in lately, and
//!   walks to the first (`SEARCHING`). It goes on until it has found one: on
//!   stone it searches for good.
//! - At the end of its path, on that block, it digs (`DIGGING`) ahead of itself
//!   for `digging_duration_range`. After `spawn_item_after_seconds` its table is
//!   rolled and the item lies `spawn_item_pos_offset` in front of it.
//! - Every step fires its event; `on_item_found` comes with `on_success` at the
//!   end, not with the item. The definition takes the goal away again. What
//!   stops a search early (a panic, food, water) fires both failures.
//! - The mob remembers the last [`DIG_MEMORY`] blocks it took an item from and
//!   does not choose them again. They are saved (`mob::life::wild_records`).
//!
//! Measured on BDS 1.26.71 (`docs/research/animals-bds-1.26.71.md`): 20 digs on
//! grass, four sniffers with two blocks of dirt in the stone around them, eight
//! that were stopped. Ours: the memory (the Minecraft Wiki), that the chosen
//! block and not the one ahead has to be a target, and that a column counts
//! where its ground is within `search_range_y`.

use std::collections::VecDeque;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::MobBrain;
use super::control::forward;
use super::goals::{Goal, GoalContext};
use super::land::LandWork;
use super::path::ground_below;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::dig::SearchAndDigGoal;
use crate::entity::mob::constants::{DIG_MEMORY, DIG_SEARCH_MOST_TICKS, GO_HOME_LEG};
use crate::entity::systems::BlockSource;

/// Where the mob is in its search.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    /// Walking to the block since the tick.
    Searching {
        block: IVec3,
        since: u64,
    },
    /// In this block; the ticks its item appears and it is done.
    Digging {
        block: IVec3,
        item_at: u64,
        until: u64,
    },
    /// It did not get there, or it was not worth digging.
    Failed,
    Dug,
}

/// Runtime state of the goal.
#[derive(Debug, Default)]
pub struct DigState {
    phase: Phase,
    /// The next tick a search may start; drawn when first asked.
    ready: Option<u64>,
    found_item: bool,
    /// Blocks an item came from, oldest first.
    memory: VecDeque<IVec3>,
}

impl DigState {
    fn remember(&mut self, block: IVec3) {
        if self.memory.len() == DIG_MEMORY {
            self.memory.pop_front();
        }
        self.memory.push_back(block);
    }
}

impl MobBrain {
    /// The blocks the mob remembers digging in, oldest first.
    pub fn dug_blocks(&self) -> impl Iterator<Item = IVec3> + '_ {
        self.states.dig.memory.iter().copied()
    }

    /// The block it walks to in order to dig there (tests).
    #[cfg(test)]
    pub fn seeks_to_dig(&self) -> Option<IVec3> {
        match self.states.dig.phase {
            Phase::Searching { block, .. } => Some(block),
            _ => None,
        }
    }

    /// Restore [`Self::dug_blocks`]; only the last ones are kept.
    pub fn remember_dug(&mut self, blocks: impl IntoIterator<Item = IVec3>) {
        for block in blocks {
            self.states.dig.remember(block);
        }
    }
}

pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    if let Some(goal) = entity.get::<SearchAndDigGoal>() {
        out.push(GoalSpec {
            id: Goal::SearchAndDig.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
}

/// The middle of the top of `block`.
fn top_of(block: IVec3) -> DVec3 {
    block.as_dvec3() + DVec3::new(0.5, 1.0, 0.5)
}

impl GoalContext<'_> {
    /// Whether the mob may dig in `block`.
    fn worth_digging(&self, goal: &SearchAndDigGoal, block: IVec3) -> bool {
        !self.states.dig.memory.contains(&block)
            && self
                .world
                .block_at(block)
                .is_some_and(|state| goal.digs(state))
    }

    /// Whether the mob is close enough to `block` to dig in it.
    fn reaches_dig(&self, goal: &SearchAndDigGoal, block: IVec3) -> bool {
        top_of(block).distance(self.body.feet) <= goal.goal_radius
    }

    /// Whether the mob is free to search and dig at all.
    fn may_dig(&self) -> bool {
        !self.baby
            && self.body.on_ground
            && self.body.liquid.is_none()
            && crate::entity::riding::mount_of(self.world, self.entity).is_none()
    }

    /// A random column in reach, if its ground is worth digging in.
    fn dig_place(&mut self, goal: &SearchAndDigGoal) -> Option<IVec3> {
        let (xz, y) = (goal.range_xz, f64::from(goal.range_y));
        let feet = self.body.feet;
        let column = feet
            + DVec3::new(
                f64::from(self.rng.gen_range(-xz..=xz)),
                0.0,
                f64::from(self.rng.gen_range(-xz..=xz)),
            );
        let boxes = &mut self.states.boxes;
        let ground = [y, 0.0].into_iter().find_map(|above| {
            ground_below(self.world, self.physics, column + DVec3::Y * above, boxes)
                .filter(|ground| (ground.y - feet.y).abs() <= y)
        })?;
        let block = (ground - DVec3::Y * 0.1).floor().as_ivec3();
        self.worth_digging(goal, block).then_some(block)
    }

    /// The way to `block`, or to a place on the way there: a path search does
    /// not reach as far as the sniffer looks.
    fn path_to_dig(&mut self, block: IVec3) -> bool {
        let place = top_of(block);
        let way = place - self.body.feet;
        let far = way.with_y(0.0).length() / GO_HOME_LEG;
        self.path_toward(if far > 1.0 {
            self.body.feet + way / far
        } else {
            place
        })
    }

    pub(super) fn search_dig_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<SearchAndDigGoal>() else {
            return false;
        };
        let Some(ready) = self.states.dig.ready else {
            self.states.dig.ready = Some(self.tick + goal.cooldown.draw(self.rng));
            return false;
        };
        if self.tick < ready || !self.may_dig() {
            return false;
        }
        let Some(block) = (0..goal.retries).find_map(|_| self.dig_place(goal)) else {
            return false;
        };
        if !self.path_to_dig(block) {
            return false;
        }
        self.states.dig.phase = Phase::Searching {
            block,
            since: self.tick,
        };
        true
    }

    pub(super) fn search_dig_start(&mut self) {
        let Some(goal) = self.config::<SearchAndDigGoal>() else {
            return;
        };
        self.follow_staged(goal.speed_multiplier);
        self.effects.flags.push((actor_flags::SEARCHING, true));
        self.effects
            .events
            .extend(goal.events.searching_start.clone());
    }

    pub(super) fn search_dig_can_continue(&self) -> bool {
        self.config::<SearchAndDigGoal>().is_some()
            && self.body.liquid.is_none()
            && match self.states.dig.phase {
                Phase::Idle | Phase::Failed | Phase::Dug => false,
                Phase::Searching { since, .. } => self.tick - since < DIG_SEARCH_MOST_TICKS,
                Phase::Digging { .. } => self.may_dig(),
            }
    }

    pub(super) fn search_dig_tick(&mut self) {
        let Some(goal) = self.config::<SearchAndDigGoal>() else {
            return;
        };
        match self.states.dig.phase {
            Phase::Searching { block, .. } => {
                if !self.nav.is_done() {
                    return;
                }
                if self.reaches_dig(goal, block) || !self.path_to_dig(block) {
                    self.begin_digging(goal, block);
                } else {
                    self.follow_staged(goal.speed_multiplier);
                }
            }
            Phase::Digging {
                block,
                item_at,
                until,
            } => {
                if self.tick >= item_at && !self.states.dig.found_item {
                    self.states.dig.found_item = true;
                    self.states.dig.remember(block);
                    self.effects.land.push(LandWork::Drop {
                        table: goal.table.clone(),
                        at: self.body.feet + forward(self.yaw) * goal.item_offset,
                    });
                }
                if self.tick >= until {
                    self.effects.events.extend(goal.events.item_found.clone());
                    self.states.dig.phase = Phase::Dug;
                }
            }
            Phase::Idle | Phase::Failed | Phase::Dug => {}
        }
    }

    /// The mob stopped: dig in `block`, if it got there and the block is still
    /// worth it.
    fn begin_digging(&mut self, goal: &SearchAndDigGoal, block: IVec3) {
        self.nav.stop(self.movement);
        if !self.reaches_dig(goal, block) || !self.may_dig() || !self.worth_digging(goal, block) {
            self.states.dig.phase = Phase::Failed;
            return;
        }
        self.states.dig.found_item = false;
        self.states.dig.phase = Phase::Digging {
            block,
            item_at: self.tick + goal.item_after_ticks,
            until: self.tick + goal.digging.draw(self.rng),
        };
        self.effects.flags.push((actor_flags::SEARCHING, false));
        self.effects.flags.push((actor_flags::DIGGING, true));
        self.effects
            .events
            .extend(goal.events.digging_start.clone());
    }

    pub(super) fn search_dig_stop(&mut self) {
        self.nav.stop(self.movement);
        self.effects.flags.push((actor_flags::SEARCHING, false));
        self.effects.flags.push((actor_flags::DIGGING, false));
        let phase = std::mem::take(&mut self.states.dig.phase);
        self.states.dig.ready = None;
        let Some(goal) = self.config::<SearchAndDigGoal>() else {
            return;
        };
        let events = &goal.events;
        let fired = match phase {
            Phase::Idle => return,
            Phase::Searching { .. } | Phase::Failed => {
                [events.fail_searching.clone(), events.fail_digging.clone()]
            }
            Phase::Digging { .. } => [None, events.fail_digging.clone()],
            Phase::Dug => [None, events.success.clone()],
        };
        self.effects.events.extend(fired.into_iter().flatten());
    }
}
