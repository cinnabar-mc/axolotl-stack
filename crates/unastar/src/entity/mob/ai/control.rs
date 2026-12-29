//! Path following, the land move control, the look control and the jump
//! control of a mob.
//!
//! Goals hand paths to [`PathFollower`] and look targets to [`LookControl`].
//! Each tick the follower sets the move control's wanted position to the
//! next waypoint; the move control turns the body toward it, ramps the
//! speed and requests jumps; the look control turns the head; finally
//! [`travel`] converts speed and jump into velocity for the physics step.

use glam::DVec3;

use crate::entity::mob::constants::{
    FLY_REACH, JUMP_COOLDOWN_TICKS, LIQUID_JUMP_IMPULSE, LOOK_AIM_DROP, LOOK_ENTITY_PITCH_TURN,
    LOOK_IDLE_HEAD_TURN, LOOK_IDLE_PITCH_TURN, LOOK_PITCH_TURN, MOB_AIR_ACCELERATION,
    MOVE_ARRIVAL_FLOOR, MOVE_ARRIVE_DIST_SQ, MOVE_ARRIVE_HEIGHT, MOVE_DESCEND_CAP,
    MOVE_INPUT_DECAY, MOVE_JUMP_HEIGHT_IN_WATER, MOVE_SPEED_RAMP, NORMAL_GROUND_FRICTION,
    PATH_STUCK_CHECK_TICKS, PATH_STUCK_DISTANCE_FACTOR, PATH_WAYPOINT_REACH,
};
use crate::entity::navigation::{WalkMovement, WalkNavigation, WalkWaypoint};
use crate::registry::block::LiquidKind;

/// What the controls know about the mob this tick.
#[derive(Debug, Clone, Copy)]
pub struct Body {
    pub feet: DVec3,
    pub width: f64,
    pub height: f64,
    pub step_height: f64,
    pub on_ground: bool,
    pub liquid: Option<LiquidKind>,
    /// Current value of the movement speed attribute.
    pub movement: f32,
    /// Current value of the underwater movement attribute: the push per
    /// unit of forward input in water.
    pub underwater: f32,
    /// Current value of the lava movement attribute: the same in lava.
    pub lava: f32,
    /// Lava carries the mob (`PhysicsBody`'s `BlockTraits::lava_depth`).
    pub lava_walker: bool,
    /// The speed a jump climbs at where the mob stands: in a ladder or vines
    /// with `minecraft:can_climb`, in scaffolding with
    /// `minecraft:block_climber`.
    pub climb_speed: Option<f64>,
    /// The share of its jump the block under the mob leaves it.
    pub jump_scale: f64,
}

impl Body {
    pub fn centre(&self) -> DVec3 {
        self.feet + DVec3::Y * (self.height * 0.5)
    }

    /// Whether the mob is in a liquid that does not carry it: one that is
    /// carried steps and jumps as on the ground.
    fn wades(&self) -> bool {
        let carried = self.lava_walker && self.on_ground && self.liquid == Some(LiquidKind::Lava);
        self.liquid.is_some() && !carried
    }
}

/// Yaw (degrees) facing from the origin along `delta`: 0 faces +z, 90 faces −x.
pub fn yaw_toward(delta: DVec3) -> f32 {
    (delta.z.atan2(delta.x).to_degrees() - 90.0) as f32
}

/// Wrap an angle to `(-180, 180]` degrees.
pub fn wrap_degrees(angle: f32) -> f32 {
    let wrapped = angle.rem_euclid(360.0);
    if wrapped > 180.0 {
        wrapped - 360.0
    } else {
        wrapped
    }
}

/// Turn `from` toward `to` by at most `max` degrees.
pub fn rotate_towards(from: f32, to: f32, max: f32) -> f32 {
    let delta = wrap_degrees(to - from).clamp(-max, max);
    wrap_degrees(from + delta)
}

/// Unit forward vector of a body yaw.
pub(super) fn forward(yaw: f32) -> DVec3 {
    let radians = f64::from(yaw).to_radians();
    DVec3::new(-radians.sin(), 0.0, radians.cos())
}

