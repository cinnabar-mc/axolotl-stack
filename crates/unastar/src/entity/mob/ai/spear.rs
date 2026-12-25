//! `minecraft:behavior.use_kinetic_weapon`: a mob with a spear in its hand charges
//! its target, again and again.
//!
//! In the words of the component's published form: within `approach_distance` the
//! mob raises the spear and runs on; once the target is nearer than the middle of
//! the spear's reach it goes back by `reposition_distance` and charges again; when
//! all the times of the item are over it lowers the spear, goes back by
//! `cooldown_distance` and comes again after `cooldown_time`. The hits are the
//! player's too (`mob::combat::spear`).
//!
//! Provisional: the way back is a random place away from the target, as for a mob
//! that flees, and one it cannot reach in [`RETREAT_TICKS`] ticks is given up.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::goals::GoalContext;
use super::targeting::Candidate;
use crate::ecs::resources::TickCounter;
use crate::entity::mob::combat::spear::{Charging, charge_ticks, kinetic};
use crate::entity::mob::components::UseKineticWeaponGoal;
use crate::entity::mob::constants::LOOK_AT_PLAYER_HEAD_TURN;
use crate::entity::mob::gear::mainhand;
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::state::Dead;

/// Ticks between two searches of a path to the target.
const REPATH_TICKS: u64 = 5;
/// The longest a mob is on its way back.
const RETREAT_TICKS: u64 = 60;
/// Blocks up and down the way back may lead.
const RETREAT_HEIGHT: i32 = 7;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Phase {
    #[default]
    Approach,
    /// Running at the target with the spear up.
    Charge,
    /// Going back until this tick at the latest, or this far from the target;
    /// `rests` until then with the spear down.
    Retreat {
        until: u64,
        distance: f64,
        rests: Option<u64>,
    },
}

/// Runtime state of the goal.
#[derive(Debug, Default)]
pub struct SpearState {
    phase: Phase,
    /// The tick the raised spear does nothing any more.
    spent_at: Option<u64>,
    next_path: u64,
}

/// What the goal does with the spear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpearWork {
    Raise,
    Lower,
}

impl GoalContext<'_> {
    fn spear_target(&self) -> Option<Candidate> {
        Candidate::of(self.world, self.states.targets.target?)
    }

    /// Ticks the spear in the mob's hand is held up, and the middle of its reach.
    fn spear(&self, goal: &UseKineticWeaponGoal) -> Option<(u64, f64)> {
        let weapon = kinetic(mainhand(self.world, self.entity)?)?;
        let middle = f64::from(weapon.reach.min + weapon.reach.max) / 2.0;
        Some((charge_ticks(weapon), middle * goal.reach_multiplier))
    }

    pub(super) fn spear_can_start(&self) -> bool {
        let (Some(goal), Some(target)) =
            (self.config::<UseKineticWeaponGoal>(), self.spear_target())
        else {
            return false;
        };
        self.spear(goal).is_some() && (goal.track_target || self.sees(&target))
    }

    pub(super) fn spear_can_continue(&self) -> bool {
        self.config::<UseKineticWeaponGoal>()
            .is_some_and(|goal| self.spear(goal).is_some())
            && self.spear_target().is_some()
    }

    pub(super) fn spear_start(&mut self) {
        self.states.spear = SpearState::default();
    }

    pub(super) fn spear_stop(&mut self) {
        self.nav.stop(self.movement);
        if self.states.spear.spent_at.take().is_some() {
            self.effects.spear = Some(SpearWork::Lower);
        }
        self.states.spear.phase = Phase::Approach;
    }

    pub(super) fn spear_tick(&mut self) {
        let (Some(&goal), Some(target)) =
            (self.config::<UseKineticWeaponGoal>(), self.spear_target())
        else {
            return;
        };
        let Some((held_up, middle)) = self.spear(&goal) else {
            return;
        };
        self.look.look_at(target.eye, LOOK_AT_PLAYER_HEAD_TURN);
        let distance = self.body.feet.distance(target.feet());
        let spent = self
            .states
            .spear
            .spent_at
            .is_some_and(|spent| self.tick >= spent);
        self.states.spear.phase = match self.states.spear.phase {
            _ if spent => {
                self.states.spear.spent_at = None;
                self.effects.spear = Some(SpearWork::Lower);
                let rests = Some(self.tick + goal.cooldown);
                self.fall_back(target.feet(), middle, goal.rest, goal.rest_speed, rests)
            }
            Phase::Approach | Phase::Charge => {
                let mut phase = self.states.spear.phase;
                if phase == Phase::Approach && distance <= goal.approach_distance {
                    phase = Phase::Charge;
                    if self.states.spear.spent_at.is_none() {
                        self.states.spear.spent_at = Some(self.tick + held_up);
                        self.effects.spear = Some(SpearWork::Raise);
                    }
                }
                if phase == Phase::Charge && distance < middle {
                    let (range, speed) = (goal.reposition, goal.reposition_speed);
                    self.fall_back(target.feet(), middle, range, speed, None)
                } else {
                    self.run_at(target.feet(), goal.speed);
                    phase
                }
            }
            phase @ Phase::Retreat {
                until,
                distance: enough,
                rests,
            } => {
                let there = distance >= enough || self.nav.is_done() || self.tick >= until;
                let rested = rests.is_none_or(|rests| self.tick >= rests);
                if there && rested {
                    self.states.spear.next_path = 0;
                    Phase::Approach
                } else {
                    phase
                }
            }
        };
    }

    fn run_at(&mut self, point: DVec3, speed: f32) {
        if self.tick < self.states.spear.next_path && !self.nav.is_done() {
            return;
        }
        self.states.spear.next_path = self.tick + REPATH_TICKS;
        if self.chase_path_toward(point) {
            self.follow_staged(speed);
        }
    }

    /// Go back from `from`, by a distance in `range` beyond `middle`.
    fn fall_back(
        &mut self,
        from: DVec3,
        middle: f64,
        (least, most): (f64, f64),
        speed: f32,
        rests: Option<u64>,
    ) -> Phase {
        let distance = middle + self.rng.gen_range(least..=most);
        self.nav.stop(self.movement);
        if self
            .prepare_random_path(distance.ceil() as i32, RETREAT_HEIGHT, Some(from))
            .is_some()
        {
            self.follow_staged(speed);
        }
        Phase::Retreat {
            until: self.tick + RETREAT_TICKS,
            distance,
            rests,
        }
    }
}

/// Raise or lower `mob`'s spear, after the AI tick that asked for it.
pub(super) fn finish(world: &mut World, mob: Entity, work: SpearWork) {
    let up = work == SpearWork::Raise && world.get::<Dead>(mob).is_none();
    let now = world.resource::<TickCounter>().current;
    let sound = mainhand(world, mob)
        .and_then(|held| held.item()?.components().use_modifiers.as_ref())
        .and_then(|modifiers| modifiers.start_sound.clone());
    let mut entity = world.entity_mut(mob);
    if up {
        entity.insert(Charging::new(now));
    } else {
        entity.remove::<Charging>();
    }
    super::set_flag(&mut entity, actor_flags::USINGITEM, up);
    if let (true, Some(sound), Some(centre)) = (up, sound, body_centre(world, mob)) {
        play_level_sound(world, Some(mob), centre, &sound, -1);
    }
}
