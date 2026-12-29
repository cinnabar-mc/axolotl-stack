//! `minecraft:behavior.knockback_roar`: a ravager that was stunned stands and
//! roars; half way through the blow goes out (`mob::combat::roar`), and at the
//! end `on_roar_end` makes it fight again. Clients see the `ROARING` flag.
//!
//! Provisional: the sound goes out with the flag. BDS plays it 0 to 2 ticks after
//! the flag (`unastar-data/data/measured/technical/ravager.json`).

use std::sync::Arc;

use jolyne::valentine::actor_flags;

use super::goals::GoalContext;
use crate::entity::mob::components::ravager::KnockbackRoarGoal;

const ROAR: &str = "roar";

/// Runtime state of the roar.
#[derive(Debug, Default)]
pub struct RoarState {
    began: u64,
    blown: bool,
    /// The next tick it may roar.
    next: u64,
}

impl GoalContext<'_> {
    pub(super) fn knockback_roar_can_start(&self) -> bool {
        self.config::<KnockbackRoarGoal>().is_some() && self.tick >= self.states.roar.next
    }

    pub(super) fn knockback_roar_can_continue(&self) -> bool {
        self.config::<KnockbackRoarGoal>()
            .is_some_and(|goal| self.tick < self.states.roar.began + goal.duration_ticks)
    }

    pub(super) fn knockback_roar_start(&mut self) {
        self.nav.stop(self.movement);
        self.states.roar.began = self.tick;
        self.states.roar.blown = false;
        self.effects.flags.push((actor_flags::ROARING, true));
        self.effects.sounds.push(Arc::from(ROAR));
    }

    pub(super) fn knockback_roar_tick(&mut self) {
        let due = self
            .config::<KnockbackRoarGoal>()
            .is_some_and(|goal| self.tick >= self.states.roar.began + goal.blow_ticks);
        if due && !self.states.roar.blown {
            self.states.roar.blown = true;
            self.effects.roars = true;
        }
    }

    pub(super) fn knockback_roar_stop(&mut self) {
        self.effects.flags.push((actor_flags::ROARING, false));
        if let Some(goal) = self.config::<KnockbackRoarGoal>() {
            let state = &mut self.states.roar;
            state.next = self.tick + goal.cooldown_ticks;
            if self.tick >= state.began + goal.duration_ticks {
                self.effects.events.extend(goal.on_end.clone());
            }
        }
    }
}
