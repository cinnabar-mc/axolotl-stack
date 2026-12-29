//! The fox's goals: `minecraft:behavior.nap`, `find_cover`,
//! `eat_carried_item` and `defend_trusted_target` (its pounce is
//! `super::pounce`, its sitting about `super::sit`).
//!
//! - A fox naps (`SLEEPING`) where its filters allow, by day and under cover,
//!   while no actor comes within `mob_detect_dist` and `mob_detect_height` of
//!   its box. Actors that pass `wake_mob_exceptions` (sneaking or trusted
//!   players, foxes) do not count, spectators neither. A hurt or a target
//!   wakes it too. Its filters and what is near are looked up as it comes and
//!   once in [`NAP_LOOK_TICKS`], each fox on its own tick. The cooldown is that
//!   of a fox that was woken: a new one falls asleep at once.
//! - Without cover above it, it tries random places around it, ten a try, and
//!   walks to the first covered one a path reaches.
//! - Food in its mouth it begins to eat (`EATING`) after `delay_before_eating`
//!   ticks, chews every [`CHEW_EVERY`] and has eaten [`CHEW_TICKS`] later;
//!   not while it sleeps.
//! - It takes the actor that last hurt a player it trusts within
//!   `within_radius` as its target, once per hurt, and never another player it
//!   trusts.
//!
//! The naps, the meal and the defence are those of BDS 1.26.71
//! (`docs/research/animals-bds-1.26.71.md`); the search for cover follows the
//! definition and its published field descriptions.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::flee_sun::covered;
use super::goals::{Goal, GoalContext};
use super::land::LandWork;
use super::targeting::{Candidate, TargetSource};
use super::turns::next_turn;
use crate::entity::components::GameMode;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::fox::{
    DefendTrustedGoal, EatCarriedGoal, FindCoverGoal, NapGoal, PounceGoal,
};
use crate::entity::mob::constants::{
    CHEW_EVERY, CHEW_TICKS, FIND_COVER_RETRY_TICKS, FLEE_SUN_ATTEMPTS, FLEE_SUN_RANGE_XZ,
    FLEE_SUN_RANGE_Y, HURT_BY_TARGET_MEMORY_TICKS, NAP_LOOK_TICKS,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::gear::mainhand;
use crate::entity::mob::life::trust;
use crate::entity::mob::state::LastHurt;
use crate::entity::systems::BlockSource;

/// Runtime state of the fox's goals.
#[derive(Debug, Default)]
pub struct FoxState {
    /// The next tick a nap may start.
    nap_ready: u64,
    napping: bool,
    /// It has looked whether it may nap.
    looked: bool,
    nap_since: u64,
    /// Something spoke against a nap at the fox's last look.
    restless: bool,
    cover_ready: u64,
    /// The food in its mouth (item network id) and since when.
    carried: Option<(i32, u64)>,
    chew_until: u64,
    /// The tick of the hurt it last took revenge for.
    defended: Option<u64>,
}

/// The fox goals of `entity`'s composition.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let normal = [
        entity
            .get::<NapGoal>()
            .map(|g| (Goal::Nap, g.priority, g.controls)),
        entity
            .get::<FindCoverGoal>()
            .map(|g| (Goal::FindCover, g.base.priority, g.controls)),
        entity
            .get::<PounceGoal>()
            .map(|g| (Goal::Pounce, g.priority, g.controls)),
        entity
            .get::<EatCarriedGoal>()
            .map(|g| (Goal::EatCarriedItem, g.priority, g.controls)),
    ];
    out.extend(
        normal
            .into_iter()
            .flatten()
            .map(|(goal, priority, controls)| GoalSpec {
                id: goal.id(),
                kind: GoalKind::Normal,
                priority,
                controls,
            }),
    );
    if let Some(goal) = entity.get::<DefendTrustedGoal>() {
        out.push(GoalSpec {
            id: Goal::DefendTrusted.id(),
            kind: GoalKind::Target,
            priority: goal.base.priority,
            controls: Goal::DefendTrusted.controls(),
        });
    }
}

