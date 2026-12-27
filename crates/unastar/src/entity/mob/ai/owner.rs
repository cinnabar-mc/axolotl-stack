//! The goals of a tamed mob: `minecraft:behavior.stay_while_sitting`,
//! `follow_owner`, `teleport_to_owner`, `owner_hurt_by_target` and
//! `owner_hurt_target`.
//!
//! - A sitting pet stays put: the goal holds the move and jump controls. It
//!   lets go for a pet that may breed while it sits, once its partner touches
//!   it.
//! - A pet at least `start_distance` from its owner walks to the owner, with a
//!   new path every [`PET_REPATH_TICKS`] + 1 ticks until it is within
//!   `stop_distance`; the way it has then it walks to its end. An owner it
//!   finds no way to at all, or who is more than [`PET_WALKS_WITHIN`] blocks
//!   away, it teleports to, when `can_teleport` allows it. A way that only
//!   leads closer (a wall across, a ditch) is walked. On a lead it walks but
//!   does not teleport. Without `ignore_vibration` (the allay) it stays by the
//!   note block it heard ([`super::deliver`]).
//! - `teleport_to_owner` looks once per cooldown whether its filter passes (a
//!   fighting wolf 24 blocks away, a panicking pet 12 blocks away) and
//!   teleports.
//! - A teleport lands on the owner's own level, whole blocks from its cell on
//!   x or z, on any of those places where a block carries the pet and two
//!   cells are free ([`GoalContext::place_beside`]); without one the pet stays.
//! - The owner-hurt goals take the actor that hurt the owner in the last
//!   [`HURT_BY_TARGET_MEMORY_TICKS`], or the last one the owner hit, however
//!   long ago, once per hurt. Ghasts are spared, creepers unless they hurt the
//!   owner, and players while `pvp` is off. Everybody else's pets are fair
//!   game, and even the owner's own for as long as they count as what hurt it
//!   ([`spares`]).
//!
//! All of it is measured on BDS 1.26.71
//! (`docs/research/animals-bds-1.26.71.md`, `mob::tests::pets_measured`).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use unastar_data::actor_identifiers::ActorType;
use unastar_rules::filter::{BuiltinTest, Fact, FilterContext, FilterTest, Subject};

use super::goals::{Goal, GoalContext};
use super::targeting::{Candidate, TargetSource};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{FallDistance, Position, Velocity};
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::item_drop::PLAYER_EYE_HEIGHT;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::{
    BegGoal, FollowOwnerGoal, OcelotAttackGoal, OwnerHurtByTargetGoal, OwnerHurtTargetGoal,
    StayWhileSittingGoal, TeleportToOwnerGoal,
};
use crate::entity::mob::constants::{
    HURT_BY_TARGET_MEMORY_TICKS, PET_FLEES_TO_WITHIN, PET_HEAD_TURN, PET_LANDS_BESIDE,
    PET_NEVER_FIGHTS, PET_NEVER_JOINS_AGAINST, PET_REPATH_TICKS, PET_WALKS_WITHIN,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::leash::Leashed;
use crate::entity::mob::life::hearing::liked_note_block;
use crate::entity::mob::life::pets::{self, Sitting};
use crate::entity::mob::net::network::MobNetState;
use crate::entity::mob::state::{LastAttack, LastHurt};
use crate::entity::systems::{BlockSource, LayeredBlocks};
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, BlockId};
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

/// Whether the pet `mob` does not fight `target`: its owner, or another pet of
/// its owner that did not just hurt the owner.
pub(super) fn spares(world: &World, mob: Entity, target: Entity) -> bool {
    pets::owns(world, target, mob)
        || pets::same_owner(world, mob, target) && !hurt_the_owner(world, mob, target)
}

