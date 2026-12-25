//! What a raider does while nobody is there to fight: it goes through the
//! village (`minecraft:behavior.move_to_village`), and cheers when the village
//! has lost (`minecraft:behavior.celebrate`). And what a villager does whose
//! village won: it lets fireworks off (`minecraft:behavior.celebrate_survive`)
//! where the sky is above it. The raid is `mob::raid`.
//!
//! Provisional: a raider goes from one bed, job site or bell of the village to
//! another, drawn at random, in legs of `GO_HOME_LEG` blocks; it gives one up
//! that it finds no way to. A villager's firework has one small ball of a random
//! colour.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::goals::GoalContext;
use crate::entity::EntityRandom;
use crate::entity::components::{PhysicsBody, Position};
use crate::entity::mob::components::raider::{CelebrateGoal, CheerSurvivalGoal, MoveToVillageGoal};
use crate::entity::mob::constants::GO_HOME_LEG;
use crate::entity::mob::state::AttackTarget;
use crate::entity::mob::village::settlement::Villages;
use crate::entity::projectile::firework::{Fireworks, Star, launch_free};
use crate::world::weather::sky;

/// Ticks until a raider without a village or a way looks again.
const LOOK_TICKS: u64 = 20;

/// Runtime state of the raider goals.
#[derive(Debug, Default)]
pub struct RaiderState {
    /// Where in the village it is going.
    place: Option<IVec3>,
    /// The next tick it may choose or look for a way.
    next: u64,
    /// The celebration ends, sounds and jumps next at these ticks.
    until: u64,
    sound_at: u64,
    jump_at: u64,
    /// The same of a villager's celebration, and its next firework.
    survived_until: u64,
    firework_at: u64,
}

fn middle(block: IVec3) -> DVec3 {
    block.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)
}

impl GoalContext<'_> {
    /// Stage a way of at most one leg toward `place`; shorter ones are tried
    /// where there is none.
    pub(super) fn leg_toward(&mut self, place: DVec3) -> bool {
        let feet = self.body.feet;
        let way = (place - feet).clamp_length_max(GO_HOME_LEG);
        [1.0, 0.75, 0.5]
            .into_iter()
            .any(|share| self.path_toward(feet + way * share))
    }

    // ----- behavior.move_to_village -----

    pub(super) fn go_to_village_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<MoveToVillageGoal>() else {
            return false;
        };
        if self.tick < self.states.raider.next
            || self.config::<AttackTarget>().is_some()
            || !self.may_search()
        {
            return false;
        }
        let feet = self.body.feet;
        let there = |place: IVec3| {
            let way = middle(place) - feet;
            way.with_y(0.0).length() <= goal.goal_radius + 1.0 && way.y.abs() <= 3.0
        };
        if self.states.raider.place.is_some_and(there) {
            self.states.raider.place = None;
            self.states.raider.next = self.tick + goal.cooldown_ticks;
            return false;
        }
        if self.states.raider.place.is_none() {
            let village = self
                .world
                .get_resource::<Villages>()
                .and_then(|villages| villages.closest(feet.floor().as_ivec3(), goal.search_range));
            let places = village.map_or(&[][..], |village| village.places());
            if !places.is_empty() {
                let index = self.rng.gen_range(0..places.len());
                self.states.raider.place = Some(places[index]);
            }
        }
        let place = self.states.raider.place;
        let found = place.is_some_and(|place| self.leg_toward(middle(place)));
        if !found {
            self.states.raider.place = None;
            self.states.raider.next = self.tick + LOOK_TICKS;
        }
        found
    }

    pub(super) fn go_to_village_start(&mut self) {
        let speed = self
            .config::<MoveToVillageGoal>()
            .map_or(1.0, |goal| goal.speed_multiplier);
        self.follow_staged(speed);
    }

    pub(super) fn go_to_village_can_continue(&self) -> bool {
        self.config::<MoveToVillageGoal>().is_some()
            && self.config::<AttackTarget>().is_none()
            && !self.nav.is_done()
    }

    // ----- behavior.celebrate -----

    pub(super) fn cheer_start(&mut self) {
        let Some(goal) = self.config::<CelebrateGoal>() else {
            return;
        };
        self.nav.stop(self.movement);
        let state = &mut self.states.raider;
        state.until = self.tick + goal.duration_ticks;
        state.sound_at = self.tick + goal.sound_interval.draw(self.rng);
        state.jump_at = self.tick + goal.jump_interval.draw(self.rng);
    }

    pub(super) fn cheer_can_continue(&self) -> bool {
        self.config::<CelebrateGoal>().is_some() && self.tick < self.states.raider.until
    }

    pub(super) fn cheer_tick(&mut self) {
        let Some(goal) = self.config::<CelebrateGoal>() else {
            return;
        };
        let state = &mut self.states.raider;
        if self.tick >= state.sound_at {
            state.sound_at = self.tick + goal.sound_interval.draw(self.rng).max(1);
            self.effects.sounds.extend(goal.sound.clone());
        }
        if self.tick >= state.jump_at {
            state.jump_at = self.tick + goal.jump_interval.draw(self.rng).max(1);
            self.jump = true;
        }
    }

    pub(super) fn cheer_stop(&mut self) {
        if let Some(goal) = self.config::<CelebrateGoal>()
            && self.tick >= self.states.raider.until
        {
            self.effects.events.extend(goal.on_end.clone());
        }
    }

    // ----- behavior.celebrate_survive -----

    pub(super) fn survival_can_start(&self) -> bool {
        self.config::<CheerSurvivalGoal>().is_some()
    }

    pub(super) fn survival_start(&mut self) {
        let Some(goal) = self.config::<CheerSurvivalGoal>() else {
            return;
        };
        let state = &mut self.states.raider;
        state.survived_until = self.tick + goal.duration_ticks;
        state.firework_at = self.tick + goal.firework_interval.draw(self.rng);
    }

    pub(super) fn survival_can_continue(&self) -> bool {
        self.survival_can_start() && self.tick < self.states.raider.survived_until
    }

    pub(super) fn survival_tick(&mut self) {
        let Some(goal) = self.config::<CheerSurvivalGoal>() else {
            return;
        };
        let state = &mut self.states.raider;
        if self.tick >= state.firework_at {
            state.firework_at = self.tick + goal.firework_interval.draw(self.rng).max(1);
            self.effects.firework = true;
        }
    }

    pub(super) fn survival_stop(&mut self) {
        if let Some(goal) = self.config::<CheerSurvivalGoal>()
            && self.tick >= self.states.raider.survived_until
        {
            self.effects.events.extend(goal.on_end.clone());
        }
    }
}

/// `mob` lets a firework off over its head, if nothing is above it.
pub(super) fn let_off(world: &mut World, mob: Entity) {
    let (Some(feet), Some(body)) = (
        world.get::<Position>(mob).map(|position| position.0),
        world.get::<PhysicsBody>(mob),
    ) else {
        return;
    };
    let head = feet + DVec3::Y * body.height;
    if !sky::open_to_sky(world, head.ceil().as_ivec3()) {
        return;
    }
    let dye = world.resource_mut::<EntityRandom>().0.gen_range(0..16);
    let star = Star {
        dyes: vec![dye],
        ..Star::default()
    };
    let fireworks = Fireworks {
        flight: 1,
        stars: vec![star],
    };
    launch_free(world, fireworks, head);
}
