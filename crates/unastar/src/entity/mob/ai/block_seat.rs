//! `minecraft:behavior.ocelot_sit_on_block`: a tamed cat that was not told to
//! sit looks for a chest nobody looks into, the foot of a bed or a burning
//! furnace with nothing on top, jumps onto it and sits there (the `SITTING`
//! flag) until it is tired of it, the block is gone, or its owner has it sit.
//!
//! Provisional: the component gives a speed and nothing else. The blocks, how
//! far the cat looks, how often and how long it sits are those of Java
//! Edition's cat. A player can open the chest under it, and then it gets up.

use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::goals::{Goal, GoalContext};
use crate::entity::goal_selector::{GoalControls, GoalKind, GoalSpec};
use crate::entity::mob::components::block_seat::SitOnBlockGoal;
use crate::entity::mob::life::pets::{self, Sitting};
use crate::entity::systems::BlockSource;
use crate::registry::collision::Aabb;
use crate::server::game::containers::golem as chests;
use crate::world::chunk::blocks;

/// How far it looks for a seat: across, and up or down.
const REACH: i32 = 8;
const HEIGHT: i32 = 1;
/// Ticks between two searches, drawn from this range.
const SEARCH_TICKS: std::ops::RangeInclusive<u64> = 200..=400;
/// Ticks it tries to get onto a seat it found.
const WALK_TICKS: u64 = 1200;
/// Ticks it stays on it.
const SIT_TICKS: std::ops::RangeInclusive<u64> = 1200..=2400;
/// Ticks between two paths to the seat.
const REPATH_TICKS: u64 = 40;
/// The heights over the block's bottom its feet may be at on it (a bed's top
/// and a full block's).
const TOP: std::ops::RangeInclusive<f64> = 0.4..=1.05;

/// Runtime state of the goal.
#[derive(Debug, Default)]
pub struct BlockSeatState {
    /// The next tick it looks for a seat; drawn when first asked.
    search_at: Option<u64>,
    seat: Option<IVec3>,
    /// The tick it gives up getting there, or gets up again.
    until: u64,
    repath_at: u64,
    sits: bool,
}

/// The goal of this module, if `entity` has it.
pub(super) fn goal_specs(entity: bevy_ecs::prelude::EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    out.extend(entity.get::<SitOnBlockGoal>().map(|goal| GoalSpec {
        id: Goal::SitOnBlock.id(),
        kind: GoalKind::Normal,
        priority: goal.priority,
        controls: GoalControls::MOVE | GoalControls::JUMP,
    }));
}

impl GoalContext<'_> {
    /// Whether the mob is a pet its owner has not told to sit.
    fn free_pet(&self) -> bool {
        pets::is_tamed(self.world, self.entity) && self.config::<Sitting>().is_none()
    }

    fn is_seat(&self, goal: &SitOnBlockGoal, pos: IVec3) -> bool {
        self.world
            .block_at(pos)
            .is_some_and(|state| goal.seats(state))
            && self.world.block_at(pos + IVec3::Y) == Some(*blocks::AIR)
            && !chests::looked_into(self.world, pos)
    }

    /// Whether another mob is on the block at `pos`.
    fn taken(&self, pos: IVec3) -> bool {
        let low = pos.as_dvec3();
        let top = Aabb::new(
            low + DVec3::new(0.1, *TOP.start(), 0.1),
            low + DVec3::new(0.9, 1.5, 0.9),
        );
        let mut mobs = self.nearby.mobs_in(top);
        mobs.any(|mob| mob.entity != self.entity && !mob.dead)
    }

    /// The nearest free seat in reach: at most 867 blocks are read.
    fn nearest_seat(&self, goal: &SitOnBlockGoal) -> Option<IVec3> {
        let origin = self.body.feet.floor().as_ivec3();
        (-HEIGHT..=HEIGHT)
            .flat_map(|y| {
                (-REACH..=REACH)
                    .flat_map(move |x| (-REACH..=REACH).map(move |z| IVec3::new(x, y, z)))
            })
            .filter(|offset| self.is_seat(goal, origin + *offset))
            .filter(|offset| !self.taken(origin + *offset))
            .min_by_key(|offset| offset.length_squared())
            .map(|offset| origin + offset)
    }

    fn on_seat(&self, seat: IVec3) -> bool {
        let feet = self.body.feet;
        let (x, z) = (feet.x.floor() as i32, feet.z.floor() as i32);
        self.body.on_ground
            && (x, z) == (seat.x, seat.z)
            && TOP.contains(&(feet.y - f64::from(seat.y)))
    }

    fn path_onto(&mut self, seat: IVec3) -> bool {
        self.path_toward(seat.as_dvec3() + DVec3::new(0.5, 1.0, 0.5))
    }

    pub(super) fn seat_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<SitOnBlockGoal>() else {
            return false;
        };
        if !self.free_pet() {
            return false;
        }
        let due = self.states.block_seat.search_at;
        if due.is_none_or(|due| self.tick >= due) {
            self.states.block_seat.search_at = Some(self.tick + self.rng.gen_range(SEARCH_TICKS));
        }
        if due.is_none_or(|due| self.tick < due) {
            return false;
        }
        let Some(seat) = self.nearest_seat(goal) else {
            return false;
        };
        self.states.staging.clear();
        if !self.on_seat(seat) && !self.path_onto(seat) {
            return false;
        }
        self.states.block_seat.seat = Some(seat);
        true
    }

    pub(super) fn seat_start(&mut self) {
        let speed = self
            .config::<SitOnBlockGoal>()
            .map_or(1.0, |goal| goal.speed_multiplier);
        self.follow_staged(speed);
        let state = &mut self.states.block_seat;
        state.until = self.tick + WALK_TICKS;
        state.repath_at = self.tick + REPATH_TICKS;
        state.sits = false;
    }

    pub(super) fn seat_can_continue(&self) -> bool {
        let state = &self.states.block_seat;
        self.tick < state.until
            && self.free_pet()
            && self
                .config::<SitOnBlockGoal>()
                .zip(state.seat)
                .is_some_and(|(goal, seat)| {
                    self.is_seat(goal, seat) && (state.sits || !self.taken(seat))
                })
    }

    pub(super) fn seat_tick(&mut self) {
        let (Some(goal), Some(seat)) =
            (self.config::<SitOnBlockGoal>(), self.states.block_seat.seat)
        else {
            return;
        };
        let there = self.on_seat(seat);
        if there && !self.states.block_seat.sits && self.nav.is_done() {
            self.nav.stop(self.movement);
            self.states.block_seat.until = self.tick + self.rng.gen_range(SIT_TICKS);
            self.pose_on_seat(true);
        } else if !there {
            if self.states.block_seat.sits {
                // Something pushed it off.
                self.states.block_seat.until = self.tick + WALK_TICKS;
                self.pose_on_seat(false);
            }
            if self.nav.is_done() && self.tick >= self.states.block_seat.repath_at {
                self.states.block_seat.repath_at = self.tick + REPATH_TICKS;
                if self.path_onto(seat) {
                    self.follow_staged(goal.speed_multiplier);
                }
            }
        }
    }

    pub(super) fn seat_stop(&mut self) {
        self.nav.stop(self.movement);
        self.states.block_seat.seat = None;
        if self.states.block_seat.sits {
            self.pose_on_seat(false);
        }
    }

    /// Sit down or get up; one its owner has sit keeps the pose.
    fn pose_on_seat(&mut self, sits: bool) {
        self.states.block_seat.sits = sits;
        let shown = sits || self.config::<Sitting>().is_some();
        self.effects.flags.push((actor_flags::SITTING, shown));
    }
}