/// Whether `target` is what last hurt the owner of `mob`, not long ago.
fn hurt_the_owner(world: &World, mob: Entity, target: Entity) -> bool {
    let now = world.resource::<TickCounter>().current;
    pets::present_owner(world, mob)
        .and_then(|owner| world.get::<LastHurt>(owner))
        .is_some_and(|hurt| {
            hurt.attacker == Some(target)
                && now.saturating_sub(hurt.tick) <= HURT_BY_TARGET_MEMORY_TICKS
        })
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

/// Whether a pet may teleport into the block `cell`: a block under it carries
/// it, and nothing solid or liquid is in it and over it. What hurts (fire,
/// cobweb, a wither rose, magma) keeps no pet away, a cactus and powder snow
/// carry none.
pub(in crate::entity::mob) fn lands_in(
    blocks: &impl LayeredBlocks,
    registry: &BlockRegistry,
    cell: IVec3,
) -> bool {
    let entry = |cell| {
        blocks
            .block_at(cell)
            .and_then(|state| registry.get_by_runtime_id(state))
    };
    // An unloaded block is no place.
    let free = |cell| {
        entry(cell).is_some_and(|block: &BlockEntry| {
            let id = block.block_id();
            // Water stands in the second layer of what it floods.
            let wet = [blocks.block_at(cell), blocks.second_layer_at(cell)]
                .into_iter()
                .flatten()
                .any(|state| registry.liquid_state(state).is_some());
            !wet && (!block.data.blocks_motion || id == BlockId::POWDER_SNOW)
                && !matches!(
                    id,
                    BlockId::CAMPFIRE | BlockId::SOUL_CAMPFIRE | BlockId::STRUCTURE_VOID
                )
        })
    };
    let carries = |block: &BlockEntry| match block.block_id() {
        BlockId::CAMPFIRE | BlockId::SOUL_CAMPFIRE => true,
        BlockId::CACTUS | BlockId::POWDER_SNOW => false,
        _ => block.data.blocks_motion,
    };
    entry(cell - IVec3::Y).is_some_and(carries) && free(cell) && free(cell + IVec3::Y)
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

    /// Whether the pet sits or rides something, so that it neither walks nor
    /// teleports to its owner.
    fn stays(&self) -> bool {
        self.sitting() || crate::entity::riding::mount_of(self.world, self.entity).is_some()
    }

    /// Whether the pet is on a lead: it walks to its owner as far as that
    /// reaches, and never teleports.
    fn on_lead(&self) -> bool {
        self.config::<Leashed>().is_some()
    }

    /// Whether the pet stays or is on a lead, so that it does not go about its
    /// other errands.
    pub(super) fn held_back(&self) -> bool {
        self.stays() || self.on_lead()
    }

    /// The owner's feet and eyes while the owner is there to be followed.
    pub(super) fn owner(&self) -> Option<(DVec3, DVec3)> {
        let owner = pets::present_owner(self.world, self.entity)?;
        let eye = self.world.get::<Position>(owner)?.0;
        Some((eye - DVec3::Y * PLAYER_EYE_HEIGHT, eye))
    }

    /// A place `ring` blocks from the owner's cell on x or z, on the owner's
    /// level: any of the free ones, each as likely, a few hundredths off its
    /// middle. BDS found the only free place of 32 every time it looked.
    fn place_beside(&mut self, owner: DVec3, ring: i32) -> Option<DVec3> {
        let origin = (owner + DVec3::Y * 1.0e-3).floor().as_ivec3();
        let world = self.world;
        let registry = world.registry();
        let mut found = None;
        let mut free = 0;
        for x in -ring..=ring {
            for z in -ring..=ring {
                if x.abs().max(z.abs()) != ring {
                    continue;
                }
                let cell = origin + IVec3::new(x, 0, z);
                if lands_in(world, registry, cell) {
                    free += 1;
                    if self.rng.gen_range(0..free) == 0 {
                        found = Some(cell);
                    }
                }
            }
        }
        let off = PET_LANDS_BESIDE;
        found.map(|cell| {
            cell.as_dvec3()
                + DVec3::new(
                    0.5 + self.rng.gen_range(-off..off),
                    0.0,
                    0.5 + self.rng.gen_range(-off..off),
                )
        })
    }

    // ----- behavior.follow_owner -----

    pub(super) fn follow_owner_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<FollowOwnerGoal>() else {
            return false;
        };
        let Some((feet, _)) = self.owner().filter(|_| !self.stays()) else {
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
        !self.stays()
            && !self.heeds_note_block(goal)
            && self.owner().is_some_and(|(feet, _)| {
                // Close enough, it still walks its way to the end.
                feet.distance(self.body.feet) > goal.stop_distance || !self.nav.is_done()
            })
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
        if feet.distance(self.body.feet) <= goal.stop_distance {
            return;
        }
        self.states.owner.repath = PET_REPATH_TICKS;
        let cells = feet.floor() - self.body.feet.floor();
        let there = cells.length() <= PET_WALKS_WITHIN && self.path_toward(feet);
        if there {
            self.follow_staged(goal.speed_multiplier);
        } else if !goal.can_teleport {
            self.repath_toward(feet, goal.speed_multiplier);
        } else if !self.on_lead()
            && let Some(place) = self.place_beside(feet, goal.teleport_ring)
        {
            self.teleport(place);
        }
    }

    /// Teleport `ring` blocks beside `player`'s feet, if there is a place.
    pub(super) fn teleport_beside(&mut self, player: DVec3, ring: i32) {
        if let Some(place) = self.place_beside(player, ring) {
            self.teleport(place);
        }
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
        if self.tick < self.states.owner.teleport_ready {
            return false;
        }
        // The cooldown is that of the look: it runs whatever comes of it.
        self.states.owner.teleport_ready = self.tick + goal.cooldown_ticks;
        if self.held_back() {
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
        self.states.owner.landing = self.place_beside(feet, PET_FLEES_TO_WITHIN);
        self.states.owner.landing.is_some()
    }

    pub(super) fn teleport_to_owner_start(&mut self) {
        if let Some(place) = self.states.owner.landing.take() {
            self.teleport(place);
        }
    }

    // ----- behavior.owner_hurt_by_target / owner_hurt_target -----

    /// Whether a pet takes the side of its owner against `target`, one of
    /// `spared` excepted.
    fn may_fight_for_owner(&self, target: Entity, spared: &[ActorType]) -> bool {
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
        !kind.is_some_and(|kind| spared.contains(&kind))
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
            && self.may_fight_for_owner(attacker, &PET_NEVER_FIGHTS)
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
            && self.may_fight_for_owner(hit.target, &PET_NEVER_JOINS_AGAINST)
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
