//! Flyers with a path: mobs with `minecraft:navigation.hover` (the bee, the
//! allay) or `minecraft:navigation.fly` (the parrot). This module holds their
//! paths, their move control and the goals `behavior.random_hover` and
//! `behavior.random_fly`; every other goal that asks for a path gets a flying
//! one through [`GoalContext::path_to`]. Any mob gets all of it by carrying
//! the components.
//!
//! **Paths.** In open air a flyer heads straight for its goal, and nothing is
//! searched. Otherwise the search of `navigation::swim` runs with the air as
//! the water: a cell is open when nothing in it collides, hurts or, with
//! `avoid_water`, is water. A search keeps at most [`FLY_NODE_BUDGET`] nodes;
//! a mob searches once in [`FLY_SEARCH_TICKS`] and all flyers together keep
//! [`FLY_NODES_PER_TICK`] a tick ([`FlightBudget`]), so a swarm's searches
//! spread over the ticks.
//!
//! **Move control** (BDS 1.26.71, `docs/research/flyers-bds-1.26.71.md`). The
//! mob's box is pushed toward the middle of the waypoint's cell. The air takes
//! 0.09 of its motion sideways and nothing up or down.
//!
//! - *Hovering* mobs also keep only [`HOVER_KEPT`] on every axis. Sideways the
//!   push is `0.98 x flying_speed x speed`, up or down `0.98 x flying_speed x`
//!   the way left, at most the speed. That speed is `flying_speed x multiplier`:
//!   what the mob's `minecraft:movement` says does not matter. It builds up in
//!   ten ticks and falls to half within a block of the path's end.
//! - Mobs with `navigation.fly` are pushed by their `flying_speed` straight at
//!   the waypoint, whatever their movement and the multiplier, and face it at
//!   once. With nowhere to go they come down.
//!
//! Past the end of its path a mob is still pushed to it, but loses most of its
//! motion every tick. In a liquid none was measured.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::control::{Body, MoveControl, rotate_towards, yaw_toward};
use super::goals::{Goal, GoalContext};
use super::path::{air_cell, find_flight};
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::{AirNavigation, FlyingSpeed, RandomFlyGoal, RandomHoverGoal};
use crate::entity::mob::constants::{
    FLY_DESCENT_KEPT, FLY_GROUND_SEARCH, FLY_KEPT_AT_END, FLY_NODE_BUDGET, FLY_NODES_PER_TICK,
    FLY_RETRY_TICKS, FLY_SEARCH_TICKS, FLY_STOP_DIST, HOVER_KEPT, HOVER_KEPT_AT_END, HOVER_PLUMB,
    LIQUID_JUMP_IMPULSE, LIVING_GRAVITY, LIVING_VERTICAL_DRAG, MOB_AIR_ACCELERATION,
    MOVE_ARRIVAL_FLOOR, MOVE_INPUT_DECAY, MOVE_SPEED_RAMP, PATH_MAX_RANGE, RANDOM_FLY_INTERVAL,
    RANDOM_POS_ATTEMPTS,
};
use crate::entity::navigation::{WalkMovement, WalkWaypoint};
use crate::entity::systems::BlockSource;
use crate::registry::block::LiquidKind;

/// What a flyer keeps between ticks.
#[derive(Debug, Default)]
pub struct AirState {
    /// The next tick a path may be searched.
    search_at: u64,
}

/// The search nodes the flyers of a tick have kept.
#[derive(Resource, Debug, Default)]
pub struct FlightBudget {
    tick: AtomicU64,
    kept: AtomicUsize,
}

impl FlightBudget {
    /// Whether another search fits into `tick`.
    fn allows(&self, tick: u64) -> bool {
        if self.tick.swap(tick, Ordering::Relaxed) != tick {
            self.kept.store(0, Ordering::Relaxed);
        }
        self.kept.load(Ordering::Relaxed) + FLY_NODE_BUDGET <= FLY_NODES_PER_TICK
    }

    fn keep(&self, nodes: usize) {
        self.kept.fetch_add(nodes, Ordering::Relaxed);
    }
}

/// How a flyer moves before this tick's push.
#[derive(Debug, Clone, Copy)]
pub(super) struct Motion {
    pub yaw: f32,
    pub velocity: DVec3,
    pub max_turn: f32,
    /// Its `minecraft:flying_speed`.
    pub flying_speed: f64,
    pub navigation: AirNavigation,
    /// A goal asked for a jump: up through a liquid.
    pub jump: bool,
}

