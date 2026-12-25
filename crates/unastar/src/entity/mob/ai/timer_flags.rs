//! `minecraft:behavior.timer_flag_1` to `_3`: a goal that only waits.
//!
//! The goal may start once its cooldown, drawn when the component arrives
//! and again whenever the goal stops, has run out. Starting raises the
//! goal's actor flag and fires `on_start`; it runs for a drawn duration, and
//! stopping, because the time is up, another goal took its controls or the
//! component went, lowers the flag and fires `on_end`.

use std::sync::Arc;

use jolyne::valentine::actor_flags;

use super::goals::GoalContext;
use crate::entity::mob::components::{TimerFlagConfig, TimerFlagGoal};

/// The actor flag of each goal.
const FLAGS: [u32; 3] = [
    actor_flags::TIMER_FLAG_1,
    actor_flags::TIMER_FLAG_2,
    actor_flags::TIMER_FLAG_3,
];

#[derive(Debug, Default)]
struct Slot {
    /// The authored goal the ticks below were drawn for.
    armed: Option<Arc<TimerFlagConfig>>,
    ready_tick: u64,
    end_tick: u64,
}

/// Runtime state of the three goals.
#[derive(Debug, Default)]
pub struct TimerFlagStates([Slot; 3]);

/// Each timer flag goal `entity` has.
pub(super) fn authored(
    entity: bevy_ecs::world::EntityRef<'_>,
) -> [Option<Arc<TimerFlagConfig>>; 3] {
    [
        entity
            .get::<TimerFlagGoal<0>>()
            .map(|goal| Arc::clone(&goal.0)),
        entity
            .get::<TimerFlagGoal<1>>()
            .map(|goal| Arc::clone(&goal.0)),
        entity
            .get::<TimerFlagGoal<2>>()
            .map(|goal| Arc::clone(&goal.0)),
    ]
}

impl GoalContext<'_> {
    fn timer_flag(&self, slot: usize) -> Option<Arc<TimerFlagConfig>> {
        let [first, second, third] = authored(self.world.entity(self.entity));
        [first, second, third].into_iter().nth(slot).flatten()
    }

    /// Whether the slot's ticks were drawn for `config`.
    fn armed_for(&self, slot: usize, config: &Arc<TimerFlagConfig>) -> bool {
        self.states.timer_flags.0[slot]
            .armed
            .as_ref()
            .is_some_and(|armed| Arc::ptr_eq(armed, config))
    }

    /// Forget goals the mob no longer has: one that comes back waits out its
    /// cooldown again.
    pub(super) fn forget_timer_flags(&mut self) {
        for slot in 0..FLAGS.len() {
            if self.timer_flag(slot).is_none() {
                self.states.timer_flags.0[slot].armed = None;
            }
        }
    }

    pub(super) fn timer_flag_can_start(&mut self, slot: usize) -> bool {
        let Some(config) = self.timer_flag(slot) else {
            return false;
        };
        if !self.armed_for(slot, &config) {
            let wait = config.cooldown.draw(self.rng);
            self.states.timer_flags.0[slot] = Slot {
                armed: Some(config),
                ready_tick: self.tick + wait,
                end_tick: 0,
            };
        }
        self.tick >= self.states.timer_flags.0[slot].ready_tick
    }

    pub(super) fn timer_flag_start(&mut self, slot: usize) {
        let Some(config) = self.timer_flag(slot) else {
            return;
        };
        self.states.timer_flags.0[slot].end_tick = self.tick + config.duration.draw(self.rng);
        self.effects.flags.push((FLAGS[slot], true));
        self.effects.events.extend(config.on_start.clone());
    }

    pub(super) fn timer_flag_can_continue(&self, slot: usize) -> bool {
        self.timer_flag(slot)
            .is_some_and(|config| self.armed_for(slot, &config))
            && self.tick < self.states.timer_flags.0[slot].end_tick
    }

    pub(super) fn timer_flag_stop(&mut self, slot: usize) {
        self.effects.flags.push((FLAGS[slot], false));
        let state = &mut self.states.timer_flags.0[slot];
        if let Some(config) = &state.armed {
            state.ready_tick = self.tick + config.cooldown.draw(self.rng);
            self.effects.events.extend(config.on_end.clone());
        }
    }
}
