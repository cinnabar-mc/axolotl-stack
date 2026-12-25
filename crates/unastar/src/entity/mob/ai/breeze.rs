//! The breeze's goals: `behavior.fire_at_target`,
//! `behavior.jump_around_target` and `behavior.move_around_target`.
//!
//! They follow the published meaning of their fields; no breeze was swept.
//!
//! - **Fire.** With its target in range and before it, the mob stops, takes
//!   aim, shoots after `pre_shoot_delay` and stands `post_shoot_delay` more.
//!   A target that hid or left meanwhile is not shot at.
//! - **Jump.** It gathers itself for `prepare_jump_duration` and is thrown to
//!   a spot behind the target: at a random angle within half the spread of the
//!   target's back, at a random distance, on the nearest ground up or down. The
//!   launch is one of the authored angles, in random order, that lands there no
//!   faster than `max_jump_velocity` without meeting a block. One spot is tried
//!   a tick. A jump under way is not interrupted.
//! - **Move.** Farther from the target than `destination_position_range`, it
//!   walks to a spot of that range; nearer, and on about the same height, it
//!   backs away.
//!
//! Provisional: that nothing interrupts a jump, that the air does not slow a
//! jumping breeze (as in Java Edition; with the drag the authored 1.4 blocks a
//! tick would not carry it past a target 20 blocks off), and that the sounds are
//! sent. The box is not shrunk by `entity_bounding_box_scale` in flight.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use rand::Rng;
use rand::seq::SliceRandom;
use unastar_rules::filter::{BuiltinTest, Fact, Filter, FilterContext, FilterTest, Subject};

use super::control::{wrap_degrees, yaw_toward};
use super::goals::{Goal, GoalContext};
use super::sensing::{Sight, first_hit};
use super::targeting::Candidate;
use crate::entity::components::{Rotation, Velocity};
use crate::entity::mob::components::{
    FireAtTargetGoal, JumpAroundTargetGoal, MoveAroundTargetGoal, ShotPoint,
};
use crate::entity::mob::constants::{
    BREEZE_HEAD_TURN, BREEZE_INHALE_SOUND, BREEZE_JUMP_SOUND, BREEZE_LAND_SOUND,
    JUMP_TO_BLOCK_MAX_TICKS, LIVING_FRICTION_FACTOR, LIVING_GRAVITY, LIVING_VERTICAL_DRAG,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::state::LastHurt;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::{collides_with_blocks, living_block_friction, living_liquid};
use crate::registry::collision::Aabb;

/// Spots `behavior.move_around_target` tries a tick, each a path search.
const MOVE_TRIES: u32 = 3;
/// The longest way it walks at once, blocks.
const MOVE_LEG: f64 = 12.0;

/// Runtime state of the breeze's goals.
#[derive(Debug, Default)]
pub struct BreezeState {
    fire: FireState,
    jump: JumpState,
}

#[derive(Debug, Default)]
struct FireState {
    /// The tick it may shoot again.
    ready: u64,
    /// Ticks since it began to aim.
    ticks: u32,
}

#[derive(Debug, Default)]
struct JumpState {
    ready: u64,
    phase: Phase,
    /// What the ground it left takes off its first move.
    ground_drag: f64,
}

/// How far a jump is.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum Phase {
    #[default]
    Idle,
    /// Gathering itself, for so many ticks.
    Preparing(u32),
    /// In the air, for so many ticks.
    Flying(u32),
}

/// A shot `behavior.fire_at_target` makes.
#[derive(Debug, Clone, PartialEq)]
pub struct AimedShot {
    pub projectile: std::sync::Arc<str>,
    pub from: DVec3,
    pub at: DVec3,
}

/// The mob's facts while it thinks: its path is with its goals, not in the
/// world.
struct ThinkingFacts<'a> {
    facts: MobFacts<'a>,
    navigating: bool,
}

