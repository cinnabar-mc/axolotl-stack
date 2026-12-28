//! The wither's goals and flight, as recorded from BDS 1.26.71
//! (`docs/research/wither-bds-1.26.71.md`, `testdata/bds-1.26.71-wither.json`).
//!
//! - `behavior.wither_target_highest_damage`: of those who hurt it, the one
//!   who did most is its target, before any other target goal.
//! - `behavior.wither_random_attack_pos_goal`: it shoots a volley of
//!   [`VOLLEY`] skulls, the last a blue one, [`Wither::gap`] ticks apart, rests
//!   for [`WITHER_REST_TICKS`] and goes to its next place ([`Stage`]):
//!   - until half its health it flies to a block's corner on a ring round its
//!     target ([`next_place`]);
//!   - after that it stays, but dashes through its target after the first volley
//!     and then after every second one. Only its skulls need a free sight of the
//!     target.
//!
//!   While it may shoot, an idle side head looks around, and after enough looks
//!   shoots a blue skull at a random point, on normal and hard only ([`Idle`]). When
//!   the wither turns to another target, a side head keeps the one before.
//! - `behavior.look_at_target`.
//! - Without a place to go to it keeps its height over its target ([`fly`]).

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;

use super::goals::{Goal, GoalContext, view_range};
use super::sensing::can_see;
use super::targeting::{Candidate, TargetSource};
use crate::entity::mob::MobKind;
use crate::entity::mob::boss::wither::{Growing, Wither};
use crate::entity::mob::components::{
    HighestDamageGoal, LookAtTargetGoal, NearestAttackableTargetGoal, WitherSkullsGoal,
};
use crate::entity::mob::constants::{
    LOOK_AT_PLAYER_HEAD_TURN, WITHER_AIM_BELOW_EYE, WITHER_ARRIVED, WITHER_CRASH_SPEED,
    WITHER_DASH_AIM_TICKS, WITHER_DASH_SPEED, WITHER_DASH_TICKS, WITHER_DASH_WAIT_TICKS,
    WITHER_FLIGHT_DRAG, WITHER_FLIGHT_EASE_TICKS, WITHER_FLIGHT_THRUST, WITHER_HEAD_HEIGHT,
    WITHER_HOVER_ABOVE, WITHER_LIFT, WITHER_LOOK_TICKS, WITHER_LOOKS_TO_STRAY, WITHER_RANDOM_AIM,
    WITHER_REST_TICKS, WITHER_RING, WITHER_SETTLE_TICKS, WITHER_SIDE_HEAD_ASIDE,
    WITHER_SIDE_RELOAD_TICKS, WITHER_SKULL_AHEAD, WITHER_SKULL_HEIGHT, WITHER_STAY_TICKS,
};
use crate::world::rules::Difficulty;

const GHAST: &str = "minecraft:ghast";
/// Skulls in a volley.
const VOLLEY: u8 = 4;
/// Ticks after its last push in which a wither keeps its height.
const KEEPS_HEIGHT: u8 = 2;
/// Looks a hurt is worth to the idle head.
const LOOKS_PER_HURT: u32 = 3;
/// Ticks after which a flight that something blocks is given up: a cap of ours.
const LONGEST_FLIGHT: u32 = 400;

/// What the wither is at between its skulls.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    /// It shoots, from this tick on.
    Shooting { from: u64 },
    /// It shot its volley and goes on at this tick.
    Resting { until: u64 },
    /// On its way to `place`, for so many ticks, `level` high.
    Flying {
        place: DVec3,
        level: f64,
        ticks: u32,
    },
    /// It dashes at this tick, that way once it has aimed.
    Aiming { dash: u64, way: Option<DVec3> },
    /// It dashes for so many ticks more.
    Dashing { way: DVec3, left: u32 },
}

/// Runtime state of the wither's goals.
#[derive(Debug)]
pub struct WitherState {
    stage: Stage,
    /// The tick its skull timer runs out, whether it may shoot then or not.
    next: u64,
    /// Skulls of this volley.
    shot: u8,
    /// Whether the next volley ends in a dash, once it is past half its health.
    dashes: bool,
    /// Its dash ended in this tick.
    halts: bool,
    /// The height it keeps for so many ticks after a flight.
    keeps: Option<(f64, u8)>,
    idle: Idle,
    /// The tick the side head with a target may shoot again.
    side_ready: u64,
    /// Whom the wither attacks and whom its side head does, as the viewers know.
    shown: [Option<Entity>; 2],
    look_ticks: i32,
}

