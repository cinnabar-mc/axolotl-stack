//! The goals of a tamed mob: `minecraft:behavior.stay_while_sitting`,
//! `follow_owner`, `teleport_to_owner`, `owner_hurt_by_target` and
//! `owner_hurt_target`.
//!
//! - A sitting pet stays put: the goal holds the move and jump controls. It
//!   lets go for a pet that may breed while it sits, once its partner touches
//!   it.
//! - A pet at least `start_distance` from its owner walks to the owner until
//!   it is within `stop_distance`. Beyond [`PET_TELEPORT_DISTANCE`] it
//!   teleports beside the owner instead, when `can_teleport` allows it. On a
//!   lead it does neither: it would break the lead. Without
//!   `ignore_vibration` (the allay) it stays by the note block it heard
//!   ([`super::deliver`]).
//! - `teleport_to_owner` teleports as soon as its filter passes (a fighting
//!   wolf 24 blocks away, a panicking pet 12 blocks away), at most once per
//!   cooldown.
//! - A teleport tries [`PET_TELEPORT_ATTEMPTS`] random places around the
//!   owner's feet and lands on one where the pet stands on a block, fits,
//!   and touches neither a liquid nor a damaging block; without one it tries
//!   again later. It never leaves the loaded chunks.
//! - The owner-hurt goals take the actor that hurt the owner, or that the
//!   owner hurt, within the memory window of `behavior.hurt_by_target`, once
//!   per hurt. A pet spares its owner, the owner's other pets
//!   ([`spares`]), other players' pets but wolves, and [`PET_NEVER_ATTACKS`].
//!
//! No BDS capture has a tamed mob: the timings, the teleport's distance and
//! places and the spared mobs follow Java Edition.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use unastar_rules::filter::{BuiltinTest, Fact, FilterContext, FilterTest, Subject};

use super::goals::{Goal, GoalContext};
use super::path::{PathBlockTable, settle};
use super::targeting::{Candidate, TargetSource};
use crate::entity::components::{FallDistance, PhysicsBody, Position, Velocity};
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::item_drop::PLAYER_EYE_HEIGHT;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::{
    BegGoal, FollowOwnerGoal, OcelotAttackGoal, OwnerHurtByTargetGoal, OwnerHurtTargetGoal,
    StayWhileSittingGoal, TeleportToOwnerGoal,
};
use crate::entity::mob::constants::{
    FLYING_PET_TELEPORT_DISTANCE, HURT_BY_TARGET_MEMORY_TICKS, PET_FAIR_GAME, PET_HEAD_TURN,
    PET_NEVER_ATTACKS, PET_REPATH_TICKS, PET_TELEPORT_ATTEMPTS, PET_TELEPORT_DISTANCE,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::leash::Leashed;
use crate::entity::mob::life::hearing::liked_note_block;
use crate::entity::mob::life::pets::{self, Sitting};
use crate::entity::mob::net::network::MobNetState;
use crate::entity::mob::state::{LastAttack, LastHurt};
use crate::entity::systems::LayeredBlocks;
use crate::entity::systems::physics::{collides_with_blocks, living_liquid};
use crate::registry::collision::Aabb;
use crate::world::rules::GameRules;

/// Runtime state of a pet's goals.
#[derive(Debug, Default)]
pub struct OwnerState {
    /// Ticks until the path to the owner is searched again.
    repath: u32,
    /// The panic goal runs (`is_panicking`).
    pub(super) panicking: bool,
    /// `behavior.teleport_to_owner` waits until this tick.
    teleport_ready: u64,
    /// The place `behavior.teleport_to_owner` found.
    landing: Option<DVec3>,
    /// The ticks of the owner's last hurt and hit already answered.
    avenged: Option<u64>,
    joined: Option<u64>,
}

/// The pet and cat goals of `entity`'s composition.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let normal = [
        entity
            .get::<StayWhileSittingGoal>()
            .map(|g| (Goal::StayWhileSitting, g.priority, g.controls)),
        entity
            .get::<FollowOwnerGoal>()
            .map(|g| (Goal::FollowOwner, g.priority, g.controls)),
        entity
            .get::<TeleportToOwnerGoal>()
            .map(|g| (Goal::TeleportToOwner, g.priority, g.controls)),
        entity
            .get::<BegGoal>()
            .map(|g| (Goal::Beg, g.priority, g.controls)),
        entity
            .get::<OcelotAttackGoal>()
            .map(|g| (Goal::OcelotAttack, g.priority, g.controls)),
    ];
    let targets = [
        entity
            .get::<OwnerHurtByTargetGoal>()
            .map(|g| (Goal::OwnerHurtByTarget, g.base.priority)),
        entity
            .get::<OwnerHurtTargetGoal>()
            .map(|g| (Goal::OwnerHurtTarget, g.base.priority)),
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
    out.extend(
        targets
            .into_iter()
            .flatten()
            .map(|(goal, priority)| GoalSpec {
                id: goal.id(),
                kind: GoalKind::Target,
                priority,
                controls: goal.controls(),
            }),
    );
}

