//! The frog's goals: `minecraft:behavior.croak` and `minecraft:behavior.eat_mob`.
//!
//! - Croaking: once its `filters` pass the mob waits out its `interval`, then
//!   shows `CROAKING` for its `duration`, standing still (the client plays
//!   the sound with the animation).
//! - Eating: the mob runs to the target its target goal chose. Within
//!   `reach_mob_distance` its tongue catches it: `EAT_MOB` goes up, the
//!   sound plays, the prey is thrown toward the mob at `pull_in_force` a
//!   tick, and after `eat_animation_time` it is gone and the goal's loot
//!   table is rolled ([`finish`]).
//!
//! The order of a meal is Java Edition's, whose distance, pull and time are
//! the pack's numbers; provisional: that the prey drops no loot of its own
//! and gives no experience, and that the loot falls at the frog's feet.

use bevy_ecs::prelude::*;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use tracing::warn;

use super::goals::{Goal, GoalContext};
use super::targeting::Candidate;
use crate::entity::EntityRandom;
use crate::entity::components::{Position, Velocity};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::item_drop::spawn_item_drop;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{CroakGoal, EatMobGoal};
use crate::entity::mob::constants::{EAT_MOB_REPATH_TICKS, LOOK_AT_PLAYER_HEAD_TURN};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::state::Dead;
use crate::registry::tables::Tables;
use crate::server::game::types::ItemRegistryResource;
use crate::server::game::{LootContext, LootLevel, loot_stacks};

/// Runtime state of these goals.
#[derive(Debug, Default)]
pub struct FrogState {
    /// The tick of the next croak, drawn once the mob may croak.
    croak_at: Option<u64>,
    croak_left: u64,
    repath: u32,
    /// Ticks since the tongue caught the prey.
    eating: u32,
}

/// What a meal asks of the world after the mob's tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MealWork {
    /// The tongue caught this mob.
    Pull(Entity),
    Swallow(Entity),
}

impl GoalContext<'_> {
    pub(super) fn frog_can_start(&mut self, goal: Goal) -> bool {
        if goal == Goal::EatMob {
            return self.config::<EatMobGoal>().is_some() && self.meal_ahead().is_some();
        }
        let Some(goal) = self.config::<CroakGoal>() else {
            return false;
        };
        if !self.may_croak() {
            return false;
        }
        let at = match self.states.frog.croak_at {
            Some(at) => at,
            None => {
                let at = self.tick + goal.interval.draw(self.rng);
                *self.states.frog.croak_at.insert(at)
            }
        };
        self.tick >= at
    }

    pub(super) fn frog_can_continue(&mut self, goal: Goal) -> bool {
        if goal == Goal::EatMob {
            return self.meal_ahead().is_some();
        }
        self.states.frog.croak_left > 0 && self.may_croak()
    }

    pub(super) fn frog_start(&mut self, goal: Goal) {
        self.nav.stop(self.movement);
        if goal == Goal::EatMob {
            self.states.frog.repath = 0;
            self.states.frog.eating = 0;
            return;
        }
        if let Some(goal) = self.config::<CroakGoal>() {
            self.states.frog.croak_left = goal.duration.draw(self.rng);
            self.effects.flags.push((actor_flags::CROAKING, true));
        }
    }

    pub(super) fn frog_stop(&mut self, goal: Goal) {
        if goal == Goal::EatMob {
            self.nav.stop(self.movement);
            if self.states.frog.eating > 0 {
                self.effects.flags.push((actor_flags::EAT_MOB, false));
            }
            return;
        }
        self.states.frog.croak_at = None;
        self.effects.flags.push((actor_flags::CROAKING, false));
    }

    pub(super) fn frog_tick(&mut self, goal: Goal) {
        if goal == Goal::EatMob {
            self.eat_mob_tick();
        } else {
            let left = &mut self.states.frog.croak_left;
            *left = left.saturating_sub(1);
        }
    }

    fn may_croak(&self) -> bool {
        self.config::<CroakGoal>().is_some_and(|goal| {
            goal.filter.as_ref().is_none_or(|filter| {
                filter.evaluate(&MobFacts {
                    world: self.world,
                    entity: self.entity,
                    other: None,
                })
            })
        })
    }

    /// The living mob the target goals chose. Never a player.
    fn meal_ahead(&self) -> Option<Candidate> {
        Candidate::of(self.world, self.states.targets.target?).filter(|prey| !prey.player)
    }

    fn eat_mob_tick(&mut self) {
        let (Some(goal), Some(prey)) = (self.config::<EatMobGoal>(), self.meal_ahead()) else {
            return;
        };
        self.look.look_at(prey.eye, LOOK_AT_PLAYER_HEAD_TURN);
        if self.states.frog.eating == 0 {
            if self.body.feet.distance(prey.feet()) > goal.reach {
                // Also when the last path is walked or there was none: prey
                // that cannot be reached is not searched for every tick.
                if self.states.frog.repath > 0 {
                    self.states.frog.repath -= 1;
                    return;
                }
                self.states.frog.repath = EAT_MOB_REPATH_TICKS;
                if self.path_toward(prey.feet()) {
                    self.follow_staged(goal.run_speed);
                }
                return;
            }
            self.nav.stop(self.movement);
            self.effects.flags.push((actor_flags::EAT_MOB, true));
            self.effects.sounds.extend(goal.sound.clone());
            self.effects.meal = Some(MealWork::Pull(prey.entity));
        }
        self.states.frog.eating += 1;
        if self.states.frog.eating > goal.eat_ticks {
            self.effects.meal = Some(MealWork::Swallow(prey.entity));
        }
    }
}

