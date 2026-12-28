//! The breeze's goals: `behavior.fire_at_target`,
//! `behavior.jump_around_target` and `behavior.move_around_target`.
//!
//! Measured on BDS 1.26.71 (`docs/research/trial-mobs-bds-1.26.71.md`; the launches,
//! landings and gaps are in `testdata/bds-1.26.71-breeze.json`):
//!
//! - **Fire.** With its target in range and before it, the mob stops, takes
//!   aim, shoots after `pre_shoot_delay` and stands `post_shoot_delay` more.
//!   A target that hid or left meanwhile is not shot at.
//! - **Jump.** Where it jumps, and how fast, is settled as it gathers itself: a block
//!   behind the target ([`BreezeState`], [`landing_block`]) and the first of the authored
//!   angles, in random order, that gets there no faster than `max_jump_velocity`
//!   ([`launch`]). `prepare_jump_duration` later it is thrown there. The air does not
//!   slow it, nor does the ground on the first [`GLIDE`] ticks after it lands. A jump
//!   under way is not interrupted. Its flight is not checked for blocks.
//! - **Move.** It walks to a random spot of `destination_position_range` around its
//!   target when that is nearer than the range, and when it is within reach of a jump and
//!   finds none. From farther off it jumps instead of walking.
//!
//! A goal's time runs from the tick after it starts: a shot leaves 18 ticks after a
//! landing, a jump starts 15 ticks after a shot and two shots without a jump between
//! them are 30 ticks apart at least, as on BDS.
//!
//! Not measured: how many ways a walk tries, and that a long one is walked in legs.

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
    BREEZE_HEAD_TURN, BREEZE_JUMP_SOUND, BREEZE_LAND_SOUND, JUMP_TO_BLOCK_MAX_TICKS,
    LIVING_FRICTION_FACTOR, LIVING_GRAVITY, LIVING_VERTICAL_DRAG,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::state::LastHurt;
use crate::entity::projectile::gaussian;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::{collides_with_blocks, living_block_friction, living_liquid};
use crate::registry::collision::Aabb;

/// Spots `behavior.move_around_target` tries a tick, each a path search.
const MOVE_TRIES: u32 = 3;
/// The longest way it walks at once, blocks.
const MOVE_LEG: f64 = 12.0;
/// What the first tick of a jump lifts it besides its launch (117 jumps, to 0.0001).
const JUMP_LIFT: f64 = 0.2655;
/// Ticks after it landed on which it slides on as fast as it flew.
const GLIDE: u32 = 2;
/// It jumps at a point this far from the middle of its block along both axes, a block
/// over the ground.
const OFF_CENTRE: f64 = 0.35;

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
    /// The launch found on this tick, for the goal that starts with it.
    staged: Option<(u64, Option<DVec3>)>,
    /// The launch of the jump under way.
    launch: DVec3,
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
    /// Down again, for so many ticks.
    Sliding(u32),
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
        height * (point.ratio + y),
        x * sin + z * cos,
    )
}

/// The launch `degrees` steep that comes through the point `delta` away under gravity
/// alone, no faster than `max`.
fn launch(delta: DVec3, degrees: f64, max: f64) -> Option<DVec3> {
    let across = delta.with_y(0.0);
    let distance = across.length();
    let (sin, cos) = degrees.to_radians().sin_cos();
    let clears = 2.0 * cos * (distance * sin - delta.y * cos);
    if distance <= 0.0 || clears <= 0.0 {
        return None;
    }
    let speed = distance * (LIVING_GRAVITY / clears).sqrt();
    (speed <= max).then(|| across / distance * (speed * cos) + DVec3::Y * (speed * sin))
}

/// Where a mob at `from` jumps to land on the ground at height `ground` in the block
/// column (`x`, `z`). BDS moves the point off the middle to the side `from` is on along
/// x, and by as much the same way along z, whichever side that is.
fn jump_point(from: DVec3, (x, ground, z): (i32, f64, i32)) -> DVec3 {
    let centre = DVec3::new(f64::from(x) + 0.5, ground + 1.0, f64::from(z) + 0.5);
    let off = OFF_CENTRE.copysign(from.x - centre.x);
    centre + DVec3::new(off, 0.0, off)
}

