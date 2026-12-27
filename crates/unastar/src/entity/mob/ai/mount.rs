//! The goals of mounts and of mobs that want one.
//!
//! - `minecraft:behavior.mount_pathing`: a mob whose rider has a target takes
//!   it there. The mount's own goals go on as usual; this one only runs when
//!   none of a better priority moves it (a hostile spider's own attack does).
//! - `minecraft:behavior.find_mount`: a mob (the baby zombie jockeys) looks
//!   for the nearest mob it may ride, walks to it and mounts. A player's
//!   shoulders are looked for the same way: a pet only wants its owner's
//!   (provisional), and only while they are steady (`entity::riding::shoulders`).
//! - `minecraft:behavior.controlled_by_player`: a rider holding a steering
//!   item turns the mount toward its view, by the authored share and limit,
//!   and the mount walks ahead at its own speed times the authored
//!   multiplier, more while boosted (`entity::riding::steer`). The client
//!   reports nothing the server takes but the view: speed, steps and falls
//!   are the mob's.
//!
//! A rider's own goals keep running (it aims, shoots and bites), but the
//! mount does the walking.

use bevy_ecs::prelude::Entity;
use glam::DVec3;

use super::control::{Body, MoveControl, travel, wrap_degrees};
use super::goals::GoalContext;
use super::targeting::Candidate;
use crate::entity::components::{Player, Rotation};
use crate::entity::mob::components::riding::{
    FindMountGoal, MountPathingGoal, PlayerSteeredGoal, SteeringItems,
};
use crate::entity::mob::constants::MOVE_SPEED_RAMP;
use crate::entity::mob::events::held_item;
use crate::entity::mob::state::AttackTarget;
use crate::entity::riding::place::facing;
use crate::entity::riding::steer::boost_factor;
use crate::entity::riding::{can_ride, mount_of, riders_of, shoulders};

/// Ticks between two paths to a rider's target or to a wanted mount.
/// Provisional: the interval of the other goals that follow an actor.
const REPATH_TICKS: u64 = 10;
/// Ticks between two searches for a mount; each counts as one attempt of
/// `max_failed_attempts`. Provisional.
const SEARCH_TICKS: u64 = 20;
/// Mounts one search tries a path to, nearest first.
const MOUNTS_TRIED: usize = 4;
/// Headway per tick below which a steered mount counts as blocked.
const BLOCKED_HEADWAY: f64 = 1.0e-3;

/// Runtime state of the goals of this module.
#[derive(Debug, Default)]
pub struct MountState {
    /// No path before this tick.
    next_path: u64,
    /// The mount `find_mount` walks to, and the ticks until it sets off.
    wanted: Option<Entity>,
    wait: u32,
    next_search: u64,
    failed: u32,
    /// How the rider steers this tick.
    pub(super) steer: Option<Steer>,
    /// The driver's keys this tick (`super::ride_tamed`).
    pub(super) drive: Option<super::ride_tamed::Drive>,
    /// The same of a mount that floats (`super::soar`).
    pub(super) soar: Option<super::soar::Soar>,
    /// The last tick a wild mount ran with its rider, and for how many in a
    /// row (`super::ride_tamed`).
    pub(super) ran: (u64, u32),
    /// Its driver is silent this tick: it stands still.
    pub(super) waits: bool,
    /// The speed it goes on with, and the last tick it stood still.
    pub(super) held: Option<(u64, DVec3)>,
}

impl MountState {
    /// What of `velocity` a driven mount has at `tick`: nothing while its driver
    /// is silent, and with the next input what it had before. On the ground it
    /// goes on pressing down, or it would lose its footing.
    pub(super) fn heeds(&mut self, velocity: DVec3, tick: u64, on_ground: bool) -> (DVec3, bool) {
        let held = self
            .held
            .take()
            .filter(|(last, _)| last + 1 == tick)
            .map_or(velocity, |(_, held)| held);
        if !std::mem::take(&mut self.waits) {
            return (held, false);
        }
        self.held = Some((tick, held));
        let weight = if on_ground { velocity.y.min(0.0) } else { 0.0 };
        (DVec3::Y * weight, true)
    }
}

