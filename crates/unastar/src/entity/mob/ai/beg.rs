//! `minecraft:behavior.beg`: look at a player who holds food, head tilted.
//!
//! The goal starts when a player within `look_distance` holds one of its
//! items and runs for a random `look_time` while that player stays near and
//! keeps holding one. Meanwhile the `INTERESTED` actor flag is set, which
//! makes the client tilt the wolf's head.

use bevy_ecs::prelude::Entity;
use rand::Rng;

use super::goals::GoalContext;
use super::nearby::PlayerView;
use crate::entity::mob::components::BegGoal;
use crate::entity::mob::constants::PET_HEAD_TURN;
use crate::entity::mob::events::held_item;

/// Runtime state of the beg goal.
#[derive(Debug, Default)]
pub struct BegState {
    player: Option<Entity>,
    ticks: i32,
}

impl GoalContext<'_> {
    fn tempts_begging(&self, goal: &BegGoal, player: Entity) -> bool {
        held_item(self.world, player).is_some_and(|stack| {
            goal.items
                .iter()
                .any(|item| item.matches(stack.item_id(), stack.damage))
        })
    }

    pub(super) fn beg_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<BegGoal>() else {
            return false;
        };
        let feet = self.body.feet;
        self.states.beg.player = self
            .nearby
            .players_within(feet, goal.look_distance)
            .filter(|player| self.tempts_begging(goal, player.entity))
            .min_by(|a, b| {
                a.feet
                    .distance_squared(feet)
                    .total_cmp(&b.feet.distance_squared(feet))
            })
            .map(|player| player.entity);
        self.states.beg.player.is_some()
    }

    fn begged_player(&self) -> Option<PlayerView> {
        PlayerView::of(self.world, self.states.beg.player?)
    }

    pub(super) fn beg_can_continue(&self) -> bool {
        let (Some(goal), Some(player)) = (self.config::<BegGoal>(), self.begged_player()) else {
            return false;
        };
        self.states.beg.ticks > 0
            && player.feet.distance(self.body.feet) <= goal.look_distance
            && self.tempts_begging(goal, player.entity)
    }

    pub(super) fn beg_start(&mut self) {
        let (min, max) = self.config::<BegGoal>().map_or((0, 0), |g| g.look_ticks);
        self.states.beg.ticks = if max > min {
            self.rng.gen_range(min..=max)
        } else {
            min
        };
        self.effects.interested = Some(true);
    }

    pub(super) fn beg_tick(&mut self) {
        if let Some(player) = self.begged_player() {
            self.look.look_at(player.eye, PET_HEAD_TURN);
        }
        self.states.beg.ticks -= 1;
    }

    pub(super) fn beg_stop(&mut self) {
        self.states.beg.player = None;
        self.effects.interested = Some(false);
    }
}
