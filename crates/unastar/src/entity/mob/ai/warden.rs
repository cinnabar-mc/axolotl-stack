//! The warden's goals: it comes out of the ground, roars at whom it is angry
//! at and then hunts it, strikes with a sonic boom from afar, looks where it
//! was disturbed, sniffs for players, and digs itself in again when it has had
//! its peace.
//!
//! It sees nobody. Whom it hunts and where it looks comes from
//! [`suspicion`], fed by what it hears, smells, touches and is
//! hurt by; its hunt needs no line of sight ([`GoalContext::hunts_blind`]).
//!
//! Durations, ranges, damage and sounds are the definition's; the rest is
//! measured on BDS 1.26.71 (`measured/mobs/warden.json`,
//! `docs/research/warden-bds-1.26.71.md`):
//!
//! - Every goal that stands still lasts a tick longer than its duration.
//! - Emerging, digging, roaring and sniffing are silent: clients sound them by
//!   the flag.
//! - It breaks its roar off when it is no longer angry enough.
//! - The first boom comes [`FIRST_BOOM_TICKS`] after it takes a target, each
//!   time it takes one, and no sooner than [`MELEE_PAUSE_TICKS`] after a blow. It goes through walls,
//!   armour and shields.
//! - It smells players and mobs, one within the near radius angers it, also
//!   when something interrupts it. Any other it goes to look for.
//! - It walks to the very place it looks for, however long that takes, and so
//!   into a player who stands still, which angers it more.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use rand::Rng;
use unastar_data::actor_components::body::ActorDamageCause;

use super::goals::{Goal, GoalContext};
use super::targeting::Candidate;
use crate::entity::components::PlayerState;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::combat::Hit;
use crate::entity::mob::combat::enchant::{self, WeaponHit};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::components::warden::{
    AngerConfig, DigGoal, EmergeGoal, InvestigateGoal, RoarGoal, SniffGoal, SonicBoomGoal,
};
use crate::entity::mob::constants::KNOCKBACK_VERTICAL;
use crate::entity::mob::life::suspicion::{self, Provocation, Suspicion};
use crate::entity::mob::net::sound::{body_centre, level_event_generic};
use crate::entity::mob::state::Dead;

/// Ticks from a new target to the first boom, and from a blow to the next.
const FIRST_BOOM_TICKS: u64 = 200;
const MELEE_PAUSE_TICKS: u64 = 100;
/// How far it goes at once to a noise or a target at least as far off as the first of
/// these that no path search finds a way to (it looks `PATH_MAX_RANGE` far on every
/// axis): the first it finds a way for.
const STAGES: [f64; 3] = [14.0, 9.0, 5.0];
/// Degrees it turns its head a tick.
const HEAD_TURN: f32 = 30.0;
/// The boom shows at every block of its way and at this many beyond, each a
/// `LevelEventGeneric` with the place.
const BOOM_BEYOND: u32 = 6;
const BOOM_EVENT: i32 = 2039;
/// The boom goes for this far below the eye.
const BELOW_EYE: f64 = 0.1;
/// How much lower the eye of a sneaking player is.
const SNEAK_DROP: f64 = 0.35;

/// Runtime state of the goals. Only one of those that stand still runs at a
/// time.
#[derive(Debug, Default)]
pub struct WardenState {
    /// The tick the running goal started.
    began: u64,
    /// It came out of the ground: it does so once.
    emerged: bool,
    roars_at: Option<Entity>,
    /// The target [`Self::next_boom`] was set for; nobody after
    /// [`Self::target_changed`].
    booms_at: Option<Entity>,
    next_boom: u64,
    next_sniff: u64,
    /// The noise it looks for.
    looks_for: Option<DVec3>,
    /// Where it set out for a part of the way there.
    stage_from: Option<DVec3>,
}

impl WardenState {
    /// It lost its target or took one. The first boom waits anew, also for
    /// somebody it hunted before: a player who came back after its death.
    pub(super) fn target_changed(&mut self) {
        self.booms_at = None;
    }
}