/// One tick of steering.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Steer {
    /// The body yaw after this tick's turn.
    pub yaw: f32,
    /// Factor on the mount's movement speed.
    pub speed_multiplier: f32,
}

impl Steer {
    /// Walk ahead: the speed ramps up like the walking control's, and a mount
    /// a block stops jumps (provisional; it keeps a one-block step passable).
    pub(super) fn travel(
        &self,
        body: &Body,
        movement: &mut MoveControl,
        jump: bool,
        jump_power: f32,
        block_friction: f64,
        velocity: DVec3,
    ) -> DVec3 {
        let target = body.movement * self.speed_multiplier;
        let blocked = body.on_ground
            && target > 0.0
            && movement.speed >= target / 2.0
            && velocity.dot(facing(self.yaw)) < BLOCKED_HEADWAY;
        movement.wanted = None;
        movement.speed = (movement.speed + MOVE_SPEED_RAMP * target).min(target);
        travel(
            body,
            movement,
            jump || blocked,
            false,
            jump_power,
            self.yaw,
            block_friction,
            velocity,
        )
    }
}

impl GoalContext<'_> {
    // --- behavior.mount_pathing ---

    /// The living target of the first rider that has one.
    fn riders_target(&self) -> Option<Candidate> {
        riders_of(self.world, self.entity)
            .iter()
            .filter_map(|rider| self.world.get::<AttackTarget>(*rider))
            .find_map(|target| Candidate::of(self.world, target.0))
    }

    /// Whether `target` is farther than the goal wants to be from it.
    fn far_from(&self, target: &Candidate, distance: f32) -> bool {
        self.body.feet.distance(target.feet()) > f64::from(distance)
    }

    /// A path to `target`, at most once every [`REPATH_TICKS`].
    fn mount_path(&mut self, target: &Candidate) -> bool {
        if self.tick < self.states.mount.next_path {
            return false;
        }
        self.states.mount.next_path = self.tick + REPATH_TICKS;
        self.chase_path_toward(target.feet())
    }

    pub(super) fn mount_pathing_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<MountPathingGoal>() else {
            return false;
        };
        let distance = goal.target_distance;
        self.riders_target()
            .is_some_and(|target| self.far_from(&target, distance) && self.mount_path(&target))
    }

    pub(super) fn mount_pathing_start(&mut self) {
        let speed = self
            .config::<MountPathingGoal>()
            .map_or(1.0, |goal| goal.speed_multiplier);
        self.follow_staged(speed);
    }

    pub(super) fn mount_pathing_can_continue(&self) -> bool {
        self.config::<MountPathingGoal>().is_some_and(|goal| {
            self.riders_target().is_some() && (goal.track_target || !self.nav.is_done())
        })
    }

    pub(super) fn mount_pathing_tick(&mut self) {
        let (Some(goal), Some(target)) = (self.config::<MountPathingGoal>(), self.riders_target())
        else {
            return;
        };
        if !self.far_from(&target, goal.target_distance) {
            self.nav.stop(self.movement);
        } else if goal.track_target && self.mount_path(&target) {
            self.follow_staged(goal.speed_multiplier);
        }
    }

    // --- behavior.find_mount ---

    pub(super) fn find_mount_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<FindMountGoal>() else {
            return false;
        };
        let state = &self.states.mount;
        if self.tick < state.next_search
            || goal
                .max_failed_attempts
                .is_some_and(|most| state.failed >= most)
            || (goal.target_needed && self.states.targets.target.is_none())
            || mount_of(self.world, self.entity).is_some()
        {
            return false;
        }
        self.states.mount.next_search = self.tick + SEARCH_TICKS;
        let radius = f64::from(goal.within_radius);
        let feet = self.body.feet;
        let mut mounts: Vec<(f64, Entity, DVec3)> = self
            .nearby
            .mobs_in(self.aabb().inflate(DVec3::splat(radius)))
            .map(|mob| (mob.feet.distance(feet), mob.entity, mob.feet))
            .chain(
                self.nearby
                    .players_within(feet, radius)
                    .filter(|player| shoulders::invites(self.world, player.entity, self.entity))
                    .map(|player| (player.feet.distance(feet), player.entity, player.feet)),
            )
            .filter(|(distance, mount, _)| {
                *distance <= radius && can_ride(self.world, self.entity, *mount).is_ok()
            })
            .collect();
        mounts.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.states.mount.wanted = mounts
            .into_iter()
            .take(MOUNTS_TRIED)
            .find(|(_, _, at)| self.path_to_mount(goal, *at))
            .map(|(_, mount, _)| mount);
        if self.states.mount.wanted.is_none() {
            self.states.mount.failed += 1;
            return false;
        }
        true
    }

    /// A path to a mount at `feet`, dry when the goal wants it so.
    fn path_to_mount(&mut self, goal: &FindMountGoal, feet: DVec3) -> bool {
        let policy = self.policy;
        self.policy.avoid_water |= goal.avoid_water;
        let found = self.path_to(feet);
        self.policy = policy;
        found
    }

    pub(super) fn find_mount_start(&mut self) {
        self.states.mount.wait = self
            .config::<FindMountGoal>()
            .map_or(0, |goal| goal.start_delay);
        self.nav.stop(self.movement);
    }

    pub(super) fn find_mount_can_continue(&self) -> bool {
        self.config::<FindMountGoal>().is_some()
            && mount_of(self.world, self.entity).is_none()
            && self
                .states
                .mount
                .wanted
                .is_some_and(|mount| can_ride(self.world, self.entity, mount).is_ok())
    }

    pub(super) fn find_mount_tick(&mut self) {
        if self.states.mount.wait > 0 {
            self.states.mount.wait -= 1;
            return;
        }
        let (Some(goal), Some(mount)) = (
            self.config::<FindMountGoal>(),
            self.states
                .mount
                .wanted
                .and_then(|mount| Candidate::of(self.world, mount)),
        ) else {
            return;
        };
        let width = mount.aabb.max.x - mount.aabb.min.x;
        // Provisional: a mob's attack distance by the two widths.
        let reach = goal.mount_distance.map_or_else(
            || ((2.0 * self.body.width).powi(2) + width).sqrt(),
            f64::from,
        );
        if self.body.feet.distance(mount.feet()) <= reach {
            self.effects.mount = Some(mount.entity);
        } else if (self.nav.is_done() || self.tick >= self.states.mount.next_path)
            && self.path_to_mount(goal, mount.feet())
        {
            self.states.mount.next_path = self.tick + REPATH_TICKS;
            self.follow_staged(1.0);
        }
    }

    pub(super) fn find_mount_stop(&mut self) {
        self.states.mount.wanted = None;
        self.nav.stop(self.movement);
    }

    // --- behavior.controlled_by_player ---

    /// The player that steers: any rider holding a steering item, whichever
    /// its seat (the published rule for this goal).
    fn steering_player(&self) -> Option<Entity> {
        let items = self.config::<SteeringItems>()?;
        riders_of(self.world, self.entity)
            .iter()
            .copied()
            .filter(|rider| self.world.get::<Player>(*rider).is_some())
            .find(|rider| {
                held_item(self.world, *rider).is_some_and(|stack| {
                    items
                        .0
                        .iter()
                        .any(|item| item.matches(stack.item_id(), stack.damage))
                })
            })
    }

    pub(super) fn steered_can_start(&self) -> bool {
        self.config::<PlayerSteeredGoal>().is_some() && self.steering_player().is_some()
    }

    pub(super) fn steered_tick(&mut self) {
        let (Some(goal), Some(view)) = (
            self.config::<PlayerSteeredGoal>(),
            self.steering_player()
                .and_then(|player| self.world.get::<Rotation>(player)),
        ) else {
            return;
        };
        let turn = wrap_degrees(view.yaw - self.yaw) * goal.turn_share;
        self.states.mount.steer = Some(Steer {
            yaw: wrap_degrees(self.yaw + turn.clamp(-goal.turn_limit, goal.turn_limit)),
            speed_multiplier: goal.speed_multiplier
                * boost_factor(self.world, self.entity, self.tick),
        });
        self.nav.stop(self.movement);
    }
}
