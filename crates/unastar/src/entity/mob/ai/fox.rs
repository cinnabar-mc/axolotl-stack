//! The fox's goals: `minecraft:behavior.nap`, `find_cover`,
//! `eat_carried_item`, `random_look_around_and_sit` and
//! `defend_trusted_target` (its pounce is `super::pounce`).
//!
//! - A fox naps (`SLEEPING`) where its filters allow, by day and under cover,
//!   while no actor comes within `mob_detect_dist` and `mob_detect_height` of
//!   its box. Actors that pass `wake_mob_exceptions` (sneaking or trusted
//!   players, foxes) do not count, spectators neither. A hurt or a target
//!   wakes it too. Its filters and what is near are looked up once in
//!   [`NAP_LOOK_TICKS`], each fox on its own tick.
//! - Without cover above it, it tries random places around it, ten a try, and
//!   walks to the first covered one a path reaches.
//! - Food in its mouth is eaten [`CHEW_TICKS`] after `delay_before_eating`:
//!   30 seconds in all, as the Minecraft Wiki has it.
//! - A fox with nothing to do sits (`SITTING`) and looks about.
//! - It takes the actor that last hurt a player it trusts within
//!   `within_radius` as its target, once per hurt, and never another player it
//!   trusts.
//!
//! No BDS capture has a fox beyond its summon; the conditions follow the
//! definition and its published field descriptions.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::flee_sun::covered;
use super::goals::{Goal, GoalContext, view_range};
use super::land::LandWork;
use super::targeting::{Candidate, TargetSource};
use super::turns::next_turn;
use crate::entity::components::GameMode;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::fox::{
    DefendTrustedGoal, EatCarriedGoal, FindCoverGoal, LookAndSitGoal, NapGoal, PounceGoal,
};
use crate::entity::mob::constants::{
    CHEW_SOUND_TICKS, CHEW_TICKS, FIND_COVER_RETRY_TICKS, FLEE_SUN_ATTEMPTS, FLEE_SUN_RANGE_XZ,
    FLEE_SUN_RANGE_Y, HURT_BY_TARGET_MEMORY_TICKS, LOOK_IDLE_HEAD_TURN, NAP_LOOK_TICKS,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::gear::mainhand;
use crate::entity::mob::life::trust;
use crate::entity::mob::state::LastHurt;
use crate::entity::systems::BlockSource;

/// Runtime state of the fox's goals.
#[derive(Debug, Default)]
pub struct FoxState {
    /// The next tick a nap may start; drawn when first asked.
    nap_ready: Option<u64>,
    nap_since: u64,
    /// Something spoke against a nap at the fox's last look.
    restless: bool,
    cover_ready: u64,
    /// The food in its mouth (item network id) and since when.
    carried: Option<(i32, u64)>,
    chew_until: u64,
    sit_ready: u64,
    looks_left: i32,
    look_until: u64,
    look_point: DVec3,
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
        entity
            .get::<LookAndSitGoal>()
            .map(|g| (Goal::LookAndSit, g.priority, g.controls)),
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
    fn own_facts(&self, other: Option<Entity>) -> MobFacts<'_> {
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
                    .is_none_or(|filter| !filter.evaluate(&self.own_facts(Some(other.entity))))
            })
    }

    /// Whether the fox has no target and found nothing against a nap when it
    /// last looked: whether it is under cover (which reads the whole column
    /// above it) and who is near is only looked up on its turn.
    fn may_nap(&mut self, goal: &NapGoal) -> bool {
        if next_turn(self.world, self.entity, self.tick, NAP_LOOK_TICKS) == self.tick {
            self.states.fox.restless =
                !goal.can_nap.evaluate(&self.own_facts(None)) || self.disturbed(goal);
        }
        self.states.targets.target.is_none() && !self.states.fox.restless
    }

    fn nap_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<NapGoal>() else {
            return false;
        };
        let Some(ready) = self.states.fox.nap_ready else {
            self.states.fox.nap_ready = Some(self.tick + goal.cooldown.draw(self.rng));
            // Awake until its first look.
            self.states.fox.restless = true;
            return false;
        };
        self.tick >= ready && self.may_nap(goal)
    }

    fn nap_start(&mut self) {
        self.nav.stop(self.movement);
        self.states.fox.nap_since = self.tick;
        self.effects.flags.push((actor_flags::SLEEPING, true));
    }

    fn nap_can_continue(&mut self) -> bool {
        let Some(goal) = self.config::<NapGoal>() else {
            return false;
        };
        !self.hurt_since(self.states.fox.nap_since) && self.may_nap(goal)
    }

    fn nap_stop(&mut self) {
        self.effects.flags.push((actor_flags::SLEEPING, false));
        if let Some(goal) = self.config::<NapGoal>() {
            self.states.fox.nap_ready = Some(self.tick + goal.cooldown.draw(self.rng));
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
        self.tick >= since + goal.delay_ticks
            && self.states.targets.target.is_none()
            && self.body.on_ground
    }

    fn eat_carried_can_continue(&self) -> bool {
        self.config::<EatCarriedGoal>().is_some()
            && self.carried_food().is_some()
            && self.states.targets.target.is_none()
            && self.tick <= self.states.fox.chew_until
    }

    fn eat_carried_tick(&mut self) {
        let left = self.states.fox.chew_until.saturating_sub(self.tick);
        if left == 0 {
            self.states.fox.carried = None;
            self.effects.land.push(LandWork::EatHeld);
        } else if left.is_multiple_of(CHEW_SOUND_TICKS) {
            self.effects.land.push(LandWork::Chew);
        }
    }

    // ----- behavior.random_look_around_and_sit -----

    fn look_and_sit_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<LookAndSitGoal>() else {
            return false;
        };
        self.tick >= self.states.fox.sit_ready
            && self.body.on_ground
            && self.body.liquid.is_none()
            && self.states.targets.target.is_none()
            && self.rng.r#gen::<f32>() < goal.probability
    }

    fn look_and_sit_start(&mut self) {
        let Some(goal) = self.config::<LookAndSitGoal>() else {
            return;
        };
        self.nav.stop(self.movement);
        // Both ends are looks it may take.
        let (min, max) = goal.looks;
        self.states.fox.looks_left = view_range((min, max.max(min) + 1), self.rng).max(1);
        self.effects.flags.push((actor_flags::SITTING, true));
        self.next_look(goal);
    }

    fn next_look(&mut self, goal: &LookAndSitGoal) {
        let (min, max) = goal.angles;
        let offset = if max > min {
            self.rng.gen_range(min..=max)
        } else {
            min
        };
        let yaw = f64::from(self.yaw + offset).to_radians();
        let ticks = view_range(goal.look_ticks, self.rng).max(1);
        let fox = &mut self.states.fox;
        fox.look_until = self.tick + ticks.unsigned_abs() as u64;
        fox.looks_left -= 1;
        self.states.fox.look_point = self.eye() + DVec3::new(-yaw.sin(), 0.0, yaw.cos());
    }

    fn look_and_sit_can_continue(&self) -> bool {
        self.config::<LookAndSitGoal>().is_some()
            && self.body.liquid.is_none()
            && self.states.targets.target.is_none()
            && (self.states.fox.looks_left > 0 || self.tick < self.states.fox.look_until)
    }

    fn look_and_sit_tick(&mut self) {
        let Some(goal) = self.config::<LookAndSitGoal>() else {
            return;
        };
        if self.tick >= self.states.fox.look_until && self.states.fox.looks_left > 0 {
            self.next_look(goal);
        }
        self.look
            .look_at(self.states.fox.look_point, LOOK_IDLE_HEAD_TURN);
    }

    fn look_and_sit_stop(&mut self) {
        self.effects.flags.push((actor_flags::SITTING, false));
        let cooldown = self
            .config::<LookAndSitGoal>()
            .map_or(0, |goal| goal.cooldown_ticks);
        self.states.fox.sit_ready = self.tick + cooldown;
    }

    // ----- behavior.defend_trusted_target -----

    fn defend_can_start(&mut self) -> bool {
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

    fn defend_start(&mut self) {
        let Some(goal) = self.config::<DefendTrustedGoal>() else {
            return;
        };
        self.start_staged_target(&goal.base, TargetSource::DefendTrusted);
        self.effects.sounds.extend(goal.sound.clone());
        self.effects.events.extend(goal.on_start.clone());
    }

    fn defend_can_continue(&mut self) -> bool {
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
            Goal::LookAndSit => self.look_and_sit_can_start(),
            Goal::DefendTrusted => self.defend_can_start(),
            _ => false,
        }
    }

    pub(super) fn fox_can_continue(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::Nap => self.nap_can_continue(),
            Goal::FindCover => !self.nav.is_done(),
            Goal::Pounce => self.pounce_can_continue(),
            Goal::EatCarriedItem => self.eat_carried_can_continue(),
            Goal::LookAndSit => self.look_and_sit_can_continue(),
            Goal::DefendTrusted => self.defend_can_continue(),
            _ => false,
        }
    }

    pub(super) fn fox_start(&mut self, goal: Goal) {
        match goal {
            Goal::Nap => self.nap_start(),
            Goal::FindCover => self.cover_start(),
            Goal::Pounce => self.pounce_start(),
            Goal::EatCarriedItem => self.states.fox.chew_until = self.tick + CHEW_TICKS,
            Goal::LookAndSit => self.look_and_sit_start(),
            Goal::DefendTrusted => self.defend_start(),
            _ => {}
        }
    }

    pub(super) fn fox_stop(&mut self, goal: Goal) {
        match goal {
            Goal::Nap => self.nap_stop(),
            Goal::FindCover => self.cover_stop(),
            Goal::Pounce => self.pounce_stop(),
            Goal::LookAndSit => self.look_and_sit_stop(),
            Goal::DefendTrusted => self.target_stop(TargetSource::DefendTrusted),
            _ => {}
        }
    }

    pub(super) fn fox_tick(&mut self, goal: Goal) {
        match goal {
            Goal::Pounce => self.pounce_tick(),
            Goal::EatCarriedItem => self.eat_carried_tick(),
            Goal::LookAndSit => self.look_and_sit_tick(),
            Goal::DefendTrusted => self.target_tick(),
            _ => {}
        }
    }
}