/// What a goal does to the world, once every mob has thought.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WardenWork {
    /// It roars at somebody, which makes it angrier.
    Roared(Entity),
    /// It smelled somebody, `near` or not.
    Smelled {
        actor: Entity,
        near: bool,
    },
    /// It looked where the noise was.
    Looked,
    Boom(Entity),
    /// It is in the ground.
    Gone,
}

/// The specs of the goals of this file.
pub(super) fn goal_specs(mob: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let authored = [
        (
            Goal::Emerge,
            mob.get::<EmergeGoal>().map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::Dig,
            mob.get::<DigGoal>().map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::Roar,
            mob.get::<RoarGoal>().map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::SonicBoom,
            mob.get::<SonicBoomGoal>().map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::Investigate,
            mob.get::<InvestigateGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::Sniff,
            mob.get::<SniffGoal>().map(|g| (g.priority, g.controls)),
        ),
    ];
    out.extend(authored.into_iter().filter_map(|(goal, authored)| {
        let (priority, controls) = authored?;
        Some(GoalSpec {
            id: goal.id(),
            kind: GoalKind::Normal,
            priority,
            controls,
        })
    }));
}

/// Whether `to` is less than `across` blocks from `from`, and at most `up` up
/// or down.
fn within(from: DVec3, to: DVec3, (across, up): (f64, f64)) -> bool {
    let apart = to - from;
    apart.with_y(0.0).length_squared() < across * across && apart.y.abs() <= up
}