/// Whether the pet `mob` never fights `target`: its owner or another pet of
/// its owner.
pub(super) fn spares(world: &World, mob: Entity, target: Entity) -> bool {
    pets::owns(world, target, mob) || pets::same_owner(world, mob, target)
}

/// A mob's facts with those [`MobFacts`] cannot tell while the mob itself
/// thinks: `is_panicking` and `is_avoiding_mobs`.
pub(super) struct ThinkingFacts<'w> {
    mob: MobFacts<'w>,
    panicking: bool,
    avoiding: bool,
}

impl FilterContext for ThinkingFacts<'_> {
    fn fact(&self, subject: Subject, test: &FilterTest) -> Option<Fact> {
        match test.builtin() {
            Some(BuiltinTest::IsPanicking) if subject == Subject::Self_ => {
                Some(Fact::Bool(self.panicking))
            }
            Some(BuiltinTest::IsAvoidingMobs) if subject == Subject::Self_ => {
                Some(Fact::Bool(self.avoiding))
            }
            _ => self.mob.fact(subject, test),
        }
    }
}

/// Where a mob with `body` stands in the block `cell`: on a block directly
/// below, fitting between the blocks around it, in no liquid and on or in no
/// block that hurts.
fn standing_place(
    blocks: &impl LayeredBlocks,
    table: &PathBlockTable,
    body: &PhysicsBody,
    cell: IVec3,
    boxes: &mut Vec<Aabb>,
) -> Option<DVec3> {
    let feet = settle(blocks, cell, cell.y, cell.y, cell.y, boxes)?;
    let hurts = [cell, cell - IVec3::Y].into_iter().any(|cell| {
        // An unloaded block counts as one that hurts.
        blocks
            .block_at(cell)
            .is_none_or(|state| table.is_damaging(state))
    });
    let aabb = Aabb::from_feet(feet, body.width, body.height);
    (!hurts && !collides_with_blocks(blocks, aabb) && living_liquid(blocks, aabb).is_none())
        .then_some(feet)
}

/// Move `mob` to `feet` at once: it arrives standing still, and viewers get
/// a teleporting move.
pub(super) fn arrive(world: &mut World, mob: Entity, feet: DVec3) {
    let mut entity = world.entity_mut(mob);
    entity.insert(Position(feet));
    if let Some(mut velocity) = entity.get_mut::<Velocity>() {
        velocity.0 = DVec3::ZERO;
    }
    if let Some(mut fall) = entity.get_mut::<FallDistance>() {
        *fall = FallDistance::default();
    }
    if let Some(mut net) = entity.get_mut::<MobNetState>() {
        net.teleported();
    }
}