impl Default for WitherState {
    fn default() -> Self {
        Self {
            stage: Stage::Shooting { from: 0 },
            next: 0,
            shot: 0,
            dashes: true,
            halts: false,
            keeps: None,
            idle: Idle::default(),
            side_ready: 0,
            shown: [None; 2],
            look_ticks: 0,
        }
    }
}

/// The head that has no target.
#[derive(Debug, Default, Clone, Copy)]
struct Idle {
    /// The tick it looks again.
    ready: u64,
    /// Its looks since it last shot, and the hurts it has counted.
    looks: u32,
    hurts: u32,
}

impl Idle {
    /// The tick `now`, in which the wither may shoot if it is `open` and was hurt
    /// `hurts` times by now: whether the head lets a skull go. It looks only while the
    /// wither may shoot; every hurt counts as [`LOOKS_PER_HURT`] looks.
    fn look(&mut self, now: u64, open: bool, hurts: u32, rng: &mut impl Rng) -> bool {
        let new = hurts.wrapping_sub(self.hurts);
        self.hurts = hurts;
        self.looks = self
            .looks
            .saturating_add(new.saturating_mul(LOOKS_PER_HURT));
        if !open || now < self.ready {
            return false;
        }
        let (least, most) = WITHER_LOOK_TICKS;
        self.ready = now + rng.gen_range(least..=most);
        self.looks = self.looks.saturating_add(1);
        let enough = self.looks >= WITHER_LOOKS_TO_STRAY;
        if enough {
            self.looks = 0;
        }
        enough
    }
}

/// A skull a head shoots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkullShot {
    pub from: DVec3,
    pub at: DVec3,
    /// The slow blue skull that breaks harder blocks.
    pub blue: bool,
}

/// What moves a wither in this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Course {
    /// It sinks, and rises again where its feet are under `level`.
    Hover { level: Option<f64> },
    /// It flies that way on the height `y`, in the so many-th tick of it.
    Fly { way: DVec3, y: f64, tick: u32 },
    /// It dashes that way, keeping its `level` as it hovers.
    Dash { way: DVec3, level: f64 },
    /// Its dash is over: it stops at once.
    Halt { level: Option<f64> },
    /// It crashes to the ground.
    Crash,
    /// It lies where it crashed.
    Lie,
}

/// How far a wither at `feet` moves in this tick, `velocity` being what drag and
/// gravity left of the last tick's motion.
pub fn fly(velocity: DVec3, feet: DVec3, course: Course) -> DVec3 {
    let mut velocity = velocity;
    velocity.y *= WITHER_FLIGHT_DRAG;
    let level = match course {
        Course::Hover { level } => level,
        Course::Fly { way, y, tick } => {
            let ease =
                f64::from(tick.min(WITHER_FLIGHT_EASE_TICKS)) / f64::from(WITHER_FLIGHT_EASE_TICKS);
            velocity += way * WITHER_FLIGHT_THRUST * ease;
            velocity.y = y - feet.y;
            return velocity;
        }
        Course::Dash { way, level } => {
            velocity = (way * WITHER_DASH_SPEED).with_y(velocity.y);
            Some(level)
        }
        Course::Halt { level } => {
            velocity *= DVec3::Y;
            level
        }
        Course::Crash => {
            velocity.y -= WITHER_CRASH_SPEED;
            None
        }
        Course::Lie => None,
    };
    if level.is_some_and(|level| feet.y < level) {
        velocity.y = velocity.y.max(0.0);
        velocity.y += WITHER_LIFT - velocity.y * WITHER_FLIGHT_DRAG;
    }
    velocity
}

/// The corner of a block that a wither flies to next: [`WITHER_RING`] from
/// `target` at the angle `turn`, on its own height.
fn next_place(target: DVec3, turn: f64) -> DVec3 {
    let (sin, cos) = turn.sin_cos();
    (target + DVec3::new(cos, 0.0, sin) * WITHER_RING).ceil()
}

/// `way` without its height, one block long.
fn across(way: DVec3) -> DVec3 {
    way.with_y(0.0).normalize_or_zero()
}

