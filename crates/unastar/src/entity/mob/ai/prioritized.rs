//! `minecraft:behavior.nearest_prioritized_attackable_target`: the
//! nearest-attackable-target goal ([`super::targeting`]) with its
//! `entity_types` in tiers of `priority`. A scan takes the nearest valid
//! target of the lowest-numbered tier that has one; the target is then kept
//! by that tier's rules. An entry's `cooldown` holds back that entry only:
//! the witch that has just turned to a raider still turns to a player.
//!
//! Not measured: that a lower number wins (Mojang documents the field as
//! "Priority for this mob type" only), and that a more important target
//! does not take over from a kept one without `reselect_targets`.

use bevy_ecs::prelude::Entity;

use super::goals::GoalContext;
use super::targeting::{Candidate, TargetSource};
use crate::entity::mob::components::{NearestAttackableTargetGoal, PrioritizedTargetGoal};

impl GoalContext<'_> {
    /// The first tier with a target, and the target.
    /// The tier, the target and the entry of the tier it matched.
    fn select_tier(&mut self, goal: &PrioritizedTargetGoal) -> Option<(usize, Entity, usize)> {
        goal.tiers.iter().enumerate().find_map(|(index, tier)| {
            let (target, entry) = self.select_target(tier, index)?;
            Some((index, target, entry))
        })
    }

    fn held_tier(&self) -> Option<&NearestAttackableTargetGoal> {
        self.config::<PrioritizedTargetGoal>()?
            .tiers
            .get(self.states.targets.tier)
    }

    pub(super) fn prioritized_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<PrioritizedTargetGoal>() else {
            return false;
        };
        // Every tier has the goal's own scan timing.
        if !goal.tiers.first().is_some_and(|tier| self.scan_due(tier)) {
            return false;
        }
        let Some((tier, target, entry)) = self.select_tier(goal) else {
            return false;
        };
        self.states.targets.tier = tier;
        self.stage_target(target, entry);
        true
    }

    pub(super) fn prioritized_start(&mut self) {
        let Some(base) = self.held_tier().map(|tier| tier.base.clone()) else {
            return;
        };
        self.start_staged_target(&base, TargetSource::Prioritized);
    }

    pub(super) fn prioritized_can_continue(&mut self) -> bool {
        let Some(goal) = self.config::<PrioritizedTargetGoal>() else {
            return false;
        };
        let Some(tier) = goal.tiers.get(self.states.targets.tier) else {
            return false;
        };
        if !self.keep_target(&tier.base) {
            return false;
        }
        let visible = self
            .states
            .targets
            .entry
            .and_then(|index| tier.base.entries.get(index))
            .zip(
                self.states
                    .targets
                    .target
                    .and_then(|target| Candidate::of(self.world, target)),
            )
            .is_none_or(|(entry, target)| self.target_visible(tier, &target, entry));
        if !visible {
            self.set_target(None);
            return false;
        }
        if !tier.reselect_targets {
            return true;
        }
        // As `behavior.nearest_attackable_target` does with its one tier.
        if let Some((tier, target, entry)) = self.select_tier(goal) {
            self.states.targets.tier = tier;
            if Some(target) != self.states.targets.target {
                self.adopt(&goal.tiers[tier].base, Some(entry));
                self.set_target(Some(target));
            } else {
                self.states.targets.entry = Some(entry);
            }
            return true;
        }
        if self.states.targets.must_see
            && self.states.targets.unseen <= self.states.targets.forget_ticks
        {
            return true;
        }
        self.set_target(None);
        false
    }
}