/// Whether a body at `feet` moving at `velocity` toward `wanted` makes no
/// headway along `yaw` although the waypoint is still across from it: the
/// last move ran into a wall ahead.
pub fn blocked_ahead(
    feet: DVec3,
    wanted: Option<DVec3>,
    velocity: DVec3,
    yaw: f32,
    width: f64,
) -> bool {
    let Some(wanted) = wanted else {
        return false;
    };
    let across = (wanted - feet).with_y(0.0).length();
    across > width / 2.0 && velocity.dot(forward(yaw)) < BLOCKED_HEADWAY
}

/// A lava walker this far above a waypoint has not come down to it yet.
const LAVA_LEDGE: f64 = 1.0e-3;

/// Headway per tick below which a mob counts as blocked.
const BLOCKED_HEADWAY: f64 = 1.0e-3;

/// The land move control.
#[derive(Debug, Default)]
pub struct MoveControl {
    /// Position the mob walks toward.
    pub wanted: Option<DVec3>,
    pub speed_multiplier: f32,
    /// Whether `wanted` is the last node of the path (arrival slow-down).
    pub final_node: bool,
    /// The path is done; a flyer is still pushed to where it ended.
    pub ended: bool,
    /// Current speed; also the forward input of the travel step.
    pub speed: f32,
    pub jump_cooldown: u32,
    /// `wanted` is a swim waypoint: in water the mob pushes straight at it
    /// (pitch included) and has no gravity (`navigation::swim`).
    pub swim: bool,
    /// Sine of the pitch from the feet to a swim waypoint, set by [`tick`].
    ///
    /// [`tick`]: MoveControl::tick
    pub swim_pitch: f64,
}

impl MoveControl {
    pub fn set_wanted(&mut self, position: DVec3, speed_multiplier: f32, final_node: bool) {
        self.wanted = Some(position);
        self.speed_multiplier = speed_multiplier;
        self.final_node = final_node;
        self.ended = false;
        self.swim = false;
    }

    /// [`set_wanted`](Self::set_wanted) for a swim waypoint.
    pub fn set_swim_wanted(&mut self, position: DVec3, speed_multiplier: f32, final_node: bool) {
        self.set_wanted(position, speed_multiplier, final_node);
        self.swim = true;
    }

    /// Whether the mob swims this tick: a swim waypoint while in water.
    pub fn swimming(&self, body: &Body) -> bool {
        self.swim && self.wanted.is_some() && body.liquid == Some(LiquidKind::Water)
    }

    /// Advance one tick: update speed, turn `yaw` (the body yaw) and return
    /// whether a jump is requested.
    pub fn tick(&mut self, body: &Body, yaw: &mut f32, max_turn: f32) -> bool {
        let Some(wanted) = self.wanted else {
            self.speed = 0.0;
            return false;
        };
        let target = body.movement * self.speed_multiplier;
        // Distance is measured from the feet on the ground, from the box
        // centre in the air.
        let reference = if body.on_ground {
            body.feet
        } else {
            body.centre()
        };
        let swimming = self.swimming(body);
        let reference = if swimming { body.feet } else { reference };
        let distance_sq = (wanted - reference).length_squared();
        let rise = wanted.y - body.feet.y;
        self.swim_pitch = if swimming && distance_sq > 0.0 {
            rise / distance_sq.sqrt()
        } else {
            0.0
        };
        // A climb goes on until the feet are level with the waypoint: a block
        // the mob climbs has no ledge to step up.
        let climbing = body.climb_speed.is_some();
        let arrive_height = if climbing {
            MOVE_JUMP_HEIGHT_IN_WATER
        } else {
            MOVE_ARRIVE_HEIGHT
        };
        // Beside lava its surface is so little below the shore that the mob
        // would arrive with half its box still ashore.
        let ashore = body.lava_walker && rise < -LAVA_LEDGE;
        if distance_sq < MOVE_ARRIVE_DIST_SQ && rise < arrive_height && !ashore {
            self.wanted = None;
            self.speed = 0.0;
            return false;
        }

        let previous = self.speed;
        let mut goal = target;
        if self.final_node && distance_sq < 1.0 {
            goal = (target * distance_sq as f32).max(MOVE_ARRIVAL_FLOOR * target);
        }
        let mut speed = if goal <= previous {
            goal
        } else {
            (previous + MOVE_SPEED_RAMP * target).min(goal)
        };
        if rise < 0.0 && !swimming {
            speed = speed.min(MOVE_DESCEND_CAP);
        }
        self.speed = speed;

        let delta = wanted - body.feet;
        let horizontal_sq = delta.x * delta.x + delta.z * delta.z;
        let dead_zone = (body.width * 0.25).clamp(0.05, 0.25);
        if horizontal_sq > dead_zone * dead_zone {
            // A mob still accelerating may turn faster, up to twice max_turn.
            let limit = if previous < target {
                if previous > 0.0 {
                    (max_turn * target / previous).clamp(max_turn, 2.0 * max_turn)
                } else {
                    2.0 * max_turn
                }
            } else {
                max_turn
            };
            *yaw = rotate_towards(*yaw, yaw_toward(delta), limit);
        }

        let jump_height = if body.wades() || climbing {
            MOVE_JUMP_HEIGHT_IN_WATER
        } else {
            body.step_height
        };
        rise > jump_height && horizontal_sq < body.width.max(1.0)
    }
}