/// The block column behind a target at `feet` whose head faces `yaw`: `turn` (a gaussian)
/// times half of `spread` off its back, and as far as the square root of what lies
/// `share` of the way between the authored distances: 2 to 2.83 blocks for 4 to 8.
fn landing_block(
    feet: DVec3,
    yaw: f64,
    turn: f64,
    spread: f64,
    (min, max): (f64, f64),
    share: f64,
) -> (i32, i32) {
    let back = (yaw + 180.0 + turn * spread / 2.0).to_radians();
    let at = feet + DVec3::new(-back.sin(), 0.0, back.cos()) * (min + (max - min) * share).sqrt();
    (at.x.floor() as i32, at.z.floor() as i32)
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
                self.states.breeze.fire.ticks <= goal.aim_ticks + goal.recover_ticks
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
            }
            Goal::JumpAroundTarget => {
                self.nav.stop(self.movement);
                let jump = &mut self.states.breeze.jump;
                let staged = jump.staged.take().and_then(|(_, launch)| launch);
                let Some(launch) = staged else {
                    return;
                };
                jump.launch = launch;
                jump.phase = Phase::Preparing(0);
                self.effects.flags.push((actor_flags::JUMP_GOAL_JUMP, true));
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
                if self.states.breeze.jumping() {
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
        // The tick it started on does not count.
        if self.states.breeze.fire.ticks != goal.aim_ticks + 1 {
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
        self.staged_jump().is_some()
    }

    /// The jump it can make on this tick: one spot is drawn, however many goals ask.
    fn staged_jump(&mut self) -> Option<DVec3> {
        if let Some((tick, launch)) = self.states.breeze.jump.staged
            && tick == self.tick
        {
            return launch;
        }
        let launch = self.find_jump();
        self.states.breeze.jump.staged = Some((self.tick, launch));
        launch
    }

    fn find_jump(&mut self) -> Option<DVec3> {
        let goal = self.config::<JumpAroundTargetGoal>()?;
        if self.tick < self.states.breeze.jump.ready {
            return None;
        }
        let target = self.breeze_target()?;
        let can = self.within(&target, goal.from_distance)
            && self.passes(&goal.filter)
            && self.headroom(goal.headroom)
            && self.overlooks(&target, goal.obstacle_height);
        can.then(|| self.launch_behind(goal, &target)).flatten()
    }

    /// Whether `blocks` cells above the one the mob's feet are in are free: BDS's jumps with
    /// a roof five blocks over its floor, and not with one four over it.
    fn headroom(&self, blocks: i32) -> bool {
        let mut above = self.aabb();
        above.min.y = self.body.feet.y.floor() + 1.0;
        above.max.y = above.min.y + f64::from(blocks);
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
                if let Some(target) = self.breeze_target() {
                    self.look.look_at(target.eye, BREEZE_HEAD_TURN);
                }
                if ticks < goal.prepare_ticks {
                    self.states.breeze.jump.phase = Phase::Preparing(ticks + 1);
                    return;
                }
                let jump = &mut self.states.breeze.jump;
                jump.phase = Phase::Flying(0);
                jump.ground_drag = if self.body.on_ground {
                    living_block_friction(self.world, self.body.feet) * LIVING_FRICTION_FACTOR
                } else {
                    LIVING_FRICTION_FACTOR
                };
                self.effects.leap = Some(jump.launch + DVec3::Y * JUMP_LIFT);
                self.effects.sounds.push(BREEZE_JUMP_SOUND.into());
            }
            Phase::Flying(ticks) => {
                let landed = ticks > 0 && (self.body.on_ground || self.body.liquid.is_some());
                if landed || ticks >= JUMP_TO_BLOCK_MAX_TICKS {
                    self.effects.sounds.push(BREEZE_LAND_SOUND.into());
                    self.slide(goal, 1);
                } else {
                    self.states.breeze.jump.phase = Phase::Flying(ticks + 1);
                    self.fly_free(ticks == 0);
                }
            }
            Phase::Sliding(ticks) => self.slide(goal, ticks + 1),
        }
    }

    /// The `tick`-th tick after a landing: it slides on as it flew, and with the last of
    /// them the jump is over.
    fn slide(&mut self, goal: &JumpAroundTargetGoal, tick: u32) {
        let mut on = self.states.breeze.jump.launch;
        // What stopped it stopped it for good.
        if let Some(Velocity(velocity)) = self.config::<Velocity>() {
            for axis in [0, 2] {
                if velocity[axis] == 0.0 {
                    on[axis] = 0.0;
                }
            }
            on.y = velocity.y;
        }
        self.effects.leap = Some(on);
        self.states.breeze.jump.launch = on;
        self.states.breeze.jump.phase = Phase::Sliding(tick);
        if tick >= GLIDE {
            self.jump_over(goal);
        }
    }

    /// Give back what the air, or the ground on the `first` tick, took off the
    /// mob's motion.
    fn fly_free(&mut self, first: bool) {
        let Some(velocity) = self.config::<Velocity>().map(|velocity| velocity.0) else {
            return;
        };
        let (drag, lift) = if first {
            (self.states.breeze.jump.ground_drag, JUMP_LIFT)
        } else {
            (LIVING_FRICTION_FACTOR, 0.0)
        };
        self.effects.leap = Some(DVec3::new(
            velocity.x / drag,
            velocity.y / LIVING_VERTICAL_DRAG - lift,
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
        self.effects
            .flags
            .push((actor_flags::JUMP_GOAL_JUMP, false));
    }

    fn head_yaw_of(&self, target: &Candidate) -> f64 {
        self.world
            .get::<Rotation>(target.entity)
            .map_or(0.0, |rotation| f64::from(rotation.head_yaw))
    }

    /// A point at a random `distance` from `target`, within half of `spread`
    /// degrees of its back.
    fn behind(&mut self, target: &Candidate, (min, max): (f64, f64), spread: f64) -> DVec3 {
        let yaw = self.head_yaw_of(target);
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
        let yaw = self.head_yaw_of(target);
        let (turn, share) = (gaussian(self.rng), self.rng.r#gen::<f64>());
        let feet = target.feet();
        let (x, z) = landing_block(feet, yaw, turn, goal.spread, goal.landing_distance, share);
        let column = DVec3::new(f64::from(x), feet.y, f64::from(z));
        let ground = self.landing(column, goal.ground_reach)?.y;
        let delta = jump_point(self.body.feet, (x, ground, z)) - self.body.feet;
        let mut angles = goal.angles.to_vec();
        angles.shuffle(self.rng);
        angles
            .into_iter()
            .find_map(|degrees| launch(delta, degrees, goal.max_speed))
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
        let (min, _) = goal.distance;
        if away.length() < min && away.y.abs() < goal.height_difference {
            return self.passes(&goal.filter)
                && self
                    .prepare_random_path(goal.reach_xz, goal.reach_y, Some(target.feet()))
                    .is_some();
        }
        if !self.passes(&goal.filter) {
            return false;
        }
        // Where it can jump it does.
        if away.length() >= min
            && (self.tick < self.states.breeze.jump.ready || self.staged_jump().is_some())
        {
            return false;
        }
        (0..MOVE_TRIES).any(|_| {
            // It goes all the way at once. A path reaches only so far: where none is
            // found a longer way is walked in legs.
            let feet = self.body.feet;
            let way = self.behind(&target, goal.distance, goal.spread) - feet;
            let leg = MOVE_LEG / way.length();
            self.path_toward(feet + way) || leg < 1.0 && self.path_toward(feet + way * leg)
        })
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use serde::Deserialize;

    use super::*;

    const ANGLES: [f64; 5] = [40.0, 55.0, 60.0, 75.0, 80.0];
    const FASTEST: f64 = 1.4;

    /// What BDS 1.26.71's breezes did (`tools/bds-sweep/trials_fixture.py`).
    #[derive(Deserialize)]
    struct Recorded {
        /// Where it crouched, its target's feet and head yaw then, its launch (0 is the
        /// ground everywhere), and 1 if its shots pushed the target about.
        launches: Vec<[f64; 11]>,
        /// The feet of the breeze and of the player, where the shot started and its motion.
        shots: Vec<[f64; 12]>,
    }

    fn recorded() -> Recorded {
        let text = include_str!("../testdata/bds-1.26.71-breeze.json");
        serde_json::from_str(text).unwrap()
    }

    fn at(row: &[f64], from: usize) -> DVec3 {
        DVec3::new(row[from], row[from + 1], row[from + 2])
    }

    /// Where the launch of `row` leads: the block, if one of the authored angles makes
    /// exactly that launch of it.
    fn block_of(row: &[f64; 11]) -> Option<(i32, i32)> {
        let (start, target, motion) = (at(row, 0), at(row, 3), at(row, 7));
        let (x, z) = (target.x.floor() as i32, target.z.floor() as i32);
        let around = (x - 4..=x + 4).flat_map(|x| (z - 4..=z + 4).map(move |z| (x, z)));
        around.into_iter().find(|&(x, z)| {
            let delta = jump_point(start, (x, 0.0, z)) - start;
            ANGLES
                .into_iter()
                .filter_map(|degrees| launch(delta, degrees, FASTEST))
                .any(|ours| ours.distance(motion) < 2.0e-3)
        })
    }

    /// Every launch BDS made is one ours can make: from where the breeze crouched, to the
    /// same odd point of a block, at an authored angle. A thousandth of a block a tick
    /// decides, where the middle of the block, its ground or another gravity are off by ten
    /// times that and more. (Five are not: a breeze beside its target's pillar slid down it.)
    #[test]
    fn launches_are_those_of_bds() {
        let rows = recorded().launches;
        assert!(rows.len() > 200, "{} launches", rows.len());
        let strange = rows.iter().filter(|row| block_of(row).is_none()).count();
        assert!(strange * 40 <= rows.len(), "{strange} of {}", rows.len());
    }

    /// The blocks they lead to lie as far from the target and as much off its back as those
    /// we draw, for targets that stood still. Over some 110 launches the mean distance is within 0.15 (a ring of 2 to 4
    /// blocks would be 0.6 off) and the root mean square of the angle within 12 degrees
    /// (half or twice the spread would be 20 and more off).
    #[test]
    fn landings_lie_behind_the_target_as_on_bds() {
        let mut rng = StdRng::seed_from_u64(1);
        let (mut bds, mut ours) = (Vec::new(), Vec::new());
        for row in recorded().launches.iter().filter(|row| row[10] == 0.0) {
            let (target, yaw) = (at(row, 3), row[6]);
            let place = |(x, z): (i32, i32)| {
                let off =
                    DVec3::new(f64::from(x) + 0.5, 0.0, f64::from(z) + 0.5) - target.with_y(0.0);
                let bearing = f64::from(yaw_toward(off)) - yaw - 180.0;
                let bearing = (bearing + 180.0).rem_euclid(360.0) - 180.0;
                (off.length(), bearing * bearing)
            };
            let Some(block) = block_of(row) else {
                continue;
            };
            bds.push(place(block));
            for _ in 0..50 {
                let (turn, share) = (gaussian(&mut rng), rng.r#gen::<f64>());
                ours.push(place(landing_block(
                    target,
                    yaw,
                    turn,
                    90.0,
                    (4.0, 8.0),
                    share,
                )));
            }
        }
        let mean = |all: &[(f64, f64)]| {
            let count = all.len() as f64;
            let (far, square) = all.iter().fold((0.0, 0.0), |sum, one| {
                (sum.0 + one.0 / count, sum.1 + one.1 / count)
            });
            (far, square.sqrt())
        };
        let (bds, ours) = (mean(&bds), mean(&ours));
        assert!((bds.0 - ours.0).abs() < 0.15, "BDS {bds:?}, ours {ours:?}");
        assert!((bds.1 - ours.1).abs() < 12.0, "BDS {bds:?}, ours {ours:?}");
    }

    /// Without spread (normal difficulty) a shot starts and flies exactly as BDS's: 0.8 of
    /// the breeze's height up, at the middle of the player.
    #[test]
    fn shots_start_and_aim_as_on_bds() {
        let rows = recorded().shots;
        assert!(rows.len() >= 6);
        let point = |ratio, up| ShotPoint {
            ratio,
            offset: DVec3::Y * up,
        };
        for row in rows {
            let (breeze, player, from, motion) =
                (at(&row, 0), at(&row, 3), at(&row, 6), at(&row, 9));
            let ours = on_actor(&point(0.5, 0.3), breeze, 1.77, 0.0);
            assert!(ours.distance(from) < 1.0e-3, "{ours} for {from}");
            let aim = on_actor(&point(0.0, 0.5), player, 1.8, 0.0);
            let ours = (aim - ours).normalize() * 0.7;
            assert!(ours.distance(motion) < 1.0e-3, "{ours} for {motion}");
        }
    }

    /// A spot too far off is not reached at any angle.
    #[test]
    fn a_launch_is_never_faster_than_allowed() {
        let far = DVec3::new(30.0, 0.0, 0.0);
        assert!(
            ANGLES
                .iter()
                .all(|&degrees| launch(far, degrees, FASTEST).is_none())
        );
        let near = DVec3::new(3.0, 1.0, 0.0);
        let fastest = |max| {
            ANGLES
                .iter()
                .filter(|&&degrees| launch(near, degrees, max).is_some())
                .count()
        };
        assert_eq!((fastest(FASTEST), fastest(0.1)), (5, 0));
    }
}