/// The mob's `minecraft:flying_speed`, else the push of a mob without one.
pub(super) fn flying_speed(mob: EntityRef<'_>) -> f64 {
    mob.get::<FlyingSpeed>()
        .map_or(MOB_AIR_ACCELERATION, |speed| f64::from(speed.0))
}

/// How far above the floor of its cell a flyer's feet are when it is there: a
/// hovering mob's box is in the middle of the cell, and one with
/// `navigation.fly` has its feet there. One higher than a block stands on the
/// floor; ours.
fn lift(navigation: AirNavigation, height: f64) -> f64 {
    match navigation {
        AirNavigation::Hover => ((1.0 - height) / 2.0).max(0.0),
        AirNavigation::Fly => 0.5,
    }
}

/// One tick of the move control: the body yaw and the velocity after it.
pub(super) fn steer(body: &Body, movement: &mut MoveControl, motion: Motion) -> (f32, DVec3) {
    let mut velocity = motion.velocity;
    if motion.jump && body.liquid.is_some() {
        velocity.y += LIQUID_JUMP_IMPULSE;
    }
    let way = movement.wanted.map(|wanted| wanted - body.feet);
    let there = way.is_some_and(|way| movement.ended && way.length() < FLY_STOP_DIST);
    if there {
        movement.wanted = None;
        velocity = DVec3::ZERO;
    }
    match motion.navigation {
        AirNavigation::Hover => hover(body, movement, motion, velocity),
        AirNavigation::Fly => fly(body, movement, motion, velocity),
    }
}

fn hover(body: &Body, movement: &mut MoveControl, motion: Motion, velocity: DVec3) -> (f32, DVec3) {
    let Some(wanted) = movement.wanted else {
        movement.speed = 0.0;
        return (motion.yaw, velocity * HOVER_KEPT);
    };
    let way = wanted - body.feet;
    let own = motion.flying_speed as f32;
    let target = own * movement.speed_multiplier;
    let left = way.length_squared() as f32;
    let goal = if movement.final_node && left < 1.0 {
        target * left.max(MOVE_ARRIVAL_FLOOR)
    } else {
        target
    };
    movement.speed = goal.min(movement.speed + MOVE_SPEED_RAMP * target);
    let kept = if movement.ended {
        HOVER_KEPT_AT_END
    } else {
        HOVER_KEPT
    };
    let push = |speed: f64| motion.flying_speed * speed * f64::from(MOVE_INPUT_DECAY);
    let mut velocity = velocity * kept;
    let mut yaw = motion.yaw;
    let level = way.with_y(0.0);
    if level.length() > HOVER_PLUMB {
        velocity += level.normalize() * push(f64::from(movement.speed));
        yaw = rotate_towards(yaw, yaw_toward(way), motion.max_turn);
    }
    let most = f64::from(target);
    velocity.y += push(way.y.clamp(-most, most));
    (yaw, velocity)
}

fn fly(
    body: &Body,
    movement: &mut MoveControl,
    motion: Motion,
    mut velocity: DVec3,
) -> (f32, DVec3) {
    let Some(wanted) = movement.wanted else {
        movement.speed = 0.0;
        if !body.on_ground && body.liquid.is_none() {
            velocity.y = (velocity.y - LIVING_GRAVITY) * LIVING_VERTICAL_DRAG;
            if velocity.y < 0.0 {
                velocity.y *= FLY_DESCENT_KEPT;
            }
        }
        return (motion.yaw, velocity);
    };
    let way = wanted - body.feet;
    movement.speed = body.movement * movement.speed_multiplier;
    if movement.ended {
        velocity *= FLY_KEPT_AT_END;
    }
    velocity += way.normalize_or_zero() * motion.flying_speed;
    let yaw = if way.x.hypot(way.z) > HOVER_PLUMB {
        yaw_toward(way)
    } else {
        motion.yaw
    };
    (yaw, velocity)
}

/// The specs of the flying goals `entity` carries.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let goals = [
        entity
            .get::<RandomHoverGoal>()
            .map(|g| (Goal::RandomHover, g.priority, g.controls)),
        entity
            .get::<RandomFlyGoal>()
            .map(|g| (Goal::RandomFly, g.priority, g.controls)),
    ];
    out.extend(
        goals
            .into_iter()
            .flatten()
            .map(|(goal, priority, controls)| GoalSpec {
                id: goal.id(),
                kind: GoalKind::Normal,
                priority,
                controls,
            }),
    );
}