/// Head look requests. A goal sets a target every tick it wants to look;
/// without one the head turns back toward the body.
#[derive(Debug, Default)]
pub struct LookControl {
    /// The point, and how fast the yaw and the pitch turn to it.
    target: Option<(DVec3, f32, f32)>,
    /// The target is one it aims at ([`Self::aim_at`]).
    aims: bool,
}

impl LookControl {
    pub fn look_at(&mut self, point: DVec3, yaw_speed: f32) {
        self.target = Some((point, yaw_speed, LOOK_PITCH_TURN));
    }

    /// [`look_at`](Self::look_at) of a goal that says how fast the pitch turns
    /// (`x_max_rotation`). A swimmer, whose pitch is else the way it swims, nods to it too.
    pub fn aim_at(&mut self, point: DVec3, yaw_speed: f32, pitch_speed: f32) {
        self.target = Some((point, yaw_speed, pitch_speed));
        self.aims = true;
    }

    /// Whether it aims at something this tick; asked once.
    pub fn takes_aim(&mut self) -> bool {
        std::mem::take(&mut self.aims)
    }

    /// [`look_at`](Self::look_at) as `behavior.look_at_entity` does, which nods
    /// more slowly.
    pub fn glance_at(&mut self, point: DVec3, yaw_speed: f32) {
        self.target = Some((point, yaw_speed, LOOK_ENTITY_PITCH_TURN));
    }

    /// Take the point a goal looked at this tick (the float control turns the
    /// whole mob to it).
    pub fn take_point(&mut self) -> Option<DVec3> {
        self.target.take().map(|(point, ..)| point)
    }

    /// Turn the head of a mob with its feet at `feet` and its eyes `eyes` over
    /// them, whose pitch was `pitch`; its new pitch.
    pub fn tick(
        &mut self,
        feet: DVec3,
        eyes: f64,
        body_yaw: f32,
        head_yaw: &mut f32,
        pitch: f32,
    ) -> f32 {
        let Some((point, speed, nod)) = self.target.take() else {
            *head_yaw = rotate_towards(*head_yaw, body_yaw, LOOK_IDLE_HEAD_TURN);
            return rotate_towards(pitch, 0.0, LOOK_IDLE_PITCH_TURN);
        };
        let delta = point - feet;
        let across = delta.x.hypot(delta.z);
        if across * across > 1.0e-7 {
            *head_yaw = rotate_towards(*head_yaw, yaw_toward(delta), speed);
        }
        let down = eyes + LOOK_AIM_DROP - delta.y;
        let wanted = down.atan2(across).to_degrees() as f32;
        rotate_towards(pitch, wanted, nod)
    }
}

/// Follows a walk path by feeding its waypoints to the move control.
#[derive(Debug, Default)]
pub struct PathFollower {
    path: WalkNavigation,
    index: usize,
    active: bool,
    speed_multiplier: f32,
    stuck_ticks: u32,
    stuck_from: DVec3,
}

impl PathFollower {
    /// Follow `path` (swapped in; `path` receives the old buffer).
    pub fn install(&mut self, path: &mut WalkNavigation, speed_multiplier: f32, feet: DVec3) {
        std::mem::swap(&mut self.path, path);
        // The first waypoint is the start position.
        self.index = 1;
        self.active = true;
        self.speed_multiplier = speed_multiplier;
        self.stuck_ticks = 0;
        self.stuck_from = feet;
    }

    /// Drop the path and stop moving.
    pub fn stop(&mut self, control: &mut MoveControl) {
        self.active = false;
        self.path.clear();
        control.wanted = None;
    }