impl GoalContext<'_> {
    fn facts_with(&self, other: Option<Entity>) -> MobFacts<'_> {
        MobFacts {
            world: self.world,
            entity: self.entity,
            other,
        }
    }

    /// Whether an actor hurt the mob, or anything else did, since `tick`.
    pub(super) fn hurt_since(&self, tick: u64) -> bool {
        self.config::<LastHurt>()
            .is_some_and(|hurt| hurt.tick >= tick)
    }

    // ----- behavior.nap -----

    /// Whether an actor near the mob keeps it awake.
    fn disturbed(&self, goal: &NapGoal) -> bool {
        let area = self.aabb().inflate(goal.detect);
        let players = self
            .nearby
            .players_within(self.body.feet, goal.detect.length() + 2.0)
            .map(|player| player.entity)
            .filter(|&player| self.world.get::<GameMode>(player) != Some(&GameMode::Spectator));
        self.nearby
            .mobs_in(area)
            .map(|mob| mob.entity)
            .chain(players)
            .filter(|&other| other != self.entity)
            .filter_map(|other| Candidate::of(self.world, other))
            .filter(|other| other.aabb.intersects(&area))
            .any(|other| {
                goal.ignores
                    .as_ref()
                    .is_none_or(|filter| !filter.evaluate(&self.facts_with(Some(other.entity))))
            })
    }

    /// Whether the fox has no target and found nothing against a nap when it
    /// last looked: whether it is under cover (which reads the whole column
    /// above it) and who is near is only looked up on its turn.
    fn may_nap(&mut self, goal: &NapGoal) -> bool {
        let first = !std::mem::replace(&mut self.states.fox.looked, true);
        if first || next_turn(self.world, self.entity, self.tick, NAP_LOOK_TICKS) == self.tick {
            self.states.fox.restless =
                !goal.can_nap.evaluate(&self.facts_with(None)) || self.disturbed(goal);
        }
        self.states.targets.target.is_none() && !self.states.fox.restless
    }

    fn nap_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<NapGoal>() else {
            return false;
        };
        self.tick >= self.states.fox.nap_ready && self.may_nap(goal)
    }

    fn nap_start(&mut self) {
        self.nav.stop(self.movement);
        self.states.fox.nap_since = self.tick;
        self.states.fox.napping = true;
        self.effects.flags.push((actor_flags::SLEEPING, true));
    }

    fn nap_can_continue(&mut self) -> bool {
        let Some(goal) = self.config::<NapGoal>() else {
            return false;
        };
        !self.hurt_since(self.states.fox.nap_since) && self.may_nap(goal)
    }

    fn nap_stop(&mut self) {
        self.states.fox.napping = false;
        self.effects.flags.push((actor_flags::SLEEPING, false));
        if let Some(goal) = self.config::<NapGoal>() {
            self.states.fox.nap_ready = self.tick + goal.cooldown.draw(self.rng);
        }
    }

    // ----- behavior.find_cover -----

    fn cover_can_start(&mut self) -> bool {
        if self.config::<FindCoverGoal>().is_none()
            || self.tick < self.states.fox.cover_ready
            || self.states.targets.target.is_some()
            || !self.body.on_ground
        {
            return false;
        }
        let feet = self.body.feet.floor().as_ivec3();
        if covered(self.world, feet) {
            return false;
        }
        self.states.fox.cover_ready = self.tick + FIND_COVER_RETRY_TICKS;
        let cover = (0..FLEE_SUN_ATTEMPTS).find_map(|_| {
            let place = feet
                + IVec3::new(
                    self.rng.gen_range(-FLEE_SUN_RANGE_XZ..FLEE_SUN_RANGE_XZ),
                    self.rng.gen_range(-FLEE_SUN_RANGE_Y..FLEE_SUN_RANGE_Y),
                    self.rng.gen_range(-FLEE_SUN_RANGE_XZ..FLEE_SUN_RANGE_XZ),
                );
            // The ground under the open sky is covered too: only places with
            // room for the mob count.
            let open = self.world.block_at(place).is_some_and(|state| {
                crate::registry::collision::block_collision_aabbs(state)
                    .next()
                    .is_none()
            });
            (open && covered(self.world, place)).then_some(place)
        });
        // One path search a try: the first such place counts.
        cover.is_some_and(|place| self.path_toward(place.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)))
    }

    fn cover_start(&mut self) {
        let speed = self
            .config::<FindCoverGoal>()
            .map_or(1.0, |goal| goal.base.speed_multiplier);
        self.follow_staged(speed);
    }

    fn cover_stop(&mut self) {
        self.nav.stop(self.movement);
        let cooldown = self
            .config::<FindCoverGoal>()
            .map_or(0, |goal| goal.cooldown_ticks);
        self.states.fox.cover_ready = self.tick + cooldown.max(FIND_COVER_RETRY_TICKS);
    }

    // ----- behavior.eat_carried_item -----

    /// The network id of the food in the mob's mouth.
    fn carried_food(&self) -> Option<i32> {
        let item = mainhand(self.world, self.entity)?.item()?;
        item.components().food.is_some().then(|| item.network_id())
    }

    fn eat_carried_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<EatCarriedGoal>() else {
            return false;
        };
        let Some(food) = self.carried_food() else {
            self.states.fox.carried = None;
            return false;
        };
        let since = match self.states.fox.carried {
            Some((item, since)) if item == food => since,
            _ => {
                self.states.fox.carried = Some((food, self.tick));
                self.tick
            }
        };
        // A sleeping one keeps its food (BDS 1.26.71: 18 foxes for 1,100 ticks).
        self.tick >= since + goal.delay_ticks
            && !self.states.fox.napping
            && self.states.targets.target.is_none()
            && self.body.on_ground
    }

    fn eat_carried_can_continue(&self) -> bool {
        self.config::<EatCarriedGoal>().is_some()
            && self.carried_food().is_some()
            && !self.states.fox.napping
            && self.states.targets.target.is_none()
            && self.tick <= self.states.fox.chew_until
    }

    fn eat_carried_tick(&mut self) {
        let left = self.states.fox.chew_until.saturating_sub(self.tick);
        if left == 0 {
            self.states.fox.carried = None;
            self.effects.land.push(LandWork::EatHeld);
        } else if (CHEW_TICKS - left) % CHEW_EVERY == 1 {
            self.effects.land.push(LandWork::Bite);
        }
    }

    // ----- behavior.defend_trusted_target -----

    fn defend_trusted_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<DefendTrustedGoal>() else {
            return false;
        };
        let hurt = self
            .nearby
            .players_within(self.body.feet, goal.within_radius)
            .filter(|player| trust::trusts(self.world, self.entity, player.entity))
            .filter_map(|player| self.world.get::<LastHurt>(player.entity).copied())
            .filter(|hurt| {
                hurt.attacker.is_some()
                    && self.tick.saturating_sub(hurt.tick) < HURT_BY_TARGET_MEMORY_TICKS
            })
            .max_by_key(|hurt| hurt.tick);
        let Some((attacker, tick)) = hurt.and_then(|hurt| Some((hurt.attacker?, hurt.tick))) else {
            return false;
        };
        if self.states.fox.defended == Some(tick)
            || trust::trusts(self.world, self.entity, attacker)
            || !self.stage_if_accepted(&goal.base, attacker)
        {
            return false;
        }
        self.states.fox.defended = Some(tick);
        true
    }

    fn defend_trusted_start(&mut self) {
        let Some(goal) = self.config::<DefendTrustedGoal>() else {
            return;
        };
        self.start_staged_target(&goal.base, TargetSource::DefendTrusted);
        self.effects.sounds.extend(goal.sound.clone());
        self.effects.events.extend(goal.on_start.clone());
    }

    fn defend_trusted_can_continue(&mut self) -> bool {
        let Some(goal) = self.config::<DefendTrustedGoal>() else {
            return false;
        };
        self.keep_target(&goal.base)
    }

    // ----- what the selector calls (`super::land`) -----

    pub(super) fn fox_can_start(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::Nap => self.nap_can_start(),
            Goal::FindCover => self.cover_can_start(),
            Goal::Pounce => self.pounce_can_start(),
            Goal::EatCarriedItem => self.eat_carried_can_start(),
            Goal::DefendTrusted => self.defend_trusted_can_start(),
            _ => false,
        }
    }

    pub(super) fn fox_can_continue(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::Nap => self.nap_can_continue(),
            Goal::FindCover => !self.nav.is_done(),
            Goal::Pounce => self.pounce_can_continue(),
            Goal::EatCarriedItem => self.eat_carried_can_continue(),
            Goal::DefendTrusted => self.defend_trusted_can_continue(),
            _ => false,
        }
    }

    pub(super) fn fox_start(&mut self, goal: Goal) {
        match goal {
            Goal::Nap => self.nap_start(),
            Goal::FindCover => self.cover_start(),
            Goal::Pounce => self.pounce_start(),
            Goal::EatCarriedItem => {
                self.states.fox.chew_until = self.tick + CHEW_TICKS;
                self.effects.flags.push((actor_flags::EATING, true));
            }
            Goal::DefendTrusted => self.defend_trusted_start(),
            _ => {}
        }
    }

    pub(super) fn fox_stop(&mut self, goal: Goal) {
        match goal {
            Goal::Nap => self.nap_stop(),
            Goal::FindCover => self.cover_stop(),
            Goal::Pounce => self.pounce_stop(),
            Goal::EatCarriedItem => self.effects.flags.push((actor_flags::EATING, false)),
            Goal::DefendTrusted => self.target_stop(TargetSource::DefendTrusted),
            _ => {}
        }
    }

    pub(super) fn fox_tick(&mut self, goal: Goal) {
        match goal {
            Goal::Pounce => self.pounce_tick(),
            Goal::EatCarriedItem => self.eat_carried_tick(),
            Goal::DefendTrusted => self.target_tick(),
            _ => {}
        }
    }
}
