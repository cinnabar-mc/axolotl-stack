//! Target goals: `minecraft:behavior.hurt_by_target` and
//! `minecraft:behavior.nearest_attackable_target` (its `nearest_prioritized`
//! variant is in [`super::prioritized`]), run in the target phase of the goal
//! selector before the normal goals.
//!
//! Both share the native target-goal rules ([`can_attack`],
//! [`keep_target`]): a target must be another living actor, a player only
//! outside Peaceful and when not invulnerable (creative, spectator), and
//! it must match one `entity_types` entry (within the entry's `max_dist`,
//! its filter passing with the candidate as `other`, seen when `must_see`).
//! A kept target is dropped once it is dead, beyond the follow range,
//! unseen for the forget time, or invulnerable. The chosen target is
//! mirrored to [`crate::entity::mob::state::AttackTarget`] for the rest of
//! the server.

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;

use super::goals::GoalContext;
use super::sensing::can_see;
use crate::entity::components::{
    ArmourInventory, EffectType, Effects, GameMode, Health, PhysicsBody, Player, PlayerState,
    Position,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::item_drop::PLAYER_EYE_HEIGHT;
use crate::entity::mob::MobKind;
use crate::entity::mob::attributes::FollowRange;
use crate::entity::mob::components::hostile::{TargetEntry, TargetGoalBase};
use crate::entity::mob::components::{
    CannotBeAttacked, HurtByTargetGoal, NearestAttackableTargetGoal, PrioritizedTargetGoal,
};
use crate::entity::mob::constants::{
    DEFAULT_FOLLOW_RANGE, DISGUISED_PLAYER_RANGE_FACTOR, HURT_BY_TARGET_MEMORY_TICKS,
    INVISIBLE_MIN_ARMOR_COVER, MOB_HEAD_DISGUISES, PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH,
    TARGET_REACH_CHECK_BASE, TARGET_REACH_CHECK_SPREAD, TARGET_REACH_DIST_SQ,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::state::{Dead, LastHurt};
use crate::entity::player_life::actor_data::{LOW_EYE_HEIGHT, PlayerActorData};
use crate::registry::collision::Aabb;
use crate::world::rules::Difficulty;
use jolyne::valentine::actor_flags;

/// Which target goal holds the current target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetSource {
    HurtBy,
    Nearest,
    /// `behavior.target_when_pushed` (`super::golem`).
    Pushed,
    /// `behavior.wither_target_highest_damage` (`super::wither`).
    HighestDamage,
    OwnerHurtBy,
    OwnerHurt,
    /// `behavior.nearest_prioritized_attackable_target`
    /// (`super::prioritized`).
    Prioritized,
    /// `behavior.defend_village_target` (`super::defend`).
    Village,
    /// `behavior.defend_trusted_target` (`super::fox`).
    DefendTrusted,
}

/// Runtime state of the target goals.
#[derive(Debug, Default)]
pub struct TargetStates {
    /// The mob's current target (mirrored to `AttackTarget`).
    pub target: Option<Entity>,
    /// The goal that set it.
    source: Option<TargetSource>,
    /// `behavior.nearest_attackable_target` set it before the goals were rebuilt: the
    /// new goal still judges it (a vindicator's target turns it angry, which
    /// rebuilds them).
    orphaned: bool,
    /// The target `can_start` found and the entry of its goal it matched, adopted by
    /// `start`.
    staged: Option<(Entity, usize)>,
    /// The entry the target matched, of the goal that set it (`source`). What other
    /// goals look for meanwhile is only staged.
    pub(super) entry: Option<usize>,
    /// The tier of the prioritized-target goal the target matched
    /// (`super::prioritized`).
    pub(super) tier: usize,
    /// Effective `must_see` and forget time for the current target.
    pub(super) must_see: bool,
    pub(super) forget_ticks: i32,
    /// Consecutive ticks the target was not seen.
    pub(super) unseen: i32,
    /// Re-check the target against the entries every tick
    /// (`reevaluate_description`).
    reevaluate: bool,
    /// `persist_time`: the target no longer matches but is kept.
    persisting: bool,
    persist_ticks: i32,
    /// `must_reach` cache: 0 unknown, 1 reachable, 2 unreachable; and the
    /// ticks left before it is recomputed.
    reach: i32,
    reach_countdown: i32,
    /// Per-entry cooldown deadlines (`cooldown`), by tier and entry.
    cooldowns: Vec<((usize, usize), u64)>,
    /// The tick of the hurt `behavior.hurt_by_target` last retaliated for.
    retaliated_for: Option<u64>,
}

/// A scan keeps only distance, encounter order and identity until a goal tests the actor.
#[derive(Default)]
pub(super) struct TargetSearch(Vec<(f64, usize, Entity)>);

impl TargetSearch {
    /// An earlier mob may already have teleported since the nearby snapshot.
    fn order(&mut self, world: &World, feet: DVec3, actors: impl Iterator<Item = Entity>) {
        self.0.clear();
        self.0
            .extend(actors.enumerate().filter_map(|(order, entity)| {
                let pos = world.get::<Position>(entity)?.0;
                Some((pos.distance_squared(feet), order, entity))
            }));
        self.0
            .sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    }
}

/// An actor as the target goals see it.
#[derive(Debug, Clone, Copy)]
pub struct Candidate {
    pub entity: Entity,
    /// The native actor position: a player's eye when it stands, a mob's
    /// feet.
    pub pos: DVec3,
    /// Where it is seen: a player that crawls, swims or glides has its eye
    /// low.
    pub eye: DVec3,
    pub aabb: Aabb,
    pub player: bool,
}

impl Candidate {
    /// The current view of a living player or mob.
    pub fn of(world: &World, entity: Entity) -> Option<Self> {
        let actor = world.get_entity(entity).ok()?;
        if actor.contains::<Dead>() || actor.get::<Health>().is_some_and(Health::is_dead) {
            return None;
        }
        if actor.contains::<Player>() {
            let pos = actor.get::<Position>()?.0;
            let feet = pos - DVec3::Y * PLAYER_EYE_HEIGHT;
            let low = actor
                .get::<PlayerActorData>()
                .is_some_and(PlayerActorData::lies_low);
            return Some(Self {
                entity,
                pos,
                eye: if low {
                    feet + DVec3::Y * LOW_EYE_HEIGHT
                } else {
                    pos
                },
                aabb: Aabb::from_feet(feet, PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT),
                player: true,
            });
        }
        let kind = actor.get::<MobKind>()?;
        let feet = actor.get::<Position>()?.0;
        let body = actor.get::<PhysicsBody>()?;
        Some(Self {
            entity,
            pos: feet,
            eye: feet + DVec3::Y * body.height * kind.0.native.eye_height_ratio,
            aabb: Aabb::from_feet(feet, body.width, body.height),
            player: false,
        })
    }
    /// The feet: the bottom centre of the box.
    pub fn feet(&self) -> DVec3 {
        let aabb = self.aabb;
        DVec3::new(
            (aabb.min.x + aabb.max.x) / 2.0,
            aabb.min.y,
            (aabb.min.z + aabb.max.z) / 2.0,
        )
    }
}

/// The fraction of `entity`'s four armour slots that hold an item.
fn armour_cover(world: &World, entity: Entity) -> f32 {
    let worn = if let Some(armour) = world.get::<ArmourInventory>(entity) {
        armour
            .slots()
            .iter()
            .filter(|stack| !stack.is_empty())
            .count()
    } else if let Some(gear) = world.get::<MobEquipment>(entity) {
        [
            GearSlot::Head,
            GearSlot::Chest,
            GearSlot::Legs,
            GearSlot::Feet,
        ]
        .into_iter()
        .filter(|&slot| !gear.get(slot).is_empty())
        .count()
    } else {
        0
    };
    worn as f32 / 4.0
}

impl GoalContext<'_> {
    pub(super) fn self_eye(&self) -> DVec3 {
        self.body.feet + DVec3::Y * self.body.height * self.archetype.native.eye_height_ratio
    }

    pub(super) fn sees(&self, target: &Candidate) -> bool {
        can_see(self.world, self.self_eye(), target.eye)
    }

    fn difficulty(&self) -> Difficulty {
        self.world
            .get_resource::<Difficulty>()
            .copied()
            .unwrap_or_default()
    }

    /// See [`untargetable_player`].
    fn untargetable_player(&self, player: Entity) -> bool {
        untargetable_player(self.world, player)
    }

    /// A target no target goal holds (one the mob was provoked into) is
    /// dropped once it can no longer be attacked: gone or dead, a creative
    /// or spectator player, or any player on Peaceful. Distance does not
    /// matter: no target goal keeps it. Measured: a provoked zombie pigman
    /// drops a player who turns creative in the same tick as the pigman
    /// whose hurt-by goal holds the player, while provoked pigmen 19, 34
    /// and 49 blocks from a survival player kept it until they calmed.
    pub(super) fn check_unheld_target(&mut self) {
        if self.states.targets.source.is_some() {
            return;
        }
        let entry = self.states.targets.entry;
        let judged = self.states.targets.orphaned
            && self
                .config::<NearestAttackableTargetGoal>()
                .is_some_and(|goal| entry.is_some_and(|entry| entry < goal.base.entries.len()));
        if judged && !self.nearest_target_can_continue() {
            return;
        }
        let Some(target) = self.states.targets.target else {
            return;
        };
        let attackable = Candidate::of(self.world, target)
            .is_some_and(|candidate| !(candidate.player && self.untargetable_player(target)));
        if !attackable {
            self.set_target(None);
        }
    }

    /// The follow range: the nearest-attackable-target goal's
    /// `within_radius` (or the prioritized one's), else the follow range
    /// attribute's base
    /// (`minecraft:follow_range`, else the native default) with the bonus the
    /// zombie classes roll at spawn. A pigman of BDS 1.26.51 that was hit from
    /// 24 blocks away kept its target, one 40 away lost it
    /// (`testdata/bds-1.26.51-pigman-anger.json`).
    pub(super) fn follow_range(&self) -> f64 {
        if let Some(radius) = self
            .config::<NearestAttackableTargetGoal>()
            .and_then(|goal| goal.within_radius)
        {
            return f64::from(radius);
        }
        // Every tier has the goal's own radius.
        if let Some(radius) = self
            .config::<PrioritizedTargetGoal>()
            .and_then(|goal| goal.tiers.first()?.within_radius)
        {
            return f64::from(radius);
        }
        self.config::<FollowRange>()
            .map_or(f64::from(DEFAULT_FOLLOW_RANGE), |range| {
                f64::from(range.base * (1.0 + range.spawn_bonus.unwrap_or(0.0)))
            })
    }

    /// Set (or clear) the target; mirrored to `AttackTarget` after the tick.
    pub(super) fn set_target(&mut self, target: Option<Entity>) {
        self.states.targets.target = target;
        self.effects.target = Some(target);
    }

    /// The entries `target` matches, best (largest `max_dist`) first, and
    /// whether it passes the goal's sight rule (the native type match).
    fn matches(&self, base: &TargetGoalBase, target: &Candidate, current: bool) -> Option<usize> {
        let distance_sq = self.body.feet.distance_squared(target.pos);
        // A current target unseen for less than the forget time needs no
        // fresh sighting.
        let remembered = current
            && self.states.targets.must_see
            && self.states.targets.unseen < self.states.targets.forget_ticks;
        let mut best: Option<usize> = None;
        for (index, entry) in base.entries.iter().enumerate() {
            let max = f64::from(entry.max_dist);
            if distance_sq >= max * max {
                continue;
            }
            if !remembered && entry.must_see == Some(true) && !self.sees(target) {
                continue;
            }
            let facts = MobFacts {
                world: self.world,
                entity: self.entity,
                other: Some(target.entity),
            };
            if !entry.filter.evaluate(&facts) {
                continue;
            }
            if best.is_none_or(|b| base.entries[b].max_dist < entry.max_dist) {
                best = Some(index);
            }
        }
        let entry = &base.entries[best?];
        if entry.must_see.is_none() && base.must_see && !remembered && !self.sees(target) {
            return None;
        }
        best
    }

    /// The shared target-goal filter: whether `target` may become (or stay) the
    /// target of a goal with `base`.
    pub(super) fn can_attack(
        &mut self,
        base: &TargetGoalBase,
        target: &Candidate,
        current: bool,
    ) -> Option<usize> {
        if target.entity == self.entity {
            return None;
        }
        if target.player && self.untargetable_player(target.entity) {
            return None;
        }
        if self.world.get::<CannotBeAttacked>(target.entity).is_some()
            || super::play_dead::plays_dead(self.world, target.entity)
        {
            return None;
        }
        if !base.attack_owner && super::owner::spares(self.world, self.entity, target.entity) {
            return None;
        }
        let entry = self.matches(base, target, current)?;
        if base.must_reach && !self.reachable(target) {
            return None;
        }
        Some(entry)
    }

    /// `must_reach`: a path ends within reach of the target, cached for a
    /// few ticks.
    fn reachable(&mut self, target: &Candidate) -> bool {
        let states = &mut self.states.targets;
        states.reach_countdown -= 1;
        if states.reach_countdown < 1 {
            states.reach = 0;
        }
        if states.reach == 0 {
            states.reach_countdown =
                TARGET_REACH_CHECK_BASE + self.rng.gen_range(0..TARGET_REACH_CHECK_SPREAD);
            let feet = target.aabb.min
                + DVec3::new(
                    (target.aabb.max.x - target.aabb.min.x) / 2.0,
                    0.0,
                    (target.aabb.max.z - target.aabb.min.z) / 2.0,
                );
            let reached = self.path_toward(feet)
                && self.states.staging.goal().is_some_and(|end| {
                    let dx = end.x.floor() - target.pos.x.floor();
                    let dz = end.z.floor() - target.pos.z.floor();
                    dx * dx + dz * dz < TARGET_REACH_DIST_SQ
                });
            self.states.targets.reach = if reached { 1 } else { 2 };
        }
        self.states.targets.reach != 2
    }

    /// Visibility for the nearest-attackable-target goal: within the
    /// entry's `max_dist` (and `max_height`), shortened for sneaking or
    /// invisible players.
    pub(super) fn target_visible(
        &self,
        goal: &NearestAttackableTargetGoal,
        target: &Candidate,
        entry: &TargetEntry,
    ) -> bool {
        let mut multiplier = 1.0f32;
        if target.player
            && self
                .world
                .get::<PlayerState>(target.entity)
                .is_some_and(|state| state.sneaking)
        {
            multiplier = goal.target_sneak_visibility_multiplier;
        }
        if self
            .world
            .get::<Effects>(target.entity)
            .is_some_and(|effects| effects.has(EffectType::INVISIBILITY))
        {
            multiplier *= goal.target_invisible_multiplier
                * armour_cover(self.world, target.entity).max(INVISIBLE_MIN_ARMOR_COVER);
        }
        if target.player && self.disguised(target.entity) {
            multiplier *= DISGUISED_PLAYER_RANGE_FACTOR;
        }
        let delta = target.pos - self.body.feet;
        let max_dist = f64::from(entry.max_dist * multiplier);
        let max_height = f64::from(entry.max_height * multiplier);
        (entry.max_dist < 0.0 || delta.length_squared() <= max_dist * max_dist)
            && (entry.max_height < 0.0 || delta.y.abs() <= max_height)
    }

    /// `player` wears the head of this mob's kind.
    fn disguised(&self, player: Entity) -> bool {
        let Some(armour) = self.world.get::<ArmourInventory>(player) else {
            return false;
        };
        let helmet = armour.helmet().item_id();
        MOB_HEAD_DISGUISES
            .iter()
            .any(|&(mob, head)| mob == &*self.archetype.identifier && head == helmet)
    }

    /// The nearest actor the nearest-attackable-target goal (`tier` of a
    /// prioritized one, else 0) may target.
    fn find_target(
        &mut self,
        goal: &NearestAttackableTargetGoal,
        tier: usize,
    ) -> Option<(Entity, usize)> {
        let range = goal
            .base
            .entries
            .iter()
            .map(|entry| entry.max_dist)
            .fold(0.0f32, f32::max);
        let height = if goal.target_search_height < 0.0 {
            range
        } else {
            goal.target_search_height
        };
        let feet = self.body.feet;
        let area = self.aabb().inflate(DVec3::new(
            f64::from(range),
            f64::from(height),
            f64::from(range),
        ));
        let actors = self
            .nearby
            .players_within(feet, f64::from(range) + f64::from(height))
            .map(|p| p.entity)
            .chain(self.nearby.mobs_in(area).map(|m| m.entity))
            .filter(|&entity| entity != self.entity);
        self.targets.order(self.world, feet, actors);
        for i in 0..self.targets.0.len() {
            let entity = self.targets.0[i].2;
            let Some(candidate) = Candidate::of(self.world, entity) else {
                continue;
            };
            if !candidate.aabb.intersects(&area) {
                continue;
            }
            let Some(index) = self.can_attack(&goal.base, &candidate, false) else {
                continue;
            };
            if self.too_near_for_beam(&candidate) {
                continue;
            }
            let entry = &goal.base.entries[index];
            if self
                .states
                .targets
                .cooldowns
                .iter()
                .any(|(entry, until)| *entry == (tier, index) && self.tick < *until)
            {
                continue;
            }
            if !self.target_visible(goal, &candidate, entry) {
                continue;
            }
            if goal.set_persistent {
                self.effects.persistent = true;
            }
            return Some((candidate.entity, index));
        }
        None
    }

    /// One acquisition attempt: roll the acquisition probability, find
    /// the nearest valid target and start its entry's cooldown. The target and its
    /// entry.
    pub(super) fn select_target(
        &mut self,
        goal: &NearestAttackableTargetGoal,
        tier: usize,
    ) -> Option<(Entity, usize)> {
        if goal.target_acquisition_probability < 1.0
            && self.rng.r#gen::<f32>() >= goal.target_acquisition_probability
        {
            return None;
        }
        let (target, index) = self.find_target(goal, tier)?;
        let entry = &goal.base.entries[index];
        let until = self.tick + entry.cooldown_ticks.max(0) as u64;
        let cooldowns = &mut self.states.targets.cooldowns;
        let key = (tier, index);
        match cooldowns.iter_mut().find(|(entry, _)| *entry == key) {
            Some(slot) => slot.1 = until,
            None => cooldowns.push((key, until)),
        }
        Some((target, index))
    }

    /// Adopt `entry` and its sight rule (or the goal's) for a new target.
    pub(super) fn adopt(&mut self, base: &TargetGoalBase, entry: Option<usize>) {
        let states = &mut self.states.targets;
        states.entry = entry;
        match entry.and_then(|i| base.entries.get(i)) {
            Some(entry) if entry.must_see.is_some() => {
                states.must_see = entry.must_see == Some(true);
                states.forget_ticks = entry.must_see_forget_ticks;
                states.reevaluate = entry.reevaluate_description;
            }
            Some(entry) => {
                states.must_see = base.must_see;
                states.forget_ticks = base.must_see_forget_ticks;
                states.reevaluate = entry.reevaluate_description;
            }
            None => {
                states.must_see = base.must_see;
                states.forget_ticks = base.must_see_forget_ticks;
                states.reevaluate = false;
            }
        }
    }

    /// Native target-goal start: fresh sight and reach bookkeeping.
    fn start_targeting(&mut self) {
        let states = &mut self.states.targets;
        states.reach = 0;
        states.reach_countdown = 0;
        states.unseen = 0;
        states.persisting = false;
        states.persist_ticks = 0;
    }

    /// Remember the target a goal's `can_start` found, for
    /// [`Self::start_staged_target`].
    pub(super) fn stage_target(&mut self, target: Entity, entry: usize) {
        self.states.targets.staged = Some((target, entry));
    }

    /// Take the staged target for the goal `source` with `base`.
    pub(super) fn start_staged_target(&mut self, base: &TargetGoalBase, source: TargetSource) {
        let staged = self.states.targets.staged.take();
        self.adopt(base, staged.map(|(_, entry)| entry));
        self.start_targeting();
        self.set_target(staged.map(|(target, _)| target));
        self.states.targets.source = Some(source);
        self.states.targets.orphaned = false;
    }

    /// Whether the current target stays valid this tick; drops the target
    /// when it does not.
    pub(super) fn keep_target(&mut self, base: &TargetGoalBase) -> bool {
        let keep = self.keep_target_inner(base);
        if !keep {
            self.set_target(None);
        }
        keep
    }

    fn keep_target_inner(&mut self, base: &TargetGoalBase) -> bool {
        let Some(target) = self
            .states
            .targets
            .target
            .and_then(|t| Candidate::of(self.world, t))
        else {
            return false;
        };
        if self
            .world
            .get::<ActorFlags>(target.entity)
            .is_some_and(|flags| flags.get(actor_flags::PLAYING_DEAD).unwrap_or(false))
        {
            return false;
        }
        if target.player && self.difficulty() == Difficulty::Peaceful {
            return false;
        }
        // Measured across the ground: BDS 1.26.51's drowned (within_radius
        // 12) kept a player standing 11.5 blocks away across and 6 up (13.8
        // to the player's eyes) as its target.
        let range = self.follow_range();
        let (dx, dz) = (
            target.pos.x - self.body.feet.x,
            target.pos.z - self.body.feet.z,
        );
        if dx * dx + dz * dz > range * range {
            return false;
        }
        if self.states.targets.must_see {
            if self.sees(&target) {
                self.states.targets.unseen = 0;
            } else {
                let unseen = self.states.targets.unseen;
                self.states.targets.unseen += 1;
                if unseen >= self.states.targets.forget_ticks {
                    return false;
                }
            }
        }
        if target.player
            && matches!(
                self.world.get::<GameMode>(target.entity),
                Some(GameMode::Creative | GameMode::Spectator)
            )
        {
            return false;
        }
        if !self.states.targets.reevaluate {
            return true;
        }
        if self.matches(base, &target, true).is_some() {
            self.states.targets.persisting = false;
            self.states.targets.persist_ticks = 0;
            return true;
        }
        self.states.targets.persisting = true;
        self.states.targets.persist_ticks < base.persist_ticks
    }

    /// Stage `actor` as the next target when `base` accepts it.
    pub(super) fn stage_if_accepted(&mut self, base: &TargetGoalBase, actor: Entity) -> bool {
        let Some(candidate) = Candidate::of(self.world, actor) else {
            return false;
        };
        let current = self.states.targets.target == Some(actor);
        let Some(entry) = self.can_attack(base, &candidate, current) else {
            return false;
        };
        self.stage_target(actor, entry);
        true
    }

    // ----- behavior.nearest_attackable_target -----

    /// Whether the goal looks for a target this tick.
    pub(super) fn scan_due(&mut self, goal: &NearestAttackableTargetGoal) -> bool {
        if goal.attack_interval_ticks > 0 {
            self.rng.gen_range(0..goal.attack_interval_ticks) == 0
        } else {
            self.on_interval(goal.scan_interval as u64)
        }
    }

    pub(super) fn nearest_target_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<NearestAttackableTargetGoal>() else {
            return false;
        };
        // A mob admiring an item ignores attackable targets.
        if self.admiring() || self.beam_rests() || !self.scan_due(goal) {
            return false;
        }
        match self.select_target(goal, 0) {
            Some((target, entry)) => {
                self.stage_target(target, entry);
                true
            }
            None => false,
        }
    }

    pub(super) fn nearest_target_start(&mut self) {
        let Some(goal) = self.config::<NearestAttackableTargetGoal>() else {
            return;
        };
        self.start_staged_target(&goal.base, TargetSource::Nearest);
    }

    pub(super) fn nearest_target_can_continue(&mut self) -> bool {
        let Some(goal) = self.config::<NearestAttackableTargetGoal>() else {
            return false;
        };
        if !self.keep_target(&goal.base) {
            return false;
        }
        // The entry may be of the goal this one replaced: then this goal can have none
        // for the target.
        let visible = self.states.targets.entry.and_then(|index| {
            let entry = goal.base.entries.get(index)?;
            let target = Candidate::of(self.world, self.states.targets.target?)?;
            Some(self.target_visible(goal, &target, entry))
        });
        if visible == Some(false) {
            self.set_target(None);
            return false;
        }
        if !goal.reselect_targets {
            return true;
        }
        if let Some((target, entry)) = self.select_target(goal, 0) {
            if Some(target) != self.states.targets.target {
                self.adopt(&goal.base, Some(entry));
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

    // ----- behavior.hurt_by_target -----

    /// The actor that hurt this mob within the native memory window, unless
    /// the goal already retaliated for that hurt: a target lost after
    /// retaliating is not taken again until the mob is hurt again
    /// (measured: a BDS zombie pigman 40 blocks from the player that hit it
    /// took the player as its target, lost it beyond its follow range on
    /// the next tick and stayed without a target).
    fn last_attacker(&self) -> Option<Entity> {
        let hurt = self.world.get::<LastHurt>(self.entity)?;
        if self.states.targets.retaliated_for == Some(hurt.tick) {
            return None;
        }
        (self.tick.saturating_sub(hurt.tick) < HURT_BY_TARGET_MEMORY_TICKS)
            .then_some(hurt.attacker)
            .flatten()
    }

    pub(super) fn hurt_by_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<HurtByTargetGoal>() else {
            return false;
        };
        let Some(attacker) = self
            .last_attacker()
            .and_then(|a| Candidate::of(self.world, a))
        else {
            return false;
        };
        let current = self.states.targets.target == Some(attacker.entity);
        match self.can_attack(&goal.base, &attacker, current) {
            Some(entry) => {
                self.stage_target(attacker.entity, entry);
                true
            }
            None => false,
        }
    }

    pub(super) fn hurt_by_start(&mut self) {
        let Some(goal) = self.config::<HurtByTargetGoal>() else {
            return;
        };
        self.start_staged_target(&goal.base, TargetSource::HurtBy);
        self.states.targets.retaliated_for = self
            .world
            .get::<LastHurt>(self.entity)
            .map(|hurt| hurt.tick);
    }

    pub(super) fn hurt_by_can_continue(&mut self) -> bool {
        let Some(goal) = self.config::<HurtByTargetGoal>() else {
            return false;
        };
        self.keep_target(&goal.base)
    }

    /// Native target-goal tick: count the ticks a persisting target is
    /// kept.
    pub(super) fn target_tick(&mut self) {
        if self.states.targets.persisting {
            self.states.targets.persist_ticks += 1;
        }
    }

    /// Native target-goal stop leaves the target in place; the failing
    /// continuation check already cleared it.
    pub(super) fn target_stop(&mut self, source: TargetSource) {
        if self.states.targets.source == Some(source) {
            self.states.targets.source = None;
        }
    }
}

impl TargetStates {
    /// Take `target` from outside the target goals (anger spreading to the
    /// mob's kin); no goal holds it, so it stays until a goal replaces it or
    /// it can no longer be attacked.
    pub(super) fn provoke(&mut self, target: Entity) {
        *self = Self {
            target: Some(target),
            retaliated_for: self.retaliated_for,
            ..Self::default()
        };
    }

    /// Drop the target and every goal's hold on it (keeping which hurt was
    /// already retaliated for).
    pub(super) fn clear(&mut self) {
        *self = Self {
            retaliated_for: self.retaliated_for,
            ..Self::default()
        };
    }

    /// Forget everything when the goal composition is rebuilt but the target, and
    /// how the nearest-attackable-target goal judges the one it set. That goal stays
    /// its holder while it runs on, unchanged, in the new composition; if it was
    /// replaced, [`GoalContext::target_stop`] ends that. Never do both judge a target
    /// in one tick: its unseen ticks would count twice.
    pub fn reset(&mut self) {
        let orphaned = self.orphaned || self.source == Some(TargetSource::Nearest);
        let rule = if orphaned {
            Self {
                orphaned: self.target.is_some(),
                source: self.source,
                entry: self.entry,
                must_see: self.must_see,
                forget_ticks: self.forget_ticks,
                unseen: self.unseen,
                reevaluate: self.reevaluate,
                ..Self::default()
            }
        } else {
            Self::default()
        };
        *self = Self {
            target: self.target,
            retaliated_for: self.retaliated_for,
            ..rule
        };
    }
}

/// A player the native rules never target: invulnerable (creative,
/// spectator), still arriving from another dimension, or the world is peaceful.
pub(crate) fn untargetable_player(world: &World, player: Entity) -> bool {
    matches!(
        world.get::<GameMode>(player),
        Some(GameMode::Creative | GameMode::Spectator)
    ) || crate::dimension::travel::exchange::protected(world, player)
        || world
            .get_resource::<Difficulty>()
            .copied()
            .unwrap_or_default()
            == Difficulty::Peaceful
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::components::Rotation;
    use crate::entity::mob::ai::nearby::{Nearby, PlayerView};

    /// Chunk order breaks ties, but a move after the snapshot changes the nearest actor.
    #[test]
    fn target_distance_uses_live_positions_and_preserves_encounter_order() {
        let mut world = World::new();
        let mut nearby = Nearby::default();
        let actors: Vec<_> = (0..512)
            .map(|i| {
                let eye = DVec3::new(if i % 2 == 0 { 16.0 } else { -16.0 }, 2.0, 0.0);
                let entity = world.spawn((Player, Position(eye))).id();
                PlayerView::new(entity, eye, &Rotation::default())
            })
            .collect();
        nearby.rebuild(actors.iter().copied(), std::iter::empty());
        let scan = || nearby.players_within(DVec3::ZERO, 32.0).map(|p| p.entity);
        let mut search = TargetSearch::default();
        search.order(&world, DVec3::ZERO, scan());
        let mut expected: Vec<_> = actors
            .iter()
            .skip(1)
            .step_by(2)
            .chain(actors.iter().step_by(2))
            .map(|p| p.entity)
            .collect();
        assert!(search.0.iter().map(|t| t.2).eq(expected.iter().copied()));

        let moved = expected.pop().unwrap();
        world.get_mut::<Position>(moved).unwrap().0 = DVec3::Y;
        expected.insert(0, moved);
        search.order(&world, DVec3::ZERO, scan());
        assert!(search.0.iter().map(|t| t.2).eq(expected));
    }
}