    /// Change the speed of the path being followed.
    pub fn set_speed(&mut self, speed_multiplier: f32) {
        self.speed_multiplier = speed_multiplier;
    }

    pub fn is_done(&self) -> bool {
        !self.active || self.index >= self.path.waypoints.len()
    }

    /// The index of the waypoint being walked to and every waypoint of the
    /// path, while one is followed.
    pub fn current(&self) -> Option<(usize, &[WalkWaypoint])> {
        (!self.is_done()).then_some((self.index, self.path.waypoints.as_slice()))
    }

    /// Where the path being followed leads to ([`WalkNavigation::goal`]).
    pub fn goal(&self) -> Option<DVec3> {
        self.path.goal().filter(|_| !self.is_done())
    }

    /// Count the waypoint being walked to as reached.
    pub fn skip_waypoint(&mut self) {
        self.index += 1;
    }

    /// One tick of path following. `door_hold`: a door this door breaker
    /// may break stands across the path at the current waypoint; the stuck
    /// check then keeps the path, as the native follower does.
    pub fn tick(&mut self, body: &Body, control: &mut MoveControl, door_hold: bool) {
        if self.is_done() {
            self.active = false;
            return;
        }
        // Every waypoint ahead on the mob's block level that the feet are
        // horizontally within reach of counts as passed.
        let reach = (body.width * 0.5).max(PATH_WAYPOINT_REACH);
        let level = body.feet.y.floor();
        for (k, waypoint) in self.path.waypoints.iter().enumerate().skip(self.index) {
            let node = waypoint.feet;
            if matches!(waypoint.movement, WalkMovement::Swim | WalkMovement::Fly) {
                // A swim or flight waypoint is passed within reach in three
                // dimensions.
                let reach = if waypoint.movement == WalkMovement::Fly {
                    FLY_REACH
                } else {
                    reach
                };
                if body.feet.distance_squared(node) < reach * reach {
                    self.index = k + 1;
                    continue;
                }
                break;
            }
            if node.y.floor() != level {
                break;
            }
            let (dx, dz) = (body.feet.x - node.x, body.feet.z - node.z);
            if dx * dx + dz * dz < reach * reach {
                self.index = k + 1;
            }
        }
        if self.index >= self.path.waypoints.len() {
            self.active = false;
            control.ended = true;
            return;
        }
        let last = self.index == self.path.waypoints.len() - 1;
        let waypoint = self.path.waypoints[self.index];
        if waypoint.movement == WalkMovement::Swim
            || (body.liquid.is_some() && self.path.waypoints[0].movement == WalkMovement::Swim)
        {
            control.set_swim_wanted(waypoint.feet, self.speed_multiplier, last);
        } else {
            control.set_wanted(waypoint.feet, self.speed_multiplier, last);
        }

        self.stuck_ticks += 1;
        if self.stuck_ticks >= PATH_STUCK_CHECK_TICKS {
            let speed = body.movement * self.speed_multiplier;
            let speed = if speed >= 1.0 { speed } else { speed * speed };
            let min_travel =
                f64::from(speed * PATH_STUCK_CHECK_TICKS as f32 * PATH_STUCK_DISTANCE_FACTOR);
            if !door_hold && body.feet.distance_squared(self.stuck_from) < min_travel * min_travel {
                self.stop(control);
                return;
            }
            self.stuck_ticks = 0;
            self.stuck_from = body.feet;
        }
    }
}