impl FilterContext for ThinkingFacts<'_> {
    fn fact(&self, subject: Subject, test: &FilterTest) -> Option<Fact> {
        if test.builtin() == Some(BuiltinTest::IsNavigating) && subject == Subject::Self_ {
            return Some(Fact::Bool(self.navigating));
        }
        self.facts.fact(subject, test)
    }
}

/// `point` on an actor `height` tall at `feet` that faces `yaw`.
fn on_actor(point: &ShotPoint, feet: DVec3, height: f64, yaw: f32) -> DVec3 {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let DVec3 { x, y, z } = point.offset;
    feet + DVec3::new(
        x * cos - z * sin,
        height * point.ratio + y,
        x * sin + z * cos,
    )
}

/// The launch `degrees` steep that lands `delta` away under gravity alone, no
/// faster than `max`.
fn launch(delta: DVec3, degrees: f64, max: f64) -> Option<DVec3> {
    let across = delta.with_y(0.0);
    let distance = across.length();
    let (sin, cos) = degrees.to_radians().sin_cos();
    let clears = 2.0 * cos * (distance * sin - delta.y * cos);
    if distance <= 0.0 || clears <= 0.0 {
        return None;
    }
    let speed = distance * (LIVING_GRAVITY / clears).sqrt();
    // Moving before gravity acts lifts each tick by half of it.
    let rise = speed * sin - LIVING_GRAVITY / 2.0;
    (speed <= max).then(|| across / distance * (speed * cos) + DVec3::Y * rise)
}

impl BreezeState {
    /// Whether a jump is under way.
    pub fn jumping(&self) -> bool {
        self.jump.phase != Phase::Idle
    }
}