impl GoalContext<'_> {
    pub(super) fn sitting(&self) -> bool {
        self.world.get::<Sitting>(self.entity).is_some()
    }

    /// Whether the pet sits, is on a lead or rides something, so that it
    /// neither walks nor teleports to its owner.
    pub(super) fn held_back(&self) -> bool {
        self.sitting()
            || self.config::<Leashed>().is_some()
            || crate::entity::riding::mount_of(self.world, self.entity).is_some()
    }

    /// The owner's feet and eyes while the owner is there to be followed.
    pub(super) fn owner(&self) -> Option<(DVec3, DVec3)> {
        let owner = pets::present_owner(self.world, self.entity)?;
        let eye = self.world.get::<Position>(owner)?.0;
        Some((eye - DVec3::Y * PLAYER_EYE_HEIGHT, eye))
    }

    /// A place to stand `ring` blocks from the owner's feet on x or z, never
    /// nearer (BDS 1.26.71: all of 15 parrots), and at most one block above or
    /// below.
    fn place_beside(&mut self, owner: DVec3, ring: i32) -> Option<DVec3> {
        let origin = (owner + DVec3::Y * 1.0e-3).floor().as_ivec3();
        for _ in 0..PET_TELEPORT_ATTEMPTS {
            let offset = IVec3::new(
                self.rng.gen_range(-ring..=ring),
                self.rng.gen_range(-1..=1),
                self.rng.gen_range(-ring..=ring),
            );
            if offset.x.abs().max(offset.z.abs()) < ring {
                continue;
            }
            let place = standing_place(
                self.world,
                self.table,
                self.physics,
                origin + offset,
                &mut self.states.boxes,
            );
            if place.is_some() {
                return place;
            }
        }
        None
    }

    // ----- behavior.follow_owner -----

    pub(super) fn follow_owner_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<FollowOwnerGoal>() else {
            return false;
        };
        let Some((feet, _)) = self.owner().filter(|_| !self.held_back()) else {
            return false;
        };
        if self.heeds_note_block(goal) {
            return false;
        }
        let distance = feet.distance(self.body.feet);
        distance >= goal.start_distance && (goal.can_teleport || distance <= goal.max_distance)
    }

    /// Whether a note block the mob heard keeps it from its owner.
    fn heeds_note_block(&self, goal: &FollowOwnerGoal) -> bool {
        !goal.ignore_vibration && liked_note_block(self.world, self.entity).is_some()
    }

    pub(super) fn follow_owner_can_continue(&self) -> bool {
        let Some(goal) = self.config::<FollowOwnerGoal>() else {
            return false;
        };
        !self.held_back()
            && !self.heeds_note_block(goal)
            && self
                .owner()
                .is_some_and(|(feet, _)| feet.distance(self.body.feet) > goal.stop_distance)
    }

    pub(super) fn follow_owner_start(&mut self) {
        self.states.owner.repath = 0;
    }

    pub(super) fn follow_owner_tick(&mut self) {
        let (Some(goal), Some((feet, eye))) = (self.config::<FollowOwnerGoal>(), self.owner())
        else {
            return;
        };
        self.look.look_at(eye, PET_HEAD_TURN);
        if self.states.owner.repath > 0 {
            self.states.owner.repath -= 1;
            return;
        }
        self.states.owner.repath = PET_REPATH_TICKS;
        let far = if self.flies() {
            FLYING_PET_TELEPORT_DISTANCE
        } else {
            PET_TELEPORT_DISTANCE
        };
        if goal.can_teleport && feet.distance(self.body.feet) >= far {
            if let Some(place) = self.place_beside(feet, goal.teleport_ring) {
                self.teleport(place);
            }
            return;
        }
        self.repath_toward(feet, goal.speed_multiplier);
    }

    fn teleport(&mut self, place: DVec3) {
        self.nav.stop(self.movement);
        self.effects.teleport = Some(place);
    }

    // ----- behavior.teleport_to_owner -----

    /// The mob's facts as it thinks.
    pub(super) fn own_facts(&self) -> ThinkingFacts<'_> {
        ThinkingFacts {
            mob: MobFacts {
                world: self.world,
                entity: self.entity,
                other: None,
            },
            panicking: self.states.owner.panicking,
            avoiding: self.states.avoid.fleeing,
        }
    }

    pub(super) fn teleport_to_owner_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<TeleportToOwnerGoal>() else {
            return false;
        };
        if self.tick < self.states.owner.teleport_ready || self.held_back() {
            return false;
        }
        let Some((feet, _)) = self.owner() else {
            return false;
        };
        let facts = self.own_facts();
        if !goal
            .filter
            .as_ref()
            .is_none_or(|filter| filter.evaluate(&facts))
        {
            return false;
        }
        self.states.owner.teleport_ready = self.tick + goal.cooldown_ticks;
        let ring = self
            .config::<FollowOwnerGoal>()
            .map_or(1, |follow| follow.teleport_ring);
        self.states.owner.landing = self.place_beside(feet, ring);
        self.states.owner.landing.is_some()
    }

    pub(super) fn teleport_to_owner_start(&mut self) {
        if let Some(place) = self.states.owner.landing.take() {
            self.teleport(place);
        }
    }

    // ----- behavior.owner_hurt_by_target / owner_hurt_target -----

    /// Whether a pet may take the side of its owner against `target`.
    fn may_fight_for_owner(&self, target: Entity) -> bool {
        let Some(candidate) = Candidate::of(self.world, target) else {
            return false;
        };
        if candidate.player {
            return self
                .world
                .get_resource::<GameRules>()
                .is_none_or(|rules| rules.pvp);
        }
        let Some(kind) = self.world.get::<MobKind>(target).map(|k| k.0.actor_type) else {
            return false;
        };
        // Another player's pet is left alone, unless it is a wolf.
        !kind.is_some_and(|kind| PET_NEVER_ATTACKS.contains(&kind))
            && (kind == Some(PET_FAIR_GAME) || !pets::is_tamed(self.world, target))
    }

    fn recent(&self, tick: u64) -> bool {
        self.tick.saturating_sub(tick) < HURT_BY_TARGET_MEMORY_TICKS
    }

    pub(super) fn owner_hurt_by_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<OwnerHurtByTargetGoal>() else {
            return false;
        };
        let hurt = pets::present_owner(self.world, self.entity)
            .filter(|_| !self.sitting())
            .and_then(|owner| self.world.get::<LastHurt>(owner))
            .copied();
        let Some((hurt, attacker)) = hurt.and_then(|hurt| Some((hurt, hurt.attacker?))) else {
            return false;
        };
        self.states.owner.avenged != Some(hurt.tick)
            && self.recent(hurt.tick)
            && self.may_fight_for_owner(attacker)
            && self.stage_if_accepted(&goal.base, attacker)
    }

    pub(super) fn owner_hurt_by_start(&mut self) {
        let Some(goal) = self.config::<OwnerHurtByTargetGoal>() else {
            return;
        };
        self.states.owner.avenged = pets::present_owner(self.world, self.entity)
            .and_then(|owner| self.world.get::<LastHurt>(owner))
            .map(|hurt| hurt.tick);
        self.start_staged_target(&goal.base, TargetSource::OwnerHurtBy);
    }

    pub(super) fn owner_hurt_by_can_continue(&mut self) -> bool {
        let Some(goal) = self.config::<OwnerHurtByTargetGoal>() else {
            return false;
        };
        self.keep_target(&goal.base)
    }

    pub(super) fn owner_hurt_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<OwnerHurtTargetGoal>() else {
            return false;
        };
        let Some(hit) = pets::present_owner(self.world, self.entity)
            .filter(|_| !self.sitting())
            .and_then(|owner| self.world.get::<LastAttack>(owner))
            .copied()
        else {
            return false;
        };
        self.states.owner.joined != Some(hit.tick)
            && self.recent(hit.tick)
            && self.may_fight_for_owner(hit.target)
            && self.stage_if_accepted(&goal.base, hit.target)
    }

    pub(super) fn owner_hurt_start(&mut self) {
        let Some(goal) = self.config::<OwnerHurtTargetGoal>() else {
            return;
        };
        self.states.owner.joined = pets::present_owner(self.world, self.entity)
            .and_then(|owner| self.world.get::<LastAttack>(owner))
            .map(|hit| hit.tick);
        self.start_staged_target(&goal.base, TargetSource::OwnerHurt);
    }

    pub(super) fn owner_hurt_can_continue(&mut self) -> bool {
        let Some(goal) = self.config::<OwnerHurtTargetGoal>() else {
            return false;
        };
        self.keep_target(&goal.base)
    }
}
