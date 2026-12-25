//! `minecraft:behavior.make_love` and `minecraft:behavior.receive_love`: a
//! villager looks for a mate of its village, walks to it and stays with it
//! until their child is born (`village::love` has the rules).
//!
//! One tick in [`LOVE_CHANCE`] it looks for the nearest villager within 8
//! blocks (3 up or down) that is ready too. The mate stops and waits. Hearts
//! show now and then, and after 16 seconds together the child is born, which is the least
//! BDS 1.26.51 takes (`measured/technical/village_children.json`).
//!
//! Provisional: how often it looks and how far are Java
//! Edition's of the time both editions shared this behaviour; the components
//! name only their priority.

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;

use super::goals::GoalContext;
use super::nearby::MobView;
use crate::entity::mob::components::village_life::{MakeLoveGoal, ReceiveLoveGoal};
use crate::entity::mob::constants::{LOOK_AT_PLAYER_HEAD_TURN, MOB_EYE_HEIGHT_RATIO};
use crate::entity::mob::village::love::{
    COURT_TICKS, Courted, LoveWork, is_ready, village_with_room,
};
use crate::entity::mob::village::settlement::Member;

const LOVE_CHANCE: u32 = 500;
/// How far a villager looks for a mate.
const REACH: DVec3 = DVec3::new(8.0, 3.0, 8.0);
/// It stops this near its mate.
const NEAR: f64 = 1.5;
const SPEED: f32 = 0.5;
/// One tick in this many shows hearts.
const HEARTS_CHANCE: u32 = 35;
/// A mate farther away than this is not waited for.
const WAIT_DISTANCE: f64 = 16.0;

/// Runtime state of the make-love goal.
#[derive(Debug, Default)]
pub struct CourtState {
    mate: Option<Entity>,
    ticks: u64,
}

impl GoalContext<'_> {
    pub(super) fn court_can_start(&mut self) -> bool {
        if self.config::<MakeLoveGoal>().is_none() || !self.rng.gen_ratio(1, LOVE_CHANCE) {
            return false;
        }
        if village_with_room(self.world, self.entity).is_none()
            || !is_ready(self.world, self.entity, self.tick)
        {
            return false;
        }
        let home = self.config::<Member>();
        let feet = self.body.feet;
        let mate = self
            .nearby
            .mobs_in(self.aabb().inflate(REACH))
            .filter(|mob| {
                mob.entity != self.entity
                    && self.world.get::<Member>(mob.entity) == home
                    && is_ready(self.world, mob.entity, self.tick)
            })
            .min_by(|a, b| {
                a.feet
                    .distance_squared(feet)
                    .total_cmp(&b.feet.distance_squared(feet))
            })
            .map(|mob| mob.entity);
        self.states.court = CourtState { mate, ticks: 0 };
        mate.is_some()
    }

    pub(super) fn court_start(&mut self) {
        self.effects.love = self.states.court.mate.map(LoveWork::Court);
    }

    /// The mate that waits for this villager.
    fn courted_mate(&self) -> Option<MobView> {
        let mate = self.states.court.mate?;
        let waits = self
            .world
            .get::<Courted>(mate)
            .is_some_and(|courted| courted.by == self.entity && courted.until > self.tick);
        MobView::of(self.world, mate, self.tick).filter(|mob| waits && !mob.dead)
    }

    pub(super) fn court_can_continue(&self) -> bool {
        // The mate starts to wait after this goal's first tick.
        self.config::<MakeLoveGoal>().is_some()
            && self.states.court.ticks <= COURT_TICKS
            && (self.states.court.ticks == 0 || self.courted_mate().is_some())
    }

    pub(super) fn court_tick(&mut self) {
        self.states.court.ticks += 1;
        let Some(mate) = self.courted_mate() else {
            return;
        };
        self.look.look_at(eyes(&mate), LOOK_AT_PLAYER_HEAD_TURN);
        if mate.feet.distance(self.body.feet) > NEAR {
            if self.nav.is_done() {
                self.repath_toward(mate.feet, SPEED);
            }
        } else {
            self.nav.stop(self.movement);
        }
        if self.states.court.ticks >= COURT_TICKS {
            self.effects.love = Some(LoveWork::Birth(mate.entity));
            self.states.court.mate = None;
        } else if self.rng.gen_ratio(1, HEARTS_CHANCE) {
            self.effects.love = Some(LoveWork::Hearts(mate.entity));
        }
    }

    pub(super) fn court_stop(&mut self) {
        self.nav.stop(self.movement);
        // After a birth there is no mate to leave.
        if let Some(mate) = self.states.court.mate.take() {
            self.effects.love = Some(LoveWork::Part(mate));
        }
    }

    /// The villager that courts this one, while it is near.
    fn suitor(&self) -> Option<MobView> {
        self.config::<ReceiveLoveGoal>()?;
        let courted = self.config::<Courted>()?;
        if courted.until <= self.tick {
            return None;
        }
        MobView::of(self.world, courted.by, self.tick)
            .filter(|mob| !mob.dead && mob.feet.distance(self.body.feet) <= WAIT_DISTANCE)
    }

    pub(super) fn courted_can_start(&self) -> bool {
        self.suitor().is_some()
    }

    pub(super) fn courted_tick(&mut self) {
        self.nav.stop(self.movement);
        if let Some(suitor) = self.suitor() {
            self.look.look_at(eyes(&suitor), LOOK_AT_PLAYER_HEAD_TURN);
        }
    }
}

fn eyes(mob: &MobView) -> DVec3 {
    mob.feet + DVec3::Y * mob.height * MOB_EYE_HEIGHT_RATIO
}
