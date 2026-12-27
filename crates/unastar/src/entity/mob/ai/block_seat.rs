//! `minecraft:behavior.ocelot_sit_on_block`: a tamed cat that was not told to
//! sit has this goal, and on BDS 1.26.71 it never does anything. 68 free cats
//! among chests, burning furnaces and feet of beds, in reach and with nothing
//! on top, sat down on none of them in over 400,000 cat ticks, and the 36 a
//! client watched never showed the `SITTING` flag
//! (`docs/research/animals-bds-1.26.71.md`).
//!
//! So the goal is parsed and never starts: a cat gets onto such a block only
//! where its stroll takes it.

use super::goals::GoalContext;
use crate::entity::goal_selector::GoalSpec;

/// What the goal keeps: nothing. The goal list still has a place for it.
#[derive(Debug, Default)]
pub struct BlockSeatState;

impl BlockSeatState {
    fn finds_a_seat(&self) -> bool {
        false
    }
}

/// The goal never starts, so it is not among those of `entity`.
pub(super) fn goal_specs(_entity: bevy_ecs::prelude::EntityRef<'_>, _out: &mut Vec<GoalSpec>) {}

impl GoalContext<'_> {
    pub(super) fn seat_can_start(&mut self) -> bool {
        self.states.block_seat.finds_a_seat()
    }

    pub(super) fn seat_start(&mut self) {}

    pub(super) fn seat_can_continue(&self) -> bool {
        false
    }

    pub(super) fn seat_tick(&mut self) {}

    pub(super) fn seat_stop(&mut self) {}
}