impl GoalContext<'_> {
    /// Whether the mob hunts by what it hears: it follows and hits a target it
    /// does not see.
    pub(super) fn hunts_blind(&self) -> bool {
        self.config::<AngerConfig>().is_some()
    }

    fn suspicion(&self) -> Option<&Suspicion> {
        self.config::<Suspicion>()
    }

    fn warden_target(&self) -> Option<Candidate> {
        Candidate::of(self.world, self.states.targets.target?)
    }

    /// Ticks the running goal has run.
    fn warden_clock(&self) -> u64 {
        self.tick.saturating_sub(self.states.warden.began)
    }

    /// Stand still and show `flag`.
    fn warden_pose(&mut self, flag: u32) {
        self.states.warden.began = self.tick;
        self.nav.stop(self.movement);
        self.effects.flags.push((flag, true));
    }

    pub(super) fn emerge_can_start(&self) -> bool {
        self.config::<EmergeGoal>().is_some() && !self.states.warden.emerged
    }

    pub(super) fn emerge_can_continue(&self) -> bool {
        self.config::<EmergeGoal>()
            .is_some_and(|goal| self.warden_clock() <= goal.ticks)
    }

    pub(super) fn emerge_start(&mut self) {
        self.states.warden.emerged = true;
        self.warden_pose(actor_flags::EMERGING);
    }

    pub(super) fn emerge_stop(&mut self) {
        self.effects.flags.push((actor_flags::EMERGING, false));
        let done = self
            .config::<EmergeGoal>()
            .and_then(|goal| goal.on_done.clone());
        self.effects.events.extend(done);
    }

    pub(super) fn dig_can_start(&self) -> bool {
        let Some(goal) = self.config::<DigGoal>() else {
            return false;
        };
        let undisturbed = self
            .suspicion()
            .is_some_and(|held| held.undisturbed_for(goal.idle_ticks, self.tick));
        let named = crate::command::context::name_tag(self.world, self.entity).is_some();
        let daylight = goal.digs_in_daylight
            && crate::world::clock::is_daytime(self.world)
            && !super::flee_sun::covered(self.world, self.body.feet.floor().as_ivec3());
        (undisturbed || daylight)
            && self.body.on_ground
            && self.states.targets.target.is_none()
            && (goal.when_named || !named)
            && suspicion::enemy(self.world, self.entity).is_none()
    }

    pub(super) fn dig_start(&mut self) {
        self.warden_pose(actor_flags::DIGGING);
        let begins = self
            .config::<DigGoal>()
            .and_then(|goal| goal.on_start.clone());
        self.effects.events.extend(begins);
    }

    pub(super) fn dig_tick(&mut self) {
        let ticks = self.config::<DigGoal>().map_or(0, |goal| goal.ticks);
        if self.warden_clock() == ticks + 1 {
            self.effects.warden.push(WardenWork::Gone);
        }
    }

    pub(super) fn dig_stop(&mut self) {
        self.effects.flags.push((actor_flags::DIGGING, false));
    }

    pub(super) fn roar_can_start(&mut self) -> bool {
        if self.config::<RoarGoal>().is_none() || self.states.targets.target.is_some() {
            return false;
        }
        self.states.warden.roars_at = suspicion::enemy(self.world, self.entity);
        self.states.warden.roars_at.is_some()
    }

    pub(super) fn roar_can_continue(&self) -> bool {
        let lasts = self
            .config::<RoarGoal>()
            .is_some_and(|goal| self.warden_clock() <= goal.ticks);
        lasts
            && self
                .states
                .warden
                .roars_at
                .is_some_and(|enemy| suspicion::is_enemy(self.world, self.entity, enemy))
    }

    pub(super) fn roar_start(&mut self) {
        self.warden_pose(actor_flags::ROARING);
    }

    pub(super) fn roar_tick(&mut self) {
        let enemy = self
            .states
            .warden
            .roars_at
            .and_then(|enemy| Candidate::of(self.world, enemy));
        if let Some(enemy) = enemy {
            self.look.look_at(enemy.eye, HEAD_TURN);
        }
    }

    /// After a whole roar it is angrier, and the hunt begins.
    pub(super) fn roar_stop(&mut self) {
        self.effects.flags.push((actor_flags::ROARING, false));
        let whole = self
            .config::<RoarGoal>()
            .is_some_and(|goal| self.warden_clock() > goal.ticks);
        let enemy = self.states.warden.roars_at.take();
        if whole
            && let Some(enemy) =
                enemy.filter(|&enemy| suspicion::is_enemy(self.world, self.entity, enemy))
        {
            self.set_target(Some(enemy));
            self.effects.warden.push(WardenWork::Roared(enemy));
        }
    }

    /// The mob hit somebody: its next boom waits.
    pub(super) fn postpone_boom(&mut self) {
        let next = self.tick + MELEE_PAUSE_TICKS;
        let warden = &mut self.states.warden;
        warden.next_boom = warden.next_boom.max(next);
    }

    pub(super) fn boom_can_start(&mut self) -> bool {
        let Some(range) = self.config::<SonicBoomGoal>().map(|goal| goal.range) else {
            return false;
        };
        let Some(target) = self.warden_target() else {
            return false;
        };
        let warden = &mut self.states.warden;
        if warden.booms_at != Some(target.entity) {
            warden.booms_at = Some(target.entity);
            warden.next_boom = self.tick + FIRST_BOOM_TICKS;
        }
        // A player's place is its eye's.
        self.tick >= self.states.warden.next_boom && within(self.body.feet, target.pos, range)
    }

    pub(super) fn boom_can_continue(&self) -> bool {
        self.warden_target().is_some_and(|target| {
            self.config::<SonicBoomGoal>().is_some_and(|goal| {
                self.warden_clock() <= goal.ticks && within(self.body.feet, target.pos, goal.range)
            })
        })
    }

    pub(super) fn boom_start(&mut self) {
        self.warden_pose(actor_flags::SONIC_BOOM);
        let sound = self
            .config::<SonicBoomGoal>()
            .map(|goal| Arc::clone(&goal.charge_sound));
        self.effects.sounds.extend(sound);
    }

    pub(super) fn boom_tick(&mut self) {
        let (Some(goal), Some(target)) = (self.config::<SonicBoomGoal>(), self.warden_target())
        else {
            return;
        };
        self.look.look_at(target.eye, HEAD_TURN);
        if self.warden_clock() == goal.strike_after + 1 {
            self.effects.sounds.push(Arc::clone(&goal.attack_sound));
            self.effects.warden.push(WardenWork::Boom(target.entity));
        }
    }

    pub(super) fn boom_stop(&mut self) {
        self.effects.flags.push((actor_flags::SONIC_BOOM, false));
        let pause = self
            .config::<SonicBoomGoal>()
            .map_or(0, |goal| goal.cooldown);
        self.states.warden.next_boom = self.tick + pause + 1;
    }

    fn noise(&self) -> Option<DVec3> {
        self.suspicion()?.place()
    }

    /// Prepare a path for a part of the way to `point`, to which a search just
    /// found none: it may be farther than a search goes. Nearer than the first
    /// stage there is no part of the way to go, and a search nobody made says
    /// nothing.
    pub(super) fn path_part_way(&mut self, point: DVec3) -> bool {
        let feet = self.body.feet;
        let way = (point - feet).with_y(0.0);
        if self.search_refused() || way.length() < STAGES[0] {
            return false;
        }
        let along = way.normalize_or_zero();
        for stage in STAGES {
            if self.path_toward((feet + along * stage).with_y(point.y)) {
                return true;
            }
            if self.search_refused() {
                return false;
            }
        }
        false
    }

    pub(super) fn investigate_can_start(&mut self) -> bool {
        if self.config::<InvestigateGoal>().is_none() || self.states.targets.target.is_some() {
            return false;
        }
        let Some(noise) = self.noise() else {
            return false;
        };
        self.states.warden.looks_for = Some(noise);
        let whole = self.path_toward(noise);
        let part = !whole && self.path_part_way(noise);
        self.states.warden.stage_from = part.then_some(self.body.feet);
        if whole || part {
            return true;
        }
        if !self.search_refused() {
            // No way there: it is not drawn to it for ever.
            self.effects.warden.push(WardenWork::Looked);
        }
        false
    }

    pub(super) fn investigate_can_continue(&self) -> bool {
        // A new noise is a new goal.
        !self.nav.is_done()
            && self.states.targets.target.is_none()
            && self.noise() == self.states.warden.looks_for
    }

    pub(super) fn investigate_start(&mut self) {
        let speed = self
            .config::<InvestigateGoal>()
            .map_or(1.0, |goal| goal.speed_multiplier);
        self.follow_staged(speed);
    }

    pub(super) fn investigate_tick(&mut self) {
        if let Some(noise) = self.states.warden.looks_for {
            self.look
                .look_at(noise + DVec3::Y * self.body.height, HEAD_TURN);
        }
    }

    pub(super) fn investigate_stop(&mut self) {
        self.nav.stop(self.movement);
        // It got there, or as near as it could; else the noise still draws it,
        // as it does after a part of the way.
        let feet = self.body.feet;
        let stage = self.states.warden.stage_from.take();
        if stage.is_some_and(|from| from.distance_squared(feet) > 1.0) {
            return;
        }
        if self.noise() == self.states.warden.looks_for.take() {
            self.effects.warden.push(WardenWork::Looked);
        }
    }

    /// Whom it smells: the nearest player or, with none about, mob it could be
    /// angry at whose box is within `radius` of its own on every axis.
    fn smelled(&self, radius: f64) -> Option<Candidate> {
        let feet = self.body.feet;
        let reach = self.aabb().inflate(DVec3::splat(radius));
        // The corners of that box are farther off than its sides.
        let players = self
            .nearby
            .players_within(feet, (radius + self.body.height) * 2.0)
            .map(|player| player.entity);
        let nearest = |actors: &mut dyn Iterator<Item = Entity>| {
            actors
                .filter_map(|actor| Candidate::of(self.world, actor))
                .filter(|other| {
                    reach.intersects(&other.aabb)
                        && suspicion::can_suspect(self.world, self.entity, other.entity)
                })
                .min_by(|a, b| {
                    let distance = |other: &Candidate| other.feet().distance_squared(feet);
                    distance(a).total_cmp(&distance(b))
                })
        };
        nearest(&mut { players }).or_else(|| {
            let mobs = self.nearby.mobs_in(reach).map(|mob| mob.entity);
            nearest(&mut { mobs })
        })
    }

    pub(super) fn sniff_can_start(&self) -> bool {
        let Some(goal) = self.config::<SniffGoal>() else {
            return false;
        };
        self.tick >= self.states.warden.next_sniff
            && self.states.targets.target.is_none()
            && self.noise().is_none()
            && self.smelled(goal.radius).is_some()
    }

    pub(super) fn sniff_can_continue(&self) -> bool {
        self.config::<SniffGoal>()
            .is_some_and(|goal| self.warden_clock() <= goal.ticks)
    }

    pub(super) fn sniff_start(&mut self) {
        self.warden_pose(actor_flags::SNIFFING);
    }

    pub(super) fn sniff_stop(&mut self) {
        self.effects.flags.push((actor_flags::SNIFFING, false));
        let Some(&goal) = self.config::<SniffGoal>() else {
            return;
        };
        let (min, max) = goal.cooldown;
        self.states.warden.next_sniff = self.tick + self.rng.gen_range(min..=max.max(min));
        if let Some(smelled) = self.smelled(goal.radius) {
            self.effects.warden.push(WardenWork::Smelled {
                actor: smelled.entity,
                near: goal.is_near(self.body.feet, smelled.pos),
            });
        }
    }
}

