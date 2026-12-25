//! `minecraft:behavior.play_dead` (the axolotl): a hurt mob lies still with
//! `PLAYING_DEAD` raised, heals, and no mob takes it as its target.
//!
//! Every hit is judged as it lands ([`hurt`]) and the goal starts on the
//! mob's next tick when its `filters` pass (the axolotl's: in water). The
//! numbers are the pack's. How they combine follows the published field
//! descriptions and is provisional: a hit that leaves at most
//! `force_below_health`, or deals more than the damage range, always starts
//! it; one within the range does with `random_start_chance`.

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;
use rand::Rng;
use unastar_data::actor_components::body::ActorDamageCause;

use super::MobBrain;
use super::goals::GoalContext;
use crate::entity::EntityRandom;
use crate::entity::components::Health;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::components::PlayDeadGoal;
use crate::entity::mob::events::MobFacts;

/// Runtime state of the goal.
#[derive(Debug, Default)]
pub struct PlayDeadState {
    /// The last hit makes the mob play dead.
    due: bool,
    /// Ticks left to lie still.
    left: u32,
}

/// Whether `mob` plays dead: other mobs leave it alone.
pub(crate) fn plays_dead(world: &World, mob: Entity) -> bool {
    world
        .get::<ActorFlags>(mob)
        .is_some_and(|flags| flags.get(actor_flags::PLAYING_DEAD).unwrap_or(false))
}

/// `mob` was hurt by `damage` of `cause` and lives. A hit on one that plays
/// dead already does not make it lie still for longer.
pub(crate) fn hurt(world: &mut World, mob: Entity, damage: f32, cause: ActorDamageCause) {
    if plays_dead(world, mob) {
        return;
    }
    let Some(goal) = world.get::<PlayDeadGoal>(mob) else {
        return;
    };
    if !goal.causes.contains(&cause) && !goal.causes.contains(&ActorDamageCause::All) {
        return;
    }
    let (least, most) = goal.damage_range;
    let chance = goal.random_start_chance;
    let forced = damage > most
        || world
            .get::<Health>(mob)
            .is_some_and(|health| health.current <= goal.force_below_health);
    let plays = forced
        || (damage >= least && world.resource_mut::<EntityRandom>().0.r#gen::<f32>() < chance);
    if plays && let Some(mut brain) = world.get_mut::<MobBrain>(mob) {
        brain.states.play_dead.due = true;
    }
}

impl GoalContext<'_> {
    fn may_play_dead(&self) -> bool {
        self.config::<PlayDeadGoal>().is_some_and(|goal| {
            goal.filter.as_ref().is_none_or(|filter| {
                filter.evaluate(&MobFacts {
                    world: self.world,
                    entity: self.entity,
                    other: None,
                })
            })
        })
    }

    pub(super) fn play_dead_can_start(&mut self) -> bool {
        std::mem::take(&mut self.states.play_dead.due) && self.may_play_dead()
    }

    pub(super) fn play_dead_can_continue(&mut self) -> bool {
        self.states.play_dead.left > 0 && self.may_play_dead()
    }

    pub(super) fn play_dead_start(&mut self) {
        let Some(goal) = self.config::<PlayDeadGoal>() else {
            return;
        };
        self.nav.stop(self.movement);
        self.states.play_dead.left = goal.duration_ticks;
        self.effects.flags.push((actor_flags::PLAYING_DEAD, true));
        self.effects.play_dead = goal.regenerates.then_some(goal.duration_ticks);
    }

    pub(super) fn play_dead_tick(&mut self) {
        let left = &mut self.states.play_dead.left;
        *left = left.saturating_sub(1);
    }

    pub(super) fn play_dead_stop(&mut self) {
        self.states.play_dead.left = 0;
        self.effects.flags.push((actor_flags::PLAYING_DEAD, false));
    }
}
