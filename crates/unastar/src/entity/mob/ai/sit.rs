//! `minecraft:behavior.random_look_around_and_sit`: with its chance a tick a
//! mob on the ground sits down, looks to a few random sides and stands up. One
//! that stands in water is up again at once.
//!
//! Sitting is the `SITTING` flag, which the client draws and the `is_sitting`
//! filter reads, and the events `minecraft:start_sitting` and
//! `minecraft:stop_sitting` where the definition has them: the camels change
//! their box and who may push them there, and nothing in the packs fires those
//! two. Any goal of a better priority that moves the mob (panic, food, a
//! rider that steers) makes it stand up, and so does a target.
//!
//! That this goal fires the two events, that a rider who does not steer keeps
//! no camel from it and that one in water does not stay down is as on BDS
//! 1.26.71 (docs/research/mounts-bds-1.26.71.md).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::goals::{Goal, GoalContext};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::{LookAroundAndSitGoal, SelfEvent};
use crate::entity::mob::constants::LOOK_IDLE_HEAD_TURN;
use crate::entity::mob::leash::Leashed;

const START: &str = "minecraft:start_sitting";
const STOP: &str = "minecraft:stop_sitting";

/// Runtime state of the sitting goal.
#[derive(Debug, Default)]
pub struct SitState {
    /// Sides left to look to, and ticks left for this one.
    looks: i32,
    ticks: i32,
    /// Where it looks.
    point: DVec3,
    /// It does not sit down before this tick; 0 until it first stood up.
    next: u64,
}

/// Whether `mob` sits, by its order (`mob::life::pets`) or by itself.
pub fn is_sitting(world: &World, mob: Entity) -> bool {
    world
        .get::<ActorFlags>(mob)
        .is_some_and(|flags| flags.get(actor_flags::SITTING).unwrap_or(false))
}

/// Whether `mob` sits by itself and is to be found sitting after a reload.
pub fn sits_over_reload(world: &World, mob: Entity) -> bool {
    is_sitting(world, mob) && resumes_sitting(world, mob)
}

/// Whether a `mob` saved sitting goes on sitting by itself.
pub fn resumes_sitting(world: &World, mob: Entity) -> bool {
    world
        .get::<LookAroundAndSitGoal>(mob)
        .is_some_and(|goal| goal.over_reload)
}

/// The goal of this module, if `entity` has it.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    out.extend(entity.get::<LookAroundAndSitGoal>().map(|goal| GoalSpec {
        id: Goal::LookAroundAndSit.id(),
        kind: GoalKind::Normal,
        priority: goal.priority,
        controls: goal.controls,
    }));
}

impl GoalContext<'_> {
    /// Whether the mob has nothing better to do than to sit.
    fn may_sit(&self, goal: &LookAroundAndSitGoal) -> bool {
        self.states.targets.target.is_none()
            && (goal.while_leashed || self.config::<Leashed>().is_none())
    }

    /// Whether the mob was saved sitting, and its goal has not run since. (The
    /// flag of one that stands up falls only after its goals ran.)
    fn sits_since_its_save(&self) -> bool {
        self.states.sit.next == 0
            && self.states.sit.looks == 0
            && is_sitting(self.world, self.entity)
    }

    /// After the goals had their turn: a mob saved sitting whose goal could not
    /// go on, or was not asked because a better one runs, stands up instead of
    /// walking about in the pose.
    pub(super) fn sit_or_stand_up(&mut self) {
        if self.config::<LookAroundAndSitGoal>().is_some() && self.sits_since_its_save() {
            self.sit_stop();
        }
    }

    pub(super) fn sit_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<LookAroundAndSitGoal>() else {
            return false;
        };
        if !self.may_sit(goal) {
            return false;
        }
        // One that was saved sitting goes on.
        (self.sits_since_its_save() && self.body.liquid.is_none())
            || (self.tick >= self.states.sit.next
                && self.body.on_ground
                && self.rng.r#gen::<f32>() < goal.probability)
    }

    pub(super) fn sit_can_continue(&self) -> bool {
        self.states.sit.looks > 0
            && self
                .config::<LookAroundAndSitGoal>()
                .is_some_and(|goal| self.may_sit(goal))
            && self.body.liquid.is_none()
    }

    pub(super) fn sit_start(&mut self) {
        let Some(goal) = self.config::<LookAroundAndSitGoal>() else {
            return;
        };
        self.nav.stop(self.movement);
        self.states.sit.looks = self.rng.gen_range(goal.looks.0..=goal.looks.1);
        self.look_elsewhere(goal);
        if !is_sitting(self.world, self.entity) {
            self.pose(true);
        }
    }

    pub(super) fn sit_tick(&mut self) {
        let Some(goal) = self.config::<LookAroundAndSitGoal>() else {
            return;
        };
        self.look
            .look_at(self.states.sit.point, LOOK_IDLE_HEAD_TURN);
        self.states.sit.ticks -= 1;
        if self.states.sit.ticks <= 0 {
            self.states.sit.looks -= 1;
            self.look_elsewhere(goal);
        }
    }

    pub(super) fn sit_stop(&mut self) {
        self.states.sit.looks = 0;
        let cooldown = self
            .config::<LookAroundAndSitGoal>()
            .map_or(0, |goal| goal.cooldown);
        self.states.sit.next = self.tick + cooldown;
        self.pose(false);
    }

    fn look_elsewhere(&mut self, goal: &LookAroundAndSitGoal) {
        let turn = self.rng.gen_range(goal.angles.0..=goal.angles.1);
        let yaw = f64::from(self.yaw + turn).to_radians();
        self.states.sit.point = self.eye() + DVec3::new(-yaw.sin(), 0.0, yaw.cos());
        self.states.sit.ticks = self.rng.gen_range(goal.look_ticks.0..=goal.look_ticks.1);
    }

    /// Sit down or stand up.
    fn pose(&mut self, sit: bool) {
        self.effects.flags.push((actor_flags::SITTING, sit));
        let event = if sit { START } else { STOP };
        if self.archetype.events.event(event).is_some() {
            self.effects.events.push(SelfEvent(event.into()));
        }
    }
}
