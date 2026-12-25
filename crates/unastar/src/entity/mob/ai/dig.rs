//! `minecraft:behavior.random_search_and_dig`: the sniffer smells out a place
//! and digs up a seed.
//!
//! - It tries `find_valid_position_retries` random places in its search volume
//!   for a target block it did not dig in lately and that a path leads to, one a
//!   tick: no tick searches more than one path.
//! - It walks there (`SEARCHING`) until the top of that block is within
//!   `goal_radius` of its feet, then digs (`DIGGING`) in it for
//!   `digging_duration_range`, looking at it. After `spawn_item_after_seconds`
//!   its table is rolled and the item lies in front of it.
//! - Every step fires its event; the definition takes the goal away again when
//!   the search ends, well or not. What stops the goal early (a panic, food, a
//!   mate, water) ends it as a failure.
//! - The mob remembers the last [`DIG_MEMORY`] blocks it took an item from and
//!   does not choose them again. They are saved (`mob::life::wild_records`).
//!
//! The definition's comments and the Minecraft Wiki describe the search. Ours:
//! the volume is `search_range_xz` wide, half on each side ("width and
//! length"), and reaches `search_range_y` up and down; it digs the block it
//! chose, which lies in front of it when it stops, so it chooses none that is
//! within `goal_radius` already. `target_dig_position_offset`, how far ahead of
//! its feet it digs, is not read: 2.25 blocks ahead is that same block for a
//! sniffer that walked straight up to it. BDS was not asked.

use std::collections::VecDeque;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::MobBrain;
use super::control::forward;
use super::goals::{Goal, GoalContext};
use super::land::LandWork;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::dig::SearchAndDigGoal;
use crate::entity::mob::constants::{DIG_MEMORY, DIG_SEARCH_MOST_TICKS, LOOK_AT_PLAYER_HEAD_TURN};
use crate::entity::mob::leash::Leashed;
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
    /// Nothing was found, or it was not worth digging.
    Failed,
    Dug,
}

/// Runtime state of the goal.
#[derive(Debug, Default)]
pub struct DigState {
    phase: Phase,
    /// The next tick a search may start; drawn when first asked.
    ready: Option<u64>,
    /// Places tried since the last search.
    tries: i32,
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
            && self.config::<Leashed>().is_none()
            && crate::entity::riding::mount_of(self.world, self.entity).is_none()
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
        if self.states.dig.tries >= goal.retries {
            self.states.dig.tries = 0;
            self.states.dig.ready = None;
            self.effects
                .events
                .extend(goal.events.fail_searching.clone());
            return false;
        }
        self.states.dig.tries += 1;
        let side = goal.range_xz / 2;
        let place = self.body.feet
            + DVec3::new(
                f64::from(self.rng.gen_range(-side..=side)),
                f64::from(self.rng.gen_range(-goal.range_y..=goal.range_y)),
                f64::from(self.rng.gen_range(-side..=side)),
            );
        if !self.path_toward(place) {
            return false;
        }
        // The path leads to the ground under the place.
        let Some(ground) = self.states.staging.goal() else {
            return false;
        };
        let block = (ground - DVec3::Y * 0.1).floor().as_ivec3();
        if self.reaches_dig(goal, block) || !self.worth_digging(goal, block) {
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
        self.states.dig.tries = 0;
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
                if self.reaches_dig(goal, block) || self.nav.is_done() {
                    self.begin_digging(goal, block);
                }
            }
            Phase::Digging {
                block,
                item_at,
                until,
            } => {
                self.look.look_at(top_of(block), LOOK_AT_PLAYER_HEAD_TURN);
                if self.tick >= item_at && !self.states.dig.found_item {
                    self.states.dig.found_item = true;
                    self.states.dig.remember(block);
                    self.effects.land.push(LandWork::Drop {
                        table: goal.table.clone(),
                        at: self.body.feet + forward(self.yaw) * goal.item_offset,
                    });
                    self.effects.events.extend(goal.events.item_found.clone());
                }
                if self.tick >= until {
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
        let event = match phase {
            Phase::Idle => return,
            Phase::Searching { .. } | Phase::Failed => &goal.events.fail_searching,
            Phase::Digging { .. } => &goal.events.fail_digging,
            Phase::Dug => &goal.events.success,
        };
        self.effects.events.extend(event.clone());
    }
}
