//! The warden's goals: it comes out of the ground, roars at whom it is angry
//! at and then hunts it, strikes with a sonic boom from afar, looks where it
//! was disturbed, sniffs for players, and digs itself in again when it has had
//! its peace.
//!
//! It sees nobody. Whom it hunts and where it looks comes from
//! [`suspicion`], fed by what it hears, smells, touches and is
//! hurt by; its hunt needs no line of sight ([`GoalContext::hunts_blind`]).
//!
//! Durations, ranges, damage and sounds are the definition's. Not measured,
//! after Java Edition:
//!
//! - The roar is heard [`ROAR_SOUND_TICK`] ticks after it opens its mouth.
//! - The first boom comes [`FIRST_BOOM_TICKS`] after it takes a target, and no
//!   sooner than [`MELEE_PAUSE_TICKS`] after a blow. It goes through walls,
//!   armour and shields.
//! - It only sniffs when somebody is near enough to smell and nothing else
//!   drew its attention. A player close by angers it, any other it goes to look
//!   for.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use rand::Rng;
use unastar_data::actor_components::body::ActorDamageCause;

use super::goals::{Goal, GoalContext};
use super::targeting::Candidate;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::combat::Hit;
use crate::entity::mob::combat::enchant::{self, WeaponHit};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::components::warden::{
    AngerConfig, DigGoal, EmergeGoal, InvestigateGoal, RoarGoal, SniffGoal, SonicBoomGoal,
};
use crate::entity::mob::constants::{KNOCKBACK_HORIZONTAL, KNOCKBACK_VERTICAL_SCALE};
use crate::entity::mob::life::suspicion::{self, Provocation, Suspicion};
use crate::entity::mob::net::sound::{body_centre, particle};
use crate::entity::mob::state::Dead;

/// Ticks from the start of the roar to its sound.
const ROAR_SOUND_TICK: u64 = 25;
/// Ticks from a new target to the first boom, and from a blow to the next.
const FIRST_BOOM_TICKS: u64 = 200;
const MELEE_PAUSE_TICKS: u64 = 40;
/// Degrees it turns its head a tick.
const HEAD_TURN: f32 = 30.0;
/// The boom shows at every block of its way and this many beyond (Java
/// Edition's), by the particle of the vanilla resource pack.
const BOOM_BEYOND: f64 = 7.0;
const BOOM_PARTICLE: &str = "minecraft:sonic_explosion";

/// Runtime state of the goals. Only one of those that stand still runs at a
/// time.
#[derive(Debug, Default)]
pub struct WardenState {
    /// The tick the running goal started.
    began: u64,
    /// It came out of the ground: it does so once.
    emerged: bool,
    roars_at: Option<Entity>,
    /// The target [`Self::next_boom`] was set for.
    booms_at: Option<Entity>,
    next_boom: u64,
    next_sniff: u64,
    /// The noise it looks for.
    looks_for: Option<DVec3>,
}