/// Do what a goal of `mob` asked for.
pub(super) fn finish(world: &mut World, mob: Entity, work: WardenWork) {
    if world.get_entity(mob).is_err() || world.get::<Dead>(mob).is_some() {
        return;
    }
    let amounts = world
        .get::<AngerConfig>(mob)
        .map(|config| (config.annoyingness, config.angry_boost));
    match work {
        WardenWork::Roared(enemy) => {
            if let Some((_, boost)) = amounts {
                suspicion::provoke(world, mob, enemy, boost, Provocation::Combat);
            }
        }
        WardenWork::Smelled { actor, near } => {
            if let Some((annoyingness, _)) = amounts.filter(|_| near) {
                suspicion::provoke(world, mob, actor, annoyingness, Provocation::Sensed);
            }
            if let Some(smelled) = Candidate::of(world, actor) {
                suspicion::disturb(world, mob, smelled.feet());
            }
        }
        WardenWork::Looked => suspicion::settle(world, mob),
        WardenWork::Boom(target) => boom(world, mob, target),
        WardenWork::Gone => {
            world.despawn(mob);
        }
    }
}

/// The sonic boom of `mob` strikes `target`.
fn boom(world: &mut World, mob: Entity, target: Entity) {
    let (Some(goal), Some(chest), Some(struck)) = (
        world.get::<SonicBoomGoal>(mob).cloned(),
        body_centre(world, mob),
        Candidate::of(world, target),
    ) else {
        return;
    };
    let sneaking = world
        .get::<PlayerState>(target)
        .is_some_and(|state| state.sneaking);
    let below = BELOW_EYE + if sneaking { SNEAK_DROP } else { 0.0 };
    let way = struck.eye - DVec3::Y * below - chest;
    let along = way.normalize_or_zero();
    // At most the reach of the goal and a few blocks.
    for step in 1..=way.length().floor() as u32 + BOOM_BEYOND {
        let at = chest + along * f64::from(step);
        let place = zuri_nbt::tag::Compound::builder()
            .with_float("x", at.x as f32)
            .with_float("y", at.y as f32)
            .with_float("z", at.z as f32)
            .build();
        level_event_generic(world, at, BOOM_EVENT, place);
    }
    let hit = Hit {
        damage: goal.damage,
        cause: ActorDamageCause::SonicBoom,
        attacker: Some(mob),
        by_player: false,
        knockback_from: Some(chest),
        knockback_power: KnockbackPower::DEFAULT,
    };
    // Its own push comes after that of every hit. Across it is the same however
    // steep the way is.
    let boom = WeaponHit {
        extra_knockback: Some(KnockbackPower {
            horizontal: goal.knockback_across,
            vertical: goal.knockback_up * along.y * KNOCKBACK_VERTICAL,
            vertical_cap: goal.knockback_cap,
            ..KnockbackPower::DEFAULT
        }),
        ignores_shield: true,
        ..WeaponHit::default()
    };
    enchant::deal(world, target, hit, boom);
}
