//! `minecraft:behavior.ocelotattack`: the cat's and the ocelot's hunt.
//!
//! While the mob has a target within `max_distance` it walks to it: sneaking
//! within `max_sneak_range`, sprinting within `max_sprint_range` (sprinting
//! wins), else at its walk speed, with the `SNEAKING` and `SPRINTING` actor
//! flags to match. It hits a target whose position is within `reach_multiplier`
//! times its own width, once per `cooldown_time`, and creeps rather than
//! sprints once it is that close.

use super::goals::GoalContext;
use super::targeting::Candidate;
use crate::entity::mob::components::AttackConfig;
use crate::entity::mob::components::ocelot::{Gait, OcelotAttackGoal};
use crate::entity::mob::constants::PET_REPATH_TICKS;

/// Runtime state of the goal.
#[derive(Debug, Default)]
pub struct OcelotAttackState {
    /// Ticks until the next hit may land.
    cooldown: u32,
    /// Ticks until the path to the target is searched again.
    repath: u32,
    gait: Gait,
}

impl GoalContext<'_> {
    fn prey(&self, goal: &OcelotAttackGoal) -> Option<Candidate> {
        Candidate::of(self.world, self.states.targets.target?)
            .filter(|prey| prey.pos.distance(self.body.feet) <= goal.max_distance)
    }

    pub(super) fn ocelot_attack_can_run(&self) -> bool {
        self.config::<AttackConfig>().is_some()
            && self
                .config::<OcelotAttackGoal>()
                .is_some_and(|goal| self.prey(goal).is_some())
    }

    pub(super) fn ocelot_attack_start(&mut self) {
        self.states.ocelot.repath = 0;
        self.set_gait(Gait::Walk);
    }

    fn set_gait(&mut self, gait: Gait) {
        self.states.ocelot.gait = gait;
        self.effects.gait = Some(gait);
    }

    pub(super) fn ocelot_attack_tick(&mut self) {
        let Some(goal) = self.config::<OcelotAttackGoal>() else {
            return;
        };
        let Some(prey) = self.prey(goal) else {
            return;
        };
        self.look.look_at(prey.eye, goal.head_turn);
        let distance = prey.pos.distance(self.body.feet);
        let reach = self.body.width * goal.reach_multiplier;
        let gait = goal.gait(distance, reach);
        if gait != self.states.ocelot.gait {
            self.set_gait(gait);
        }
        if self.states.ocelot.repath == 0 {
            self.states.ocelot.repath = PET_REPATH_TICKS;
            self.repath_toward(prey.feet(), goal.speed(gait));
        } else {
            self.states.ocelot.repath -= 1;
            self.nav.set_speed(goal.speed(gait));
        }
        self.states.ocelot.cooldown = self.states.ocelot.cooldown.saturating_sub(1);
        if distance <= reach && self.states.ocelot.cooldown == 0 {
            self.states.ocelot.cooldown = goal.cooldown_ticks;
            self.effects.attack = Some(prey.entity);
        }
    }

    pub(super) fn ocelot_attack_stop(&mut self) {
        self.nav.stop(self.movement);
        self.set_gait(Gait::Walk);
    }
}