impl GoalContext<'_> {
    pub(super) fn wither_can_start(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::HighestDamage => self.strongest_can_start(),
            Goal::WitherSkulls => {
                self.config::<WitherSkullsGoal>().is_some() && self.config::<Growing>().is_none()
            }
            _ => self.look_at_target_can_start(),
        }
    }

    pub(super) fn wither_can_continue(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::HighestDamage => self.strongest_can_continue(),
            Goal::WitherSkulls => self.config::<WitherSkullsGoal>().is_some(),
            _ => self.states.wither.look_ticks > 0 && self.wither_target().is_some(),
        }
    }

    pub(super) fn wither_start(&mut self, goal: Goal) {
        match goal {
            Goal::HighestDamage => {
                if let Some(goal) = self.config::<HighestDamageGoal>() {
                    self.start_staged_target(&goal.base, TargetSource::HighestDamage);
                }
            }
            Goal::WitherSkulls => {
                let now = self.tick;
                let wither = self.config::<Wither>();
                self.states.wither = WitherState {
                    stage: Stage::Shooting { from: now },
                    next: now + wither.map_or(0, |wither| u64::from(wither.gap)),
                    idle: Idle {
                        ready: now,
                        looks: 0,
                        hurts: wither.map_or(0, |wither| wither.hurts),
                    },
                    shown: self.states.wither.shown,
                    look_ticks: self.states.wither.look_ticks,
                    ..WitherState::default()
                };
            }
            _ => {
                let ticks = self
                    .config::<LookAtTargetGoal>()
                    .map_or((0, 0), |goal| goal.0.look_ticks);
                self.states.wither.look_ticks = view_range(ticks, self.rng);
            }
        }
    }

    pub(super) fn wither_stop(&mut self, goal: Goal) {
        match goal {
            Goal::HighestDamage => self.target_stop(TargetSource::HighestDamage),
            Goal::WitherSkulls => self.show_targets([None; 2]),
            _ => self.states.wither.look_ticks = 0,
        }
    }

    pub(super) fn wither_tick(&mut self, goal: Goal) {
        match goal {
            Goal::HighestDamage => self.target_tick(),
            Goal::WitherSkulls => self.skulls_tick(),
            _ => {
                if let Some(target) = self.wither_target() {
                    self.look.look_at(target.eye, LOOK_AT_PLAYER_HEAD_TURN);
                }
                self.states.wither.look_ticks -= 1;
            }
        }
    }

    fn wither_target(&self) -> Option<Candidate> {
        Candidate::of(self.world, self.states.targets.target?)
    }

    // ----- behavior.wither_target_highest_damage -----

    /// The one of those who hurt the mob most that it may attack, staged as
    /// its next target.
    fn strongest_can_start(&mut self) -> bool {
        let (Some(goal), Some(wither)) =
            (self.config::<HighestDamageGoal>(), self.config::<Wither>())
        else {
            return false;
        };
        wither
            .attackers()
            .into_iter()
            .any(|attacker| self.stage_if_accepted(&goal.base, attacker))
    }

    fn strongest_can_continue(&mut self) -> bool {
        let (Some(goal), Some(wither)) =
            (self.config::<HighestDamageGoal>(), self.config::<Wither>())
        else {
            return false;
        };
        if !self.keep_target(&goal.base) {
            return false;
        }
        // Another did more by now: start over with that one.
        let strongest = wither
            .attackers()
            .into_iter()
            .find(|attacker| Candidate::of(self.world, *attacker).is_some());
        if strongest == self.states.targets.target {
            return true;
        }
        let taken = strongest.is_some_and(|actor| self.stage_if_accepted(&goal.base, actor));
        !taken
    }

    // ----- behavior.look_at_target -----

    fn look_at_target_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<LookAtTargetGoal>() else {
            return false;
        };
        let Some(target) = self.wither_target() else {
            return false;
        };
        let range = f64::from(goal.0.look_distance);
        target.pos.distance_squared(self.body.feet) <= range * range
            && self.eye_in_view(&goal.0, target.eye)
            && self.rng.r#gen::<f32>() < goal.0.probability
    }

    // ----- behavior.wither_random_attack_pos_goal -----

    /// A skull from the head `aside` of the middle one, at `at`.
    fn shoot_skull(&mut self, aside: DVec3, at: DVec3, blue: bool) {
        let head = self.body.feet + aside + DVec3::Y * WITHER_HEAD_HEIGHT;
        let aim = at - head;
        let from = self.body.feet
            + aside
            + DVec3::Y * WITHER_SKULL_HEIGHT
            + across(aim) * WITHER_SKULL_AHEAD;
        let at = from + aim;
        self.effects.skulls.push(SkullShot { from, at, blue });
    }

    fn skulls_tick(&mut self) {
        let Some(wither) = self.config::<Wither>() else {
            return;
        };
        let target = self.wither_target();
        let now = self.tick;
        let open = matches!(self.states.wither.stage, Stage::Shooting { from } if now >= from);
        if now >= self.states.wither.next {
            self.states.wither.next = now + u64::from(wither.gap);
            if open
                && let Some(target) = target
                && self.sees(&target)
            {
                self.volley_skull(&target, wither.armoured);
            }
        }
        self.go_on(target.as_ref(), wither);
        self.side_heads(target.map(|target| target.entity), open, wither.hurts);
    }

    /// The next skull of the volley; after the last it rests.
    fn volley_skull(&mut self, target: &Candidate, armoured: bool) {
        let state = &mut self.states.wither;
        state.shot += 1;
        let last = state.shot >= VOLLEY;
        if last {
            state.shot = 0;
            state.stage = Stage::Resting {
                until: self.tick + WITHER_REST_TICKS,
            };
            if !armoured {
                state.dashes = true;
            }
        }
        let at = target.eye - DVec3::Y * WITHER_AIM_BELOW_EYE;
        self.shoot_skull(DVec3::ZERO, at, last);
    }

    /// From one [`Stage`] to the next.
    fn go_on(&mut self, target: Option<&Candidate>, wither: &Wither) {
        let now = self.tick;
        let feet = self.body.feet;
        let stage = self.states.wither.stage;
        let kept = self.states.wither.keeps;
        self.states.wither.keeps = kept.and_then(|(y, left)| (left > 1).then_some((y, left - 1)));
        let next = match stage {
            Stage::Shooting { .. } => stage,
            // One that crashes lies on the ground first, but a flight it ends before that.
            Stage::Resting { .. } if wither.falling => Stage::Aiming {
                dash: now,
                way: None,
            },
            Stage::Resting { until } if now < until => stage,
            Stage::Resting { .. } => self.after_volley(target, wither.armoured),
            Stage::Flying {
                place,
                level,
                ticks,
            } => {
                if (place - feet).with_y(0.0).length() < WITHER_ARRIVED || ticks >= LONGEST_FLIGHT {
                    self.states.wither.keeps = Some((level, KEEPS_HEIGHT));
                    Stage::Shooting {
                        from: now + WITHER_SETTLE_TICKS,
                    }
                } else {
                    Stage::Flying {
                        place,
                        level,
                        ticks: ticks + 1,
                    }
                }
            }
            Stage::Aiming { dash, way } => {
                // Not before it gets up, and it aims anew until shortly before that.
                let dash = dash.max(now + u64::from(wither.down_for()));
                let aims = way.is_none() || now + WITHER_DASH_AIM_TICKS <= dash;
                let way = match target {
                    Some(target) if aims => Some(across(target.feet() - feet)),
                    _ => way,
                };
                match way {
                    Some(way) if now >= dash && !wither.falling => {
                        self.states.wither.dashes = false;
                        Stage::Dashing {
                            way,
                            left: WITHER_DASH_TICKS,
                        }
                    }
                    None if now >= dash && !wither.falling && !wither.lies() => {
                        Stage::Shooting { from: now }
                    }
                    way => Stage::Aiming { dash, way },
                }
            }
            Stage::Dashing { left: 0 | 1, .. } => Stage::Shooting {
                from: now + WITHER_SETTLE_TICKS,
            },
            Stage::Dashing { way, left } => Stage::Dashing {
                way,
                left: left - 1,
            },
        };
        self.states.wither.stage = next;
        self.states.wither.halts =
            matches!(stage, Stage::Dashing { .. }) && !matches!(next, Stage::Dashing { .. });
        if let Stage::Dashing { way, .. } = next {
            self.effects.dash = Some(way);
        }
    }

    /// Where the wither goes after a volley.
    fn after_volley(&mut self, target: Option<&Candidate>, armoured: bool) -> Stage {
        let now = self.tick;
        let stay = Stage::Shooting {
            from: now + WITHER_STAY_TICKS,
        };
        let Some(target) = target else {
            return Stage::Shooting { from: now };
        };
        if armoured {
            if self.states.wither.dashes {
                return Stage::Aiming {
                    dash: now + WITHER_DASH_WAIT_TICKS,
                    way: None,
                };
            }
            self.states.wither.dashes = true;
            return stay;
        }
        let feet = self.body.feet;
        let place = next_place(
            target.feet(),
            self.rng.gen_range(0.0..std::f64::consts::TAU),
        );
        // Straight up and across: a roof keeps it where it is.
        let height = hover_level(target, false).max(feet.y);
        let over = place.with_y(height);
        if !can_see(self.world, feet, over) {
            return stay;
        }
        Stage::Flying {
            place,
            level: feet.y.floor() + 0.5,
            ticks: 1,
        }
    }

    /// Where a side head is from the middle of the wither. Which of the two shoots is not
    /// known.
    fn side(&mut self) -> DVec3 {
        let (sin, cos) = f64::from(self.yaw).to_radians().sin_cos();
        let side = if self.rng.r#gen::<bool>() { 1.0 } else { -1.0 };
        DVec3::new(cos, 0.0, sin) * WITHER_SIDE_HEAD_ASIDE * side
    }

    /// The side heads' part of a tick in which the wither attacks `main` and may shoot if
    /// it is `open`.
    fn side_heads(&mut self, main: Option<Entity>, open: bool, hurts: u32) {
        let now = self.tick;
        let [before, mut kept] = self.states.wither.shown;
        if main.is_some() && before.is_some() && before != main {
            kept = before;
            self.states.wither.side_ready = now;
        }
        let goal = self.config::<NearestAttackableTargetGoal>();
        let other = kept
            .filter(|kept| Some(*kept) != main)
            .and_then(|kept| Candidate::of(self.world, kept))
            .filter(|kept| {
                goal.is_some_and(|goal| self.can_attack(&goal.base, kept, false).is_some())
            });
        if let Some(other) = &other
            && open
            && now >= self.states.wither.side_ready
            && self.sees(other)
        {
            let (least, most) = WITHER_SIDE_RELOAD_TICKS;
            self.states.wither.side_ready = now + self.rng.gen_range(least..=most);
            let aside = self.side();
            self.shoot_skull(aside, other.eye - DVec3::Y * WITHER_AIM_BELOW_EYE, false);
        }
        self.show_targets([main, other.map(|other| other.entity)]);

        let strays = self.states.wither.idle.look(now, open, hurts, self.rng);
        let difficulty = self.world.get_resource::<Difficulty>();
        if !strays || !matches!(difficulty, Some(Difficulty::Normal | Difficulty::Hard)) {
            return;
        }
        let (wide, high) = WITHER_RANDOM_AIM;
        let at = self.body.feet
            + DVec3::new(
                self.rng.gen_range(-wide..wide),
                self.rng.gen_range(-high..high),
                self.rng.gen_range(-wide..wide),
            );
        let aside = self.side();
        self.shoot_skull(aside, aside + at, true);
    }

    /// Tell the viewers whom the heads attack, when that changed.
    fn show_targets(&mut self, targets: [Option<Entity>; 2]) {
        if self.states.wither.shown != targets {
            self.states.wither.shown = targets;
            let [main, side] = targets;
            self.effects.heads = Some([main, side, None]);
        }
    }
}

