//! `minecraft:behavior.defend_village_target`: the iron golem a village made
//! turns on players the village thinks badly of (`village::standing`), while
//! somebody has hurt one of its villagers a moment ago.
//!
//! Each such tick with such a player about it does so with the goal's
//! `attack_chance`, whatever its filters say, as the published component
//! describes. Measured on BDS 1.26.71 (`testdata/bds-1.26.71-golems.json`,
//! `standing`): it lets the worst players be while nobody was hurt for 300
//! ticks, and whoever hurts a villager before its eyes if the village thinks
//! better of them; whose blow it was does not matter.

use super::goals::GoalContext;
use super::targeting::{Candidate, TargetSource, untargetable_player};
use crate::entity::mob::components::village_life::DefendVillageGoal;
use crate::entity::mob::village::settlement::{Member, Villages};
use crate::entity::mob::village::standing::{HOSTILE, Who};
use rand::Rng;

impl GoalContext<'_> {
    pub(super) fn defend_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<DefendVillageGoal>() else {
            return false;
        };
        let world = self.world;
        let village = self
            .config::<Member>()
            .and_then(|member| world.get_resource::<Villages>()?.get(member.village));
        let Some(village) = village else {
            return false;
        };
        let alarmed = village
            .aggressors
            .iter()
            .any(|aggressor| aggressor.until > self.tick);
        if !alarmed || !village.standings.any_hostile() || self.rng.r#gen::<f32>() >= goal.chance {
            return false;
        }
        let feet = self.body.feet;
        let range = self.follow_range();
        let enemy = self
            .nearby
            .players_within(feet, range)
            .filter(|player| {
                Who::of(world, player.entity)
                    .is_some_and(|who| village.standings.of(who) <= HOSTILE)
                    && !untargetable_player(world, player.entity)
            })
            .filter_map(|player| Candidate::of(world, player.entity))
            .min_by(|a, b| {
                a.feet()
                    .distance_squared(feet)
                    .total_cmp(&b.feet().distance_squared(feet))
            });
        let Some(enemy) = enemy else {
            return false;
        };
        self.stage_target(enemy.entity, 0);
        true
    }

    pub(super) fn defend_start(&mut self) {
        if let Some(goal) = self.config::<DefendVillageGoal>() {
            self.start_staged_target(&goal.base, TargetSource::Village);
        }
    }

    pub(super) fn defend_can_continue(&mut self) -> bool {
        self.config::<DefendVillageGoal>()
            .is_some_and(|goal| self.keep_target(&goal.base))
    }
}