/// The feet of a mob in the middle of `cell`.
fn foot(cell: IVec3) -> DVec3 {
    cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)
}

const SIDES: [IVec3; 6] = [
    IVec3::Y,
    IVec3::X,
    IVec3::Z,
    IVec3::NEG_X,
    IVec3::NEG_Z,
    IVec3::NEG_Y,
];

impl GoalContext<'_> {
    /// Whether the mob's paths lead through the air.
    pub(super) fn flies(&self) -> bool {
        self.config::<AirNavigation>().is_some()
    }

    /// Whether a flyer may ask for a path this tick; `true` for the others.
    pub(super) fn may_search(&self) -> bool {
        !self.flies()
            || (self.tick >= self.states.air.search_at
                && self
                    .world
                    .get_resource::<FlightBudget>()
                    .is_none_or(|budget| budget.allows(self.tick)))
    }

    /// Whether the mob flies through `cell`.
    fn open_air(&self, cell: IVec3) -> bool {
        let in_water = self.body.liquid == Some(LiquidKind::Water);
        air_cell(self.world, self.table, &self.policy, in_water, cell)
    }

    /// Whether the mob's box fits at `feet` and all along the way to there.
    fn clear_flight(&self, feet: DVec3) -> bool {
        let way = feet - self.body.feet;
        let steps = (way.length() * 2.0).ceil().max(1.0) as u32;
        let own = self.aabb();
        (1..=steps).all(|step| {
            let moved = own.offset(way * (f64::from(step) / f64::from(steps)));
            let min = moved.min.floor().as_ivec3();
            let max = (moved.max - DVec3::splat(1.0e-7)).floor().as_ivec3();
            (min.x..=max.x).all(|x| {
                (min.y..=max.y).all(|y| (min.z..=max.z).all(|z| self.open_air(IVec3::new(x, y, z))))
            })
        })
    }

    /// Stage a flight to `goal`, or as far toward it as a path reaches; one
    /// inside a block ends in the open cell beside it that is nearest, one
    /// inside a hill above it.
    pub(super) fn fly_to(&mut self, goal: DVec3) -> bool {
        if !goal.is_finite() || !self.may_search() {
            return false;
        }
        let feet = self.body.feet;
        let way = goal - feet;
        // Within the search's range with room to go around something.
        let reach = PATH_MAX_RANGE * 0.75;
        let cell = (feet + way.clamp_length_max(reach)).floor().as_ivec3();
        let mut goal = foot(cell);
        if !self.open_air(cell) {
            let beside = SIDES
                .iter()
                .map(|side| cell + *side)
                .filter(|beside| self.open_air(*beside))
                .map(foot)
                .min_by(|a, b| {
                    let (a, b) = (a.distance_squared(feet), b.distance_squared(feet));
                    a.total_cmp(&b)
                })
                .or_else(|| {
                    (2..=FLY_GROUND_SEARCH)
                        .map(|up| cell + IVec3::Y * up)
                        .find(|above| self.open_air(*above))
                        .map(foot)
                });
            let Some(beside) = beside else {
                self.states.air.search_at = self.tick + FLY_RETRY_TICKS;
                return false;
            };
            goal = beside;
        }
        let found = if self.clear_flight(goal) {
            let waypoint = |feet| WalkWaypoint {
                feet,
                movement: WalkMovement::Fly,
                lift_height: 0.0,
            };
            let staging = &mut self.states.staging;
            staging.clear();
            staging.waypoints.extend([waypoint(feet), waypoint(goal)]);
            true
        } else {
            let (world, table, policy) = (self.world, self.table, self.policy);
            let in_water = self.body.liquid == Some(LiquidKind::Water);
            let found = find_flight(
                self.physics,
                (feet, goal),
                &mut self.scratch.swim,
                &mut self.states.staging,
                |cell| air_cell(world, table, &policy, in_water, cell),
            );
            if let Some(budget) = self.world.get_resource::<FlightBudget>() {
                budget.keep(self.scratch.swim.nodes_kept());
            }
            found
        };
        if let Some(navigation) = self.config::<AirNavigation>() {
            let lift = DVec3::Y * lift(*navigation, self.body.height);
            for waypoint in &mut self.states.staging.waypoints {
                waypoint.feet = waypoint.feet.with_y(waypoint.feet.y.floor()) + lift;
            }
        }
        self.states.air.search_at = self.tick
            + if found {
                FLY_SEARCH_TICKS
            } else {
                FLY_RETRY_TICKS
            };
        found
    }

    /// The first cell from `cell` down that the mob cannot fly through,
    /// within [`FLY_GROUND_SEARCH`] blocks.
    fn ground_under(&self, cell: IVec3) -> Option<IVec3> {
        (1..=FLY_GROUND_SEARCH)
            .map(|down| cell - IVec3::Y * down)
            .find(|below| !self.open_air(*below))
    }

    /// A random open cell up to `xz` across and `y` up or down (moved by
    /// `y_offset`), not toward `away`, that `settle` accepts or moves.
    fn random_air(
        &mut self,
        (xz, y, y_offset): (i32, i32, i32),
        away: Option<DVec3>,
        settle: impl Fn(&Self, IVec3, f32) -> Option<IVec3>,
    ) -> Option<DVec3> {
        let origin = self.body.feet.floor().as_ivec3();
        let flee = away.map(|from| self.body.feet - from);
        (0..RANDOM_POS_ATTEMPTS).find_map(|_| {
            let offset = IVec3::new(
                self.rng.gen_range(-xz..=xz),
                self.rng.gen_range(-y..=y) + y_offset,
                self.rng.gen_range(-xz..=xz),
            );
            let draw = self.rng.r#gen::<f32>();
            let toward = flee.is_some_and(|flee| {
                f64::from(offset.x) * flee.x + f64::from(offset.z) * flee.z < 0.0
            });
            if toward {
                return None;
            }
            let cell = settle(self, origin + offset, draw)?;
            (cell != origin && self.open_air(cell) && self.within_home(foot(cell), false))
                .then(|| foot(cell))
        })
    }

    /// Prepare a flight to a random open place, not toward `away`.
    pub(super) fn prepare_air_path(
        &mut self,
        xz: i32,
        y: i32,
        away: Option<DVec3>,
    ) -> Option<DVec3> {
        if !self.may_search() {
            return None;
        }
        let target = self.random_air((xz.max(1), y.max(1), 0), away, |_, cell, _| Some(cell))?;
        self.fly_to(target).then_some(target)
    }

    pub(super) fn random_hover_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<RandomHoverGoal>() else {
            return false;
        };
        if !self.may_search() || self.rng.gen_range(0..goal.interval) != 0 {
            return false;
        }
        let (low, high) = goal.hover_height;
        let reach = (goal.xz_dist, goal.y_dist, goal.y_offset);
        let target = self.random_air(reach, None, |mob, cell, draw| {
            // Out of the ground, then as high above it as was drawn.
            let height = low + (draw * (high - low + 1) as f32) as i32;
            let start = (0..=goal.y_dist)
                .map(|up| cell + IVec3::Y * up)
                .find(|cell| mob.open_air(*cell))?;
            let Some(ground) = mob.ground_under(start) else {
                return Some(start);
            };
            (0..=height)
                .map(|up| ground + IVec3::Y * (1 + up))
                .take_while(|cell| mob.open_air(*cell))
                .last()
        });
        target.is_some_and(|target| self.fly_to(target))
    }

    pub(super) fn random_fly_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<RandomFlyGoal>() else {
            return false;
        };
        if !self.may_search() || self.rng.gen_range(0..RANDOM_FLY_INTERVAL) != 0 {
            return false;
        }
        let reach = (goal.xz_dist, goal.y_dist, goal.y_offset);
        let target = self.random_air(reach, None, |mob, cell, _| {
            let ground = mob.ground_under(cell + IVec3::Y)?;
            (goal.can_land_on_trees || !mob.is_tree(ground)).then_some(ground + IVec3::Y)
        });
        target.is_some_and(|target| self.fly_to(target))
    }

    /// Whether `cell` holds a log or leaves.
    fn is_tree(&self, cell: IVec3) -> bool {
        self.world
            .block_at(cell)
            .and_then(|state| self.world.registry().get_by_runtime_id(state))
            .is_some_and(|block| block.has_tag("log") || block.has_tag("minecraft:leaves"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::mob::constants::{FLY_REACH, LIVING_FRICTION_FACTOR};

    fn bee(feet: DVec3) -> Body {
        Body {
            feet,
            width: 0.55,
            height: 0.5,
            step_height: 0.5625,
            on_ground: false,
            liquid: None,
            movement: 0.3,
            underwater: 0.02,
            lava: 0.02,
            lava_walker: false,
            climb_speed: None,
            jump_scale: 1.0,
        }
    }

    fn motion(velocity: DVec3, navigation: AirNavigation) -> Motion {
        Motion {
            yaw: 0.0,
            velocity,
            max_turn: 30.0,
            flying_speed: 0.15,
            navigation,
            jump: false,
        }
    }

    /// What the air leaves of a flyer's motion.
    fn aired(velocity: DVec3) -> DVec3 {
        velocity * DVec3::new(LIVING_FRICTION_FACTOR, 1.0, LIVING_FRICTION_FACTOR)
    }

    /// Fly from rest to `wanted`, the end of its path, for `ticks`; the
    /// positions.
    fn to(wanted: DVec3, ticks: usize, multiplier: f32, navigation: AirNavigation) -> Vec<DVec3> {
        let mut movement = MoveControl::default();
        let (mut feet, mut velocity) = (DVec3::ZERO, DVec3::ZERO);
        movement.set_wanted(wanted, multiplier, true);
        (0..ticks)
            .map(|_| {
                movement.ended |= feet.distance(wanted) < FLY_REACH;
                velocity = steer(&bee(feet), &mut movement, motion(velocity, navigation)).1;
                feet += velocity;
                velocity = aired(velocity);
                feet
            })
            .collect()
    }

    fn fastest(path: &[DVec3]) -> f64 {
        let steps = path.windows(2).map(|step| step[1].distance(step[0]));
        steps.fold(0.0, f64::max)
    }

    /// The speed the air and the push agree on, whatever the movement speed.
    #[test]
    fn a_hovering_mob_cruises_by_the_square_of_its_flying_speed() {
        let path = to(DVec3::new(0.0, 0.0, 200.0), 80, 1.0, AirNavigation::Hover);
        let push = 0.15 * 0.15 * 0.98;
        assert!((path[0].z - push * 0.1).abs() < 1.0e-6, "a tenth at first");
        let cruise = push / (1.0 - 0.91 * 0.95);
        assert!((fastest(&path) - cruise).abs() < 1.0e-4, "{cruise}");
        let swift = to(DVec3::new(0.0, 0.0, 400.0), 80, 2.0, AirNavigation::Hover);
        assert!((fastest(&swift) - 2.0 * cruise).abs() < 1.0e-3);
    }

    /// A flyer ends up beside where it is going and stands still.
    #[test]
    fn a_flyer_stops_where_it_is_going() {
        for navigation in [AirNavigation::Hover, AirNavigation::Fly] {
            for wanted in [
                DVec3::new(9.0, 0.0, 0.0),
                DVec3::new(0.0, 7.0, 0.0),
                DVec3::new(-3.0, 4.0, 5.0),
            ] {
                let path = to(wanted, 400, 1.0, navigation);
                let there = path
                    .iter()
                    .any(|feet| feet.distance(wanted) < FLY_STOP_DIST);
                assert!(there, "{navigation:?} {wanted}: {:?}", path.last());
                if navigation == AirNavigation::Hover {
                    assert_eq!(path[398], path[399], "{wanted}");
                }
            }
        }
    }

    #[derive(serde::Deserialize)]
    struct Table {
        hovers: Vec<Hover>,
        #[serde(rename = "parrot flights")]
        flies: Vec<Flown>,
        #[serde(rename = "parrot falls")]
        falls: Vec<Vec<[f64; 3]>>,
    }

    /// A stretch of a flight on BDS: the feet and the motion before it, the cell
    /// it led to, and the feet on every tick.
    #[derive(serde::Deserialize)]
    struct Hover {
        kind: String,
        multiplier: f32,
        last: bool,
        point: [f64; 3],
        feet: [f64; 3],
        velocity: [f64; 3],
        way: Vec<[f64; 3]>,
    }

    /// The same of a parrot; `ended`: its path was done.
    #[derive(serde::Deserialize)]
    struct Flown {
        ended: bool,
        point: [f64; 3],
        feet: [f64; 3],
        velocity: [f64; 3],
        way: Vec<[f64; 3]>,
    }

    fn table() -> Table {
        serde_json::from_str(include_str!("../testdata/bds-1.26.71-flyers.json"))
            .expect("the flyers of BDS")
    }

    /// Bees on their way home, up to where they stop, and allays on their way to
    /// their owner fly the way they flew on BDS 1.26.71.
    #[test]
    fn hovering_mobs_fly_as_on_bds() {
        let hovers = table().hovers;
        assert!(hovers.len() >= 2);
        for hover in hovers {
            let (flying_speed, height) = match hover.kind.as_str() {
                "bee" => (0.15, 0.5),
                _ => (0.1, 0.6),
            };
            let mut movement = MoveControl {
                speed: flying_speed * hover.multiplier,
                ..MoveControl::default()
            };
            let wanted =
                DVec3::from_array(hover.point) + DVec3::Y * lift(AirNavigation::Hover, height);
            movement.set_wanted(wanted, hover.multiplier, hover.last);
            let (mut feet, mut velocity) = (
                DVec3::from_array(hover.feet),
                aired(DVec3::from_array(hover.velocity)),
            );
            for (tick, on_bds) in hover.way.iter().enumerate() {
                movement.ended |= hover.last && feet.distance(wanted) < FLY_REACH;
                let from = Motion {
                    flying_speed: f64::from(flying_speed),
                    ..motion(velocity, AirNavigation::Hover)
                };
                velocity = steer(&bee(feet), &mut movement, from).1;
                feet += velocity;
                velocity = aired(velocity);
                let on_bds = DVec3::from_array(*on_bds);
                let off = feet.distance(on_bds);
                assert!(off < 0.02, "{} tick {tick}: {feet}, {on_bds}", hover.kind);
            }
        }
    }

    /// Parrots are pushed to the middle of a cell, and brake at the end of their
    /// path, as on BDS 1.26.71.
    #[test]
    fn parrots_fly_as_on_bds() {
        let flies = table().flies;
        assert!(flies.iter().any(|flown| flown.ended));
        assert!(flies.iter().any(|flown| !flown.ended));
        for flown in flies {
            let point = DVec3::from_array(flown.point);
            let mut movement = MoveControl::default();
            movement.set_wanted(point, 1.0, false);
            movement.ended = flown.ended;
            let mut feet = DVec3::from_array(flown.feet);
            let mut velocity = aired(DVec3::from_array(flown.velocity));
            for on_bds in flown.way {
                let from = Motion {
                    flying_speed: MOB_AIR_ACCELERATION,
                    ..motion(velocity, AirNavigation::Fly)
                };
                velocity = steer(&bee(feet), &mut movement, from).1;
                feet += velocity;
                velocity = aired(velocity);
                let on_bds = DVec3::from_array(on_bds);
                assert!(feet.distance(on_bds) < 0.005, "{feet}, on BDS {on_bds}");
            }
        }
    }

    /// Parrots that stopped flying come down as on BDS 1.26.71.
    #[test]
    fn parrots_come_down_as_on_bds() {
        let falls = table().falls;
        assert!(!falls.is_empty());
        for fall in falls {
            let fall: Vec<DVec3> = fall.into_iter().map(DVec3::from_array).collect();
            let mut movement = MoveControl::default();
            let mut velocity = aired(fall[1] - fall[0]);
            for pair in fall[1..].windows(2) {
                let from = motion(velocity, AirNavigation::Fly);
                let moved = steer(&bee(pair[0]), &mut movement, from).1;
                let on_bds = pair[1] - pair[0];
                assert!((moved.y - on_bds.y).abs() < 3.0e-4, "{moved}, {on_bds}");
                velocity = aired(on_bds);
            }
        }
    }

    /// With nowhere to go a hovering mob stays up and a flying one comes down,
    /// at last by 0.1142 blocks a tick.
    #[test]
    fn only_a_flying_mob_comes_down() {
        let mut movement = MoveControl::default();
        let mut still = |velocity, navigation| {
            steer(
                &bee(DVec3::ZERO),
                &mut movement,
                motion(velocity, navigation),
            )
            .1
        };
        assert_eq!(still(DVec3::ZERO, AirNavigation::Hover), DVec3::ZERO);
        let fall = (0..40).fold(DVec3::ZERO, |v, _| still(v, AirNavigation::Fly));
        assert!((fall.y + 0.1142).abs() < 1.0e-4, "{fall}");
    }

    /// The nodes of one tick are shared, and the next tick has its own.
    #[test]
    fn the_flyers_of_a_tick_share_its_nodes() {
        let budget = FlightBudget::default();
        let mut searches = 0;
        while budget.allows(7) {
            budget.keep(FLY_NODE_BUDGET);
            searches += 1;
        }
        assert_eq!(searches, FLY_NODES_PER_TICK / FLY_NODE_BUDGET);
        assert!(!budget.allows(7));
        assert!(budget.allows(8));
    }
}