/// The travel step: jump, then accelerate along the body yaw by the forward
/// input, the move control's speed × [`MOVE_INPUT_DECAY`] (at most 1). On
/// the ground the acceleration is `speed × (0.546 / (friction × 0.91))³`
/// times the input; in the air it is [`MOB_AIR_ACCELERATION`] times the
/// input; in liquid the underwater speed attribute replaces it, pushed
/// along the pitch to the waypoint for a swimmer (BDS 1.26.51 drowned:
/// 0.06 × 0.23 × 0.98 a tick along the line to its target's feet), and in
/// lava the lava speed attribute does. A jump in liquid is the small liquid
/// impulse, except that a swimmer `blocked` by a wall jumps its full jump out
/// of the water, and so does a mob that lava carries. A jump in a block the mob
/// climbs is the climb, also on the ground, as the player's jump key climbs
/// there (`unastar_rules::movement`). `body.on_ground` and
/// `block_friction` describe the mob before this tick's move. Returns the
/// new velocity.
#[allow(clippy::too_many_arguments)]
pub fn travel(
    body: &Body,
    control: &mut MoveControl,
    jump: bool,
    blocked: bool,
    jump_power: f32,
    yaw: f32,
    block_friction: f64,
    velocity: DVec3,
) -> DVec3 {
    use crate::entity::mob::constants::LIVING_FRICTION_FACTOR;
    let mut velocity = velocity;
    if jump {
        if body.wades() && !(control.swimming(body) && blocked) {
            velocity.y += LIQUID_JUMP_IMPULSE;
        } else if let (Some(climb), None) = (body.climb_speed, body.liquid) {
            velocity.y = climb;
        } else if (body.on_ground || body.liquid.is_some()) && control.jump_cooldown == 0 {
            velocity.y = velocity.y.max(f64::from(jump_power) * body.jump_scale);
            control.jump_cooldown = JUMP_COOLDOWN_TICKS;
        }
    }
    control.jump_cooldown = control.jump_cooldown.saturating_sub(1);

    let speed = f64::from(control.speed);
    if speed == 0.0 {
        return velocity;
    }
    let amount = match body.liquid {
        Some(LiquidKind::Water) => f64::from(body.underwater),
        Some(LiquidKind::Lava) => f64::from(body.lava),
        None if body.on_ground => {
            let friction = block_friction * LIVING_FRICTION_FACTOR;
            speed * (NORMAL_GROUND_FRICTION / friction).powi(3)
        }
        None => MOB_AIR_ACCELERATION,
    };
    // The forward input is the decayed speed, normalised when above 1.
    let input = speed * f64::from(MOVE_INPUT_DECAY);
    let input = input.abs().min(1.0) * input.signum();
    if control.swimming(body) {
        // A swimmer pushes straight at its waypoint, pitch included.
        let pitch = control.swim_pitch.clamp(-1.0, 1.0);
        let along = forward(yaw) * (1.0 - pitch * pitch).sqrt() + DVec3::Y * pitch;
        return velocity + along * (amount * input);
    }
    velocity + forward(yaw) * (amount * input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaw_faces_bedrock_axes() {
        assert!((yaw_toward(DVec3::Z) - 0.0).abs() < 1e-4);
        assert!((wrap_degrees(yaw_toward(DVec3::NEG_X)) - 90.0).abs() < 1e-4);
        assert!((wrap_degrees(yaw_toward(DVec3::X)) + 90.0).abs() < 1e-4);
        let f = forward(90.0);
        assert!((f.x + 1.0).abs() < 1e-9 && f.z.abs() < 1e-9);
    }

    #[test]
    fn rotation_is_limited_and_wraps() {
        assert_eq!(rotate_towards(170.0, -170.0, 30.0), -170.0);
        assert_eq!(rotate_towards(0.0, 90.0, 30.0), 30.0);
        assert_eq!(rotate_towards(0.0, -90.0, 10.0), -10.0);
    }

    fn body() -> Body {
        Body {
            feet: DVec3::ZERO,
            width: 0.9,
            height: 1.3,
            step_height: 0.5625,
            on_ground: true,
            liquid: None,
            movement: 0.25,
            underwater: 0.02,
            lava: 0.02,
            lava_walker: false,
            climb_speed: None,
            jump_scale: 1.0,
        }
    }

    #[test]
    fn speed_ramps_by_a_tenth_of_the_target_and_stops_on_arrival() {
        let mut control = MoveControl::default();
        control.set_wanted(DVec3::new(0.0, 0.0, 10.0), 0.8, false);
        let mut yaw = 0.0;
        let mut speeds = Vec::new();
        for _ in 0..12 {
            control.tick(&body(), &mut yaw, 30.0);
            speeds.push(control.speed);
        }
        assert!((speeds[0] - 0.02).abs() < 1e-6, "{speeds:?}");
        assert!((speeds[4] - 0.1).abs() < 1e-6, "{speeds:?}");
        assert!((speeds[11] - 0.2).abs() < 1e-6, "{speeds:?}");
        control.set_wanted(DVec3::new(0.0, 0.0, 0.2), 0.8, true);
        assert!(!control.tick(&body(), &mut yaw, 30.0));
        assert_eq!(control.wanted, None);
        assert_eq!(control.speed, 0.0);
    }

    #[test]
    fn jump_requested_for_a_close_higher_waypoint_only() {
        let mut control = MoveControl::default();
        let mut yaw = 0.0;
        control.set_wanted(DVec3::new(0.0, 1.0, 0.9), 1.0, false);
        assert!(control.tick(&body(), &mut yaw, 30.0));
        control.set_wanted(DVec3::new(0.0, 0.5, 0.9), 1.0, false);
        assert!(!control.tick(&body(), &mut yaw, 30.0), "a slab is stepped");
        control.set_wanted(DVec3::new(0.0, 1.0, 3.0), 1.0, false);
        assert!(
            !control.tick(&body(), &mut yaw, 30.0),
            "too far to jump yet"
        );
    }

    #[test]
    fn a_climb_is_requested_until_the_feet_are_level_with_the_waypoint() {
        let mut yaw = 0.0;
        for (climb_speed, rise, climbs) in [
            (Some(0.15), 0.5, true),
            (Some(0.15), 0.1, true),
            (Some(0.15), 0.0, false),
            (None, 0.5, false),
        ] {
            let body = Body {
                climb_speed,
                ..body()
            };
            let mut control = MoveControl::default();
            control.set_wanted(DVec3::new(0.0, rise, 0.2), 1.0, false);
            assert_eq!(
                control.tick(&body, &mut yaw, 30.0),
                climbs,
                "{climb_speed:?} {rise}"
            );
        }
    }

    #[test]
    fn ground_acceleration_on_normal_blocks_is_decayed_speed_squared() {
        let mut control = MoveControl {
            speed: 0.2,
            ..MoveControl::default()
        };
        let v = travel(
            &body(),
            &mut control,
            false,
            false,
            0.42,
            0.0,
            0.6,
            DVec3::ZERO,
        );
        assert!((v.z - 0.98 * 0.04).abs() < 1e-6, "{v}");
        assert!(v.x.abs() < 1e-12);
    }

    /// In a block the mob climbs, a jump climbs at the block's speed, from
    /// the ground and in the air, tick after tick.
    #[test]
    fn a_jump_in_a_climbable_block_climbs() {
        for on_ground in [true, false] {
            let body = Body {
                on_ground,
                climb_speed: Some(0.15),
                ..body()
            };
            let mut control = MoveControl::default();
            for _ in 0..3 {
                let v = travel(
                    &body,
                    &mut control,
                    true,
                    false,
                    0.42,
                    0.0,
                    0.6,
                    DVec3::new(0.0, -0.0784, 0.0),
                );
                assert_eq!(v.y, 0.15, "on ground: {on_ground}");
            }
        }
    }

    #[test]
    fn air_acceleration_is_a_fiftieth_of_the_decayed_speed() {
        let mut control = MoveControl {
            speed: 0.3125,
            ..MoveControl::default()
        };
        let airborne = Body {
            on_ground: false,
            ..body()
        };
        let v = travel(
            &airborne,
            &mut control,
            false,
            false,
            0.42,
            0.0,
            0.6,
            DVec3::ZERO,
        );
        assert!((v.z - 0.02 * 0.98 * 0.3125).abs() < 1e-9, "{v}");
    }

    /// The cow BDS 1.26.51 tempted with wheat over a one-block step
    /// (`combat/testdata/bds-1.26.51-knockback.json`): from rest it walks up
    /// to speed 0.3125 in ten ticks, then jumps; it clears the step top on
    /// tick 26 and lands on tick 32. Each tick's gain is its move minus the
    /// previous move × the friction of where it stood before that move.
    #[test]
    fn walking_and_airborne_gains_match_the_tempted_bds_cow() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../combat/testdata/bds-1.26.51-knockback.json"
        ))
        .unwrap();
        let rows = fixture["trials"]["cow|tempt-step-plain|natural"]["positions"]
            .as_array()
            .unwrap();
        let x = |tick: usize| rows[tick][0].as_f64().unwrap();
        let grounded = |tick: usize| rows[tick][3].as_u64().unwrap() == 1;
        let gain = |tick: usize| {
            let friction = if grounded(tick - 2) { 0.546 } else { 0.91 };
            (x(tick) - x(tick - 1)) - friction * (x(tick - 1) - x(tick - 2))
        };
        // The cow faces +x (yaw -90) and is tempted at 1.25 × 0.25.
        let measured_gain = |on_ground: bool, speed: f32| {
            let mut control = MoveControl {
                speed,
                ..MoveControl::default()
            };
            let body = Body {
                on_ground,
                ..body()
            };
            travel(
                &body,
                &mut control,
                false,
                false,
                0.42,
                -90.0,
                0.6,
                DVec3::ZERO,
            )
            .x
        };
        let mut control = MoveControl::default();
        let mut yaw = -90.0;
        control.set_wanted(DVec3::new(100.0, 0.0, 0.0), 1.25, false);
        for tick in 2..=11 {
            assert!(grounded(tick - 2) && grounded(tick));
            control.tick(&body(), &mut yaw, 30.0);
            let ours = measured_gain(true, control.speed);
            assert!(
                (ours - gain(tick)).abs() < 2e-6,
                "tick {tick}: {ours}, BDS {}",
                gain(tick)
            );
        }
        assert_eq!(control.speed, 0.3125);
        // First tick clear of the step: its top is still above the feet.
        assert!(!grounded(24) && !grounded(25));
        let ours = measured_gain(false, 0.3125);
        assert!(
            (ours - gain(26)).abs() < 2e-6,
            "tick 26: {ours}, BDS {}",
            gain(26)
        );
        // Above the step top the speed is capped until the cow lands.
        control.set_wanted(DVec3::new(100.0, -0.2, 0.0), 1.25, false);
        for tick in 27..=32 {
            assert!(!grounded(tick - 1));
            control.tick(&body(), &mut yaw, 30.0);
            let ours = measured_gain(false, control.speed);
            assert!(
                (ours - gain(tick)).abs() < 2e-6,
                "tick {tick}: {ours}, BDS {}",
                gain(tick)
            );
        }
    }

    #[test]
    fn a_mob_above_its_wanted_position_drops_to_the_descend_cap_at_once() {
        let mut yaw = 0.0;
        for target_speed in [0.3125, 0.4375] {
            let mut control = MoveControl {
                speed: target_speed,
                ..MoveControl::default()
            };
            control.set_wanted(DVec3::new(0.0, -0.01, 3.0), target_speed / 0.25, false);
            control.tick(&body(), &mut yaw, 30.0);
            assert_eq!(control.speed, MOVE_DESCEND_CAP, "from {target_speed}");
            // Back on its level the speed ramps up again from the cap.
            control.set_wanted(DVec3::new(0.0, 0.0, 3.0), target_speed / 0.25, false);
            control.tick(&body(), &mut yaw, 30.0);
            let ramped = MOVE_DESCEND_CAP + MOVE_SPEED_RAMP * target_speed;
            assert!((control.speed - ramped).abs() < 1e-6, "{}", control.speed);
        }
    }

    fn follow(points: &[DVec3]) -> (PathFollower, MoveControl) {
        let waypoint = |&feet: &DVec3| WalkWaypoint {
            feet,
            movement: WalkMovement::Walk,
            lift_height: 0.0,
        };
        let mut path = WalkNavigation::new(points.iter().map(waypoint).collect());
        let mut follower = PathFollower::default();
        follower.install(&mut path, 1.0, points[0]);
        let mut control = MoveControl::default();
        follower.tick(&body(), &mut control, false);
        (follower, control)
    }

    #[test]
    fn every_waypoint_within_reach_on_the_level_is_passed() {
        // The cow's 0.9 width reaches max(0.45, 0.6) = 0.6.
        let (follower, control) = follow(&[
            DVec3::ZERO,
            DVec3::new(0.3, 0.0, 0.3),
            DVec3::new(0.55, 0.0, 0.0),
            DVec3::new(0.0, 0.0, 0.65),
            DVec3::new(2.0, 0.0, 0.0),
        ]);
        assert_eq!(follower.index, 3);
        assert_eq!(control.wanted, Some(DVec3::new(0.0, 0.0, 0.65)));
    }

    #[test]
    fn a_waypoint_on_another_level_ends_the_reach_check() {
        let (follower, _) = follow(&[
            DVec3::ZERO,
            DVec3::new(0.2, 1.0, 0.0),
            DVec3::new(0.3, 0.0, 0.0),
        ]);
        assert_eq!(follower.index, 1);
    }
}
