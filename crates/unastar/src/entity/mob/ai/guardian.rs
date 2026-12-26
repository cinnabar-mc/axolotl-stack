//! The guardians: `minecraft:behavior.guardian_attack` and the elder's look
//! for players to curse.
//!
//! A guardian with a target stops, turns its eye to it and burns it with its
//! beam. Viewers draw the beam from the `TARGET` actor data the target goal
//! sets. `sound_delay_time` after the start they hear it (`ActorEvent`
//! guardian attack sound), and [`GuardianClass::beam_ticks`] later it hurts
//! (`mob::combat::beam`). The server looks along the beam on every tick: a
//! target behind a block, too near (`min_distance`, not for an elder) or gone
//! ends it unhurt, and the target is dropped, which puts the beam out.
//!
//! Provisional, no capture shows any of it: the times are the Minecraft Wiki's
//! and the order of things Java Edition's guardian. After a beam it hurt with
//! the mob rests for [`BEAM_REST_TICKS`] and swims off; it takes no target it
//! would be too near to.

use bevy_ecs::prelude::Entity;

use super::goals::GoalContext;
use super::targeting::Candidate;
use crate::entity::components::{EffectType, Effects, GameMode, Health};
use crate::entity::mob::combat::beam::BeamWork;
use crate::entity::mob::components::GuardianAttackGoal;
use crate::entity::mob::constants::{BEAM_REST_TICKS, CURSE_CHECK_TICKS, CURSE_LEVEL, CURSE_RANGE};
use crate::entity::mob::native::GuardianClass;
use crate::entity::mob::state::Dead;

/// Runtime state of the beam.
#[derive(Debug, Default)]
pub struct BeamState {
    /// Whom the running attack is aimed at, and its ticks so far.
    target: Option<Entity>,
    ticks: u32,
    /// The mob takes no new target before this tick.
    rest_until: u64,
    /// It swims off after a beam: `random_swim` starts without its draw.
    swims_off: bool,
}

impl BeamState {
    /// Whether the mob is at its beam. A guardian on land lies still meanwhile and hops
    /// again in the tick the beam hits (BDS 1.26.51, the captures of `technical.py
    /// meeting`, all eight scenes of the two kinds).
    pub(super) fn burns(&self) -> bool {
        self.target.is_some()
    }

    /// Whether the mob is due to swim off; asking uses it up.
    pub(super) fn take_swim_off(&mut self) -> bool {
        std::mem::take(&mut self.swims_off)
    }
}

impl GoalContext<'_> {
    /// The beam of a mob that has one.
    fn beam(&self) -> Option<(GuardianAttackGoal, GuardianClass)> {
        Some((
            *self.config::<GuardianAttackGoal>()?,
            self.archetype.native.guardian?,
        ))
    }

    /// Whether the mob still rests from its last beam.
    pub(super) fn beam_rests(&self) -> bool {
        self.tick < self.states.beam.rest_until
    }

    /// Whether `target` is too near for the mob's beam; never for a mob that
    /// has none.
    pub(super) fn too_near_for_beam(&self, target: &Candidate) -> bool {
        self.beam().is_some_and(|(goal, class)| {
            !class.elder && self.body.feet.distance(target.feet()) <= goal.min_distance
        })
    }

    fn beam_target(&self) -> Option<Candidate> {
        Candidate::of(self.world, self.states.targets.target?)
            .filter(|target| !self.too_near_for_beam(target))
    }

    pub(super) fn beam_can_start(&mut self) -> bool {
        self.beam().is_some() && self.beam_target().is_some()
    }

    pub(super) fn beam_can_continue(&mut self) -> bool {
        self.states.targets.target == self.states.beam.target && self.beam_can_start()
    }

    pub(super) fn beam_start(&mut self) {
        self.states.beam.target = self.states.targets.target;
        self.states.beam.ticks = 0;
        self.nav.stop(self.movement);
    }

    pub(super) fn beam_tick(&mut self) {
        let (Some((goal, class)), Some(target)) = (self.beam(), self.beam_target()) else {
            return;
        };
        self.nav.stop(self.movement);
        self.look
            .aim_at(target.eye, goal.y_max_head_rotation, goal.x_max_rotation);
        if !self.sees(&target) {
            self.set_target(None);
            return;
        }
        self.states.beam.ticks += 1;
        if self.states.beam.ticks == goal.sound_delay_ticks.max(1) {
            self.effects.beam.push(BeamWork::Sound);
        }
        if self.states.beam.ticks >= goal.sound_delay_ticks + class.beam_ticks {
            self.effects.beam.push(BeamWork::Hurt(target.entity));
            self.states.beam.rest_until = self.tick + BEAM_REST_TICKS;
            self.states.beam.swims_off = true;
            self.set_target(None);
        }
    }

    pub(super) fn beam_stop(&mut self) {
        let aimed_at = self.states.beam.target.take();
        // A dying mob keeps its target.
        let held = aimed_at.is_some() && self.states.targets.target == aimed_at;
        if held && self.world.get::<Dead>(self.entity).is_none() {
            self.set_target(None);
        }
    }

    /// An elder guardian curses the players around it that can be hurt and
    /// are not cursed yet, through any wall.
    pub(super) fn seek_cursed(&mut self) {
        if !self.on_interval(CURSE_CHECK_TICKS) {
            return;
        }
        let world = self.world;
        let spared = |player: Entity| {
            let safe = !world
                .get::<GameMode>(player)
                .copied()
                .unwrap_or_default()
                .allows_damage();
            let cursed = world
                .get::<Effects>(player)
                .and_then(|effects| effects.get(EffectType::MINING_FATIGUE))
                .is_some_and(|active| active.level >= CURSE_LEVEL);
            safe || cursed || world.get::<Health>(player).is_none_or(Health::is_dead)
        };
        let players = self.nearby.players_within(self.body.feet, CURSE_RANGE);
        self.effects.beam.extend(
            players
                .map(|player| player.entity)
                .filter(|&player| !spared(player))
                .map(BeamWork::Curse),
        );
    }
}