/// Pull the prey of `frog` in, or swallow it.
pub(super) fn finish(world: &mut World, frog: Entity, work: MealWork) {
    let (MealWork::Pull(prey) | MealWork::Swallow(prey)) = work;
    // Another frog may have eaten it in this tick.
    if world.get_entity(prey).is_err() || world.get::<Dead>(prey).is_some() {
        return;
    }
    let (Some(goal), Some(feet), Some(caught)) = (
        world.get::<EatMobGoal>(frog).cloned(),
        world.get::<Position>(frog).map(|position| position.0),
        world.get::<Position>(prey).map(|position| position.0),
    ) else {
        return;
    };
    if work == MealWork::Pull(prey) {
        if let Some(mut velocity) = world.get_mut::<Velocity>(prey) {
            velocity.0 = (feet - caught).normalize_or_zero() * goal.pull_in_force;
        }
        return;
    }
    let victim = world
        .get::<MobKind>(prey)
        .and_then(|kind| kind.0.actor_type);
    world.despawn(prey);
    let Some(name) = goal.loot else {
        return;
    };
    let Some(table) = Tables::of(world).loot_table(&name) else {
        warn!(table = %name, "a meal's loot table is not in the loot registry");
        return;
    };
    let seed = world.resource_mut::<EntityRandom>().0.r#gen::<u64>();
    let context = LootContext {
        victim,
        variant: world
            .get::<EntityMetadata>(frog)
            .and_then(|metadata| appearance_id(metadata, ids::VARIANT)),
        level: LootLevel::of(world),
        items: world
            .get_resource::<ItemRegistryResource>()
            .map(|items| &*items.0),
        ..LootContext::default()
    };
    let drops = match unastar_rules::loot::roll(
        Tables::of(world).loot,
        table,
        &context,
        &mut StdRng::seed_from_u64(seed),
    ) {
        Ok(drops) => drops,
        Err(error) => {
            warn!(table = %name, %error, "a meal's loot table cannot be evaluated");
            return;
        }
    };
    for stack in loot_stacks(world, drops) {
        spawn_item_drop(world, feet, stack, None);
    }
}