impl GoalContext<'_> {
    pub(super) fn breeze_can_start(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::FireAtTarget => self.fire_can_start(),
            Goal::JumpAroundTarget => self.jump_around_can_start(),
            _ => self.move_around_can_start(),
        }
    }

    pub(super) fn breeze_can_continue(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::FireAtTarget => self.config::<FireAtTargetGoal>().is_some_and(|goal| {
                self.states.breeze.fire.ticks < goal.aim_ticks + goal.recover_ticks
                    && self.breeze_target().is_some()
            }),
            Goal::JumpAroundTarget => self.states.breeze.jump.phase != Phase::Idle,
            _ => !self.nav.is_done() && self.breeze_target().is_some(),
        }
    }

    pub(super) fn breeze_start(&mut self, goal: Goal) {
        match goal {
            Goal::FireAtTarget => {
                self.nav.stop(self.movement);
                self.states.breeze.fire.ticks = 0;
                self.effects.ranged_facing = Some(true);
                self.effects.sounds.push(BREEZE_INHALE_SOUND.into());
            }
            Goal::JumpAroundTarget => {
                self.nav.stop(self.movement);
                self.states.breeze.jump.phase = Phase::Preparing(0);
            }
            _ => {
                let speed = self
                    .config::<MoveAroundTargetGoal>()
                    .map_or(1.0, |goal| goal.speed_multiplier);
                self.follow_staged(speed);
            }
        }
    }

    pub(super) fn breeze_stop(&mut self, goal: Goal) {
        match goal {
            Goal::FireAtTarget => {
                let cooldown = self
                    .config::<FireAtTargetGoal>()
                    .map_or(0, |goal| goal.cooldown_ticks);
                self.states.breeze.fire.ready = self.tick + u64::from(cooldown);
                self.effects.ranged_facing = Some(false);
            }
            Goal::JumpAroundTarget => {
                if matches!(self.states.breeze.jump.phase, Phase::Flying(_)) {
                    self.effects
                        .flags
                        .push((actor_flags::JUMP_GOAL_JUMP, false));
                }
                self.states.breeze.jump.phase = Phase::Idle;
            }
            _ => self.nav.stop(self.movement),
        }
    }

    pub(super) fn breeze_tick(&mut self, goal: Goal) {
        match goal {
            Goal::FireAtTarget => self.fire_tick(),
            Goal::JumpAroundTarget => self.jump_around_tick(),
            _ => {}
        }
    }

    fn breeze_target(&self) -> Option<Candidate> {
        Candidate::of(self.world, self.states.targets.target?)
    }

    fn passes(&self, filter: &Filter) -> bool {
        filter.evaluate(&ThinkingFacts {
            facts: MobFacts {
                world: self.world,
                entity: self.entity,
                other: self.states.targets.target,
            },
            navigating: !self.nav.is_done(),
        })
    }

    fn within(&self, target: &Candidate, (min, max): (f64, f64)) -> bool {
        (min..=max).contains(&target.feet().distance(self.body.feet))
    }

    // ----- behavior.fire_at_target -----

    fn fire_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<FireAtTargetGoal>() else {
            return false;
        };
        if self.tick < self.states.breeze.fire.ready {
            return false;
        }
        self.breeze_target().is_some_and(|target| {
            self.within(&target, goal.range) && self.passes(&goal.filter) && self.sees(&target)
        })
    }

    fn fire_tick(&mut self) {
        let (Some(goal), Some(target)) = (self.config::<FireAtTargetGoal>(), self.breeze_target())
        else {
            return;
        };
        self.look.look_at(target.eye, goal.max_head_turn);
        self.states.breeze.fire.ticks += 1;
        if self.states.breeze.fire.ticks != goal.aim_ticks.max(1) {
            return;
        }
        let toward = yaw_toward(target.feet() - self.body.feet);
        let before = wrap_degrees(toward - self.head_yaw).abs() <= goal.half_fov;
        if before && self.within(&target, goal.range) && self.sees(&target) {
            let height = target.aabb.max.y - target.aabb.min.y;
            self.effects.aimed = Some(AimedShot {
                projectile: goal.projectile.clone(),
                from: on_actor(&goal.from, self.body.feet, self.body.height, toward),
                at: on_actor(&goal.at, target.feet(), height, toward),
            });
        }
    }

    // ----- behavior.jump_around_target -----

    fn jump_around_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<JumpAroundTargetGoal>() else {
            return false;
        };
        if self.tick < self.states.breeze.jump.ready {
            return false;
        }
        self.breeze_target().is_some_and(|target| {
            self.within(&target, goal.from_distance)
                && self.passes(&goal.filter)
                && self.headroom(goal.headroom)
                && self.overlooks(&target, goal.obstacle_height)
        })
    }

    /// Whether `blocks` cells above the mob's head are free.
    fn headroom(&self, blocks: i32) -> bool {
        let head = self.aabb().max.y;
        let mut above = self.aabb();
        above.min.y = head;
        above.max.y = head + f64::from(blocks);
        blocks == 0 || !collides_with_blocks(self.world, above)
    }

    /// Whether the mob sees the target, or what hides it is lower than
    /// `height` blocks.
    fn overlooks(&self, target: &Candidate, height: i32) -> bool {
        match first_hit(self.world, self.self_eye(), target.eye) {
            Sight::Clear => true,
            Sight::Unloaded => false,
            Sight::Block(cell) => {
                let solid = |y: i32| {
                    let from = (cell + IVec3::Y * y).as_dvec3();
                    collides_with_blocks(self.world, Aabb::new(from, from + DVec3::ONE))
                };
                (0..height).any(|y| !solid(y))
            }
        }
    }

    fn jump_around_tick(&mut self) {
        let Some(goal) = self.config::<JumpAroundTargetGoal>() else {
            self.states.breeze.jump.phase = Phase::Idle;
            return;
        };
        match self.states.breeze.jump.phase {
            Phase::Idle => {}
            Phase::Preparing(ticks) => {
                let Some(target) = self.breeze_target() else {
                    self.states.breeze.jump.phase = Phase::Idle;
                    return;
                };
                self.look.look_at(target.eye, BREEZE_HEAD_TURN);
                self.states.breeze.jump.phase = Phase::Preparing(ticks + 1);
                if ticks + 1 < goal.prepare_ticks {
                    return;
                }
                match self.launch_behind(goal, &target) {
                    Some(launch) => {
                        let jump = &mut self.states.breeze.jump;
                        jump.phase = Phase::Flying(0);
                        jump.ground_drag = if self.body.on_ground {
                            living_block_friction(self.world, self.body.feet)
                                * LIVING_FRICTION_FACTOR
                        } else {
                            LIVING_FRICTION_FACTOR
                        };
                        self.effects.leap = Some(launch);
                        self.effects.flags.push((actor_flags::JUMP_GOAL_JUMP, true));
                        self.effects.sounds.push(BREEZE_JUMP_SOUND.into());
                    }
                    // No way from here for a while: let it do something else.
                    None if ticks > 2 * goal.prepare_ticks => self.jump_over(goal),
                    None => {}
                }
            }
            Phase::Flying(ticks) => {
                let landed = ticks > 0 && (self.body.on_ground || self.body.liquid.is_some());
                if landed || ticks >= JUMP_TO_BLOCK_MAX_TICKS {
                    self.effects
                        .flags
                        .push((actor_flags::JUMP_GOAL_JUMP, false));
                    self.effects.sounds.push(BREEZE_LAND_SOUND.into());
                    self.jump_over(goal);
                } else {
                    self.states.breeze.jump.phase = Phase::Flying(ticks + 1);
                    self.fly_free(ticks == 0);
                }
            }
        }
    }

    /// Give back what the air, or the ground on the `first` tick, took off the
    /// mob's motion.
    fn fly_free(&mut self, first: bool) {
        let Some(velocity) = self.config::<Velocity>().map(|velocity| velocity.0) else {
            return;
        };
        let drag = if first {
            self.states.breeze.jump.ground_drag
        } else {
            LIVING_FRICTION_FACTOR
        };
        self.effects.leap = Some(DVec3::new(
            velocity.x / drag,
            velocity.y / LIVING_VERTICAL_DRAG,
            velocity.z / drag,
        ));
    }

    /// The jump ended: the next one waits.
    fn jump_over(&mut self, goal: &JumpAroundTargetGoal) {
        let hurt = self
            .config::<LastHurt>()
            .is_some_and(|hurt| self.tick.saturating_sub(hurt.tick) <= goal.hurt_ticks);
        let cooldown = if hurt {
            goal.hurt_cooldown_ticks
        } else {
            goal.cooldown_ticks
        };
        self.states.breeze.jump.ready = self.tick + u64::from(cooldown);
        self.states.breeze.jump.phase = Phase::Idle;
    }

    /// A point at a random `distance` from `target`, within half of `spread`
    /// degrees of its back.
    fn behind(&mut self, target: &Candidate, (min, max): (f64, f64), spread: f64) -> DVec3 {
        let yaw = self
            .world
            .get::<Rotation>(target.entity)
            .map_or(0.0, |rotation| f64::from(rotation.head_yaw));
        let turn = (self.rng.r#gen::<f64>() - 0.5) * spread;
        let distance = min + (max - min) * self.rng.r#gen::<f64>();
        // Yaw 0 looks at +z.
        let back = (yaw + 180.0 + turn).to_radians();
        target.feet() + DVec3::new(-back.sin(), 0.0, back.cos()) * distance
    }

    /// The nearest ground within `reach` blocks up or down of `point` where
    /// the mob fits and stands dry.
    fn landing(&self, point: DVec3, reach: i32) -> Option<DVec3> {
        let column = DVec3::new(
            point.x.floor() + 0.5,
            point.y.floor(),
            point.z.floor() + 0.5,
        );
        let nearest = (0..=reach).flat_map(|off| [-off, off]);
        nearest
            .map(|off| column + DVec3::Y * f64::from(off))
            .find(|&at| {
                let body = Aabb::from_feet(at, self.body.width, self.body.height);
                let ground = Aabb::from_feet(at - DVec3::Y * 0.5, self.body.width, 0.5);
                self.world.block_at(at.floor().as_ivec3()).is_some()
                    && collides_with_blocks(self.world, ground)
                    && !collides_with_blocks(self.world, body)
                    && living_liquid(self.world, body).is_none()
            })
    }

    /// The launch to one random spot behind the target, if it can be reached.
    fn launch_behind(&mut self, goal: &JumpAroundTargetGoal, target: &Candidate) -> Option<DVec3> {
        let spot = self.behind(target, goal.landing_distance, goal.spread);
        let delta = self.landing(spot, goal.ground_reach)? - self.body.feet;
        if delta.with_y(0.0).length_squared() < 1.0 {
            return None;
        }
        let mut angles = goal.angles.to_vec();
        angles.shuffle(self.rng);
        angles.into_iter().find_map(|degrees| {
            launch(delta, degrees, goal.max_speed).filter(|&launch| self.flies_clear(launch, delta))
        })
    }

    /// Whether the mob's box meets no block until it comes down on `delta`.
    fn flies_clear(&self, launch: DVec3, delta: DVec3) -> bool {
        let body = self.aabb();
        let (mut at, mut velocity) = (DVec3::ZERO, launch);
        for _ in 0..JUMP_TO_BLOCK_MAX_TICKS {
            let next = at + velocity;
            if velocity.y < 0.0 && next.y <= delta.y {
                return true;
            }
            let blocked = [(at + next) / 2.0, next]
                .into_iter()
                .any(|by| collides_with_blocks(self.world, body.offset(by)));
            if blocked {
                return false;
            }
            at = next;
            velocity.y -= LIVING_GRAVITY;
        }
        false
    }

    // ----- behavior.move_around_target -----

    fn move_around_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<MoveAroundTargetGoal>() else {
            return false;
        };
        let Some(target) = self.breeze_target() else {
            return false;
        };
        let away = target.feet() - self.body.feet;
        let (min, max) = goal.distance;
        if away.length() < min && away.y.abs() < goal.height_difference {
            return self.passes(&goal.filter)
                && self
                    .prepare_random_path(goal.reach_xz, goal.reach_y, Some(target.feet()))
                    .is_some();
        }
        if away.length() <= max || !self.passes(&goal.filter) {
            return false;
        }
        (0..MOVE_TRIES).any(|_| {
            // A path reaches only so far: a longer way is walked in legs.
            let feet = self.body.feet;
            let way = self.behind(&target, goal.distance, goal.spread) - feet;
            self.path_toward(feet + way * (MOVE_LEG / way.length()).min(1.0))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every authored angle that reaches a spot lands on it, at most as fast as
    /// allowed; a spot too far off is not reached.
    #[test]
    fn a_launch_lands_where_it_was_aimed() {
        const ANGLES: [f64; 5] = [40.0, 55.0, 60.0, 75.0, 80.0];
        for delta in [
            DVec3::new(12.0, 0.0, 0.0),
            DVec3::new(-6.0, 3.0, 8.0),
            DVec3::new(5.0, -4.0, -5.0),
        ] {
            let mut landed = 0;
            for degrees in ANGLES {
                let Some(mut velocity) = launch(delta, degrees, 1.4) else {
                    continue;
                };
                landed += 1;
                assert!(velocity.length() <= 1.4 + 1.0e-9, "{velocity}");
                let mut at = DVec3::ZERO;
                while velocity.y > 0.0 || at.y > delta.y {
                    at += velocity;
                    velocity.y -= LIVING_GRAVITY;
                }
                // It comes down within the last tick's move.
                let miss = (at - delta).with_y(0.0).length();
                assert!(
                    miss <= velocity.with_y(0.0).length(),
                    "{delta} {degrees}: {miss}"
                );
            }
            assert!(landed > 0, "no angle reaches {delta}");
        }
        let far = DVec3::new(30.0, 0.0, 0.0);
        assert!(
            ANGLES
                .into_iter()
                .all(|degrees| launch(far, degrees, 1.4).is_none())
        );
    }
}