/// Whether `mob` is a wither and `target` a ghast, which BDS's leaves alone although
/// the pack's target goal takes it.
pub(super) fn spares(world: &World, mob: Entity, target: Entity) -> bool {
    world.get::<Wither>(mob).is_some()
        && world
            .get::<MobKind>(target)
            .is_some_and(|kind| kind.0.identifier.as_ref() == GHAST)
}

/// The height over which a wither keeps its feet while it attacks `target`.
fn hover_level(target: &Candidate, armoured: bool) -> f64 {
    target.eye.y + if armoured { 0.0 } else { WITHER_HOVER_ABOVE }
}

impl WitherState {
    /// What moves the wither in this tick.
    pub fn course(&self, feet: DVec3, target: Option<&Candidate>, wither: &Wither) -> Course {
        let keep = |y| Course::Fly {
            way: DVec3::ZERO,
            y,
            tick: 0,
        };
        if wither.falling && !matches!(self.stage, Stage::Flying { .. }) {
            return match self.keeps {
                Some((y, KEEPS_HEIGHT)) => keep(y),
                _ => Course::Crash,
            };
        }
        if wither.lies() {
            return Course::Lie;
        }
        let level = target.map(|target| hover_level(target, wither.armoured));
        match self.stage {
            Stage::Flying {
                place,
                level,
                ticks,
            } => Course::Fly {
                way: across(place - feet),
                y: level,
                tick: ticks,
            },
            Stage::Dashing { way, .. } => Course::Dash {
                way,
                level: level.unwrap_or(feet.y),
            },
            _ if self.halts => Course::Halt { level },
            // On its height, without a push.
            _ => self.keeps.map_or(Course::Hover { level }, |(y, _)| keep(y)),
        }
    }
}

#[cfg(test)]
mod tests;
