//! `minecraft:behavior.defend_village_target`: the iron golem a village made
//! turns on whoever hurt one of its villagers, and on players the village
//! thinks badly of (`village::standing`).
//!
//! Each tick with an enemy about it does so with the goal's `attack_chance`.
//! The goal's filters and reach rules count for those who hurt a villager; a
//! player in bad standing is attacked whatever the filters say, as the
//! published component describes.

use super::goals::GoalContext;
use super::targeting::{Candidate, TargetSource, untargetable_player};
use crate::entity::components::PlayerUuid;
use crate::entity::mob::components::village_life::DefendVillageGoal;
use crate::entity::mob::village::settlement::{Member, Villages};
use crate::entity::mob::village::standing::HOSTILE;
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
        let shunned = village.standings.any_hostile();
        if (village.aggressors.is_empty() && !shunned) || self.rng.r#gen::<f32>() >= goal.chance {
            return false;
        }
        let feet = self.body.feet;
        let range = self.follow_range();
        let mut enemies: Vec<(Candidate, bool)> = village
            .aggressors
            .iter()
            .filter(|aggressor| aggressor.until > self.tick)
            .filter_map(|aggressor| Candidate::of(world, aggressor.entity))
            .map(|enemy| (enemy, false))
            .collect();
        if shunned {
            let players = self.nearby.players_within(feet, range).filter(|player| {
                world
                    .get::<PlayerUuid>(player.entity)
                    .is_some_and(|uuid| village.standings.of(uuid.0) <= HOSTILE)
            });
            enemies.extend(
                players
                    .filter_map(|player| Candidate::of(world, player.entity))
                    .map(|enemy| (enemy, true)),
            );
        }
        enemies.retain(|(enemy, _)| enemy.feet().distance(feet) <= range);
        enemies.sort_by(|(a, _), (b, _)| {
            a.feet()
                .distance_squared(feet)
                .total_cmp(&b.feet().distance_squared(feet))
        });
        for (enemy, shunned) in enemies {
            let entry = if shunned {
                (!untargetable_player(world, enemy.entity)).then_some(0)
            } else {
                self.can_attack(&goal.base, &enemy, false)
            };
            if let Some(entry) = entry {
                self.stage_target(enemy.entity, entry);
                return true;
            }
        }
        false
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