/// What a goal does to the world, once every mob has thought.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WardenWork {
    /// It roars at somebody, which makes it angrier.
    Roared(Entity),
    /// It smelled a player, `near` or not.
    Smelled {
        player: Entity,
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

/// Whether `to` is within `across` blocks of `from`, and `up` up or down.
fn within(from: DVec3, to: DVec3, (across, up): (f64, f64)) -> bool {
    let apart = to - from;
    apart.with_y(0.0).length_squared() <= across * across && apart.y.abs() <= up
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
            .is_some_and(|goal| self.warden_clock() < goal.ticks)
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
        if self.warden_clock() == ticks {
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
            .is_some_and(|goal| self.warden_clock() < goal.ticks);
        lasts
            && self
                .states
                .warden
                .roars_at
                .is_some_and(|enemy| suspicion::can_suspect(self.world, self.entity, enemy))
    }

    pub(super) fn roar_start(&mut self) {
        self.warden_pose(actor_flags::ROARING);
        let work = self.states.warden.roars_at.map(WardenWork::Roared);
        self.effects.warden.extend(work);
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
        if self.warden_clock() == ROAR_SOUND_TICK {
            self.effects.sounds.push(Arc::from("roar"));
        }
    }

    /// After a whole roar the hunt begins.
    pub(super) fn roar_stop(&mut self) {
        self.effects.flags.push((actor_flags::ROARING, false));
        let whole = self
            .config::<RoarGoal>()
            .is_some_and(|goal| self.warden_clock() >= goal.ticks);
        let enemy = self.states.warden.roars_at.take();
        if whole
            && let Some(enemy) =
                enemy.filter(|&enemy| suspicion::can_suspect(self.world, self.entity, enemy))
        {
            self.set_target(Some(enemy));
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
        self.tick >= self.states.warden.next_boom && within(self.body.feet, target.feet(), range)
    }

    pub(super) fn boom_can_continue(&self) -> bool {
        self.warden_target().is_some()
            && self
                .config::<SonicBoomGoal>()
                .is_some_and(|goal| self.warden_clock() < goal.ticks)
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
        if self.warden_clock() == goal.strike_after {
            self.effects.sounds.push(Arc::clone(&goal.attack_sound));
            if within(self.body.feet, target.feet(), goal.range) {
                self.effects.warden.push(WardenWork::Boom(target.entity));
            }
        }
    }

    pub(super) fn boom_stop(&mut self) {
        self.effects.flags.push((actor_flags::SONIC_BOOM, false));
        let pause = self
            .config::<SonicBoomGoal>()
            .map_or(0, |goal| goal.cooldown);
        self.states.warden.next_boom = self.tick + pause;
    }

    fn noise(&self) -> Option<DVec3> {
        self.suspicion()?.place(self.tick)
    }

    pub(super) fn investigate_can_start(&mut self) -> bool {
        if self.config::<InvestigateGoal>().is_none() || self.states.targets.target.is_some() {
            return false;
        }
        let Some(noise) = self.noise() else {
            return false;
        };
        self.states.warden.looks_for = Some(noise);
        self.path_toward(noise)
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
        let radius = self
            .config::<InvestigateGoal>()
            .map_or(0.0, |goal| goal.radius);
        if let Some(noise) = self.states.warden.looks_for {
            self.look
                .look_at(noise + DVec3::Y * self.body.height, HEAD_TURN);
            if noise.distance(self.body.feet) <= radius {
                self.nav.stop(self.movement);
            }
        }
    }

    pub(super) fn investigate_stop(&mut self) {
        self.nav.stop(self.movement);
        // It got there, or as near as it could; else the noise still draws it.
        if self.noise() == self.states.warden.looks_for.take() {
            self.effects.warden.push(WardenWork::Looked);
        }
    }

    /// The nearest player it could be angry at within `radius`.
    fn smelled(&self, radius: f64) -> Option<(Entity, DVec3)> {
        let feet = self.body.feet;
        self.nearby
            .players_within(feet, radius)
            .filter(|player| {
                player.feet.distance_squared(feet) <= radius * radius
                    && suspicion::can_suspect(self.world, self.entity, player.entity)
            })
            .min_by(|a, b| {
                let distance = |at: DVec3| at.distance_squared(feet);
                distance(a.feet).total_cmp(&distance(b.feet))
            })
            .map(|player| (player.entity, player.feet))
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
            .is_some_and(|goal| self.warden_clock() < goal.ticks)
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
        if self.warden_clock() < goal.ticks {
            return;
        }
        if let Some((player, feet)) = self.smelled(goal.radius) {
            let near = within(self.body.feet, feet, goal.suspicion);
            self.effects
                .warden
                .push(WardenWork::Smelled { player, near });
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
        WardenWork::Smelled { player, near } => {
            if let Some((annoyingness, _)) = amounts.filter(|_| near) {
                suspicion::provoke(world, mob, player, annoyingness, Provocation::Sensed);
            }
            if let Some(smelled) = Candidate::of(world, player) {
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
    let way = struck.eye - chest;
    let along = way.normalize_or_zero();
    // At most the reach of the goal and a few blocks.
    let steps = (way.length().floor() + BOOM_BEYOND) as u32;
    for step in 1..steps {
        particle(world, chest + along * f64::from(step), BOOM_PARTICLE);
    }
    let hit = Hit {
        damage: goal.damage,
        cause: ActorDamageCause::SonicBoom,
        attacker: Some(mob),
        by_player: false,
        knockback_from: Some(chest),
        knockback_power: KnockbackPower {
            horizontal: goal.knockback_across * along.with_y(0.0).length() / KNOCKBACK_HORIZONTAL,
            vertical: goal.knockback_up * along.y.max(0.0) / KNOCKBACK_VERTICAL_SCALE,
            vertical_cap: goal.knockback_cap,
            retain: 1.0,
        },
    };
    let through = WeaponHit {
        ignores_shield: true,
        ..WeaponHit::default()
    };
    enchant::deal(world, target, hit, through);
}
