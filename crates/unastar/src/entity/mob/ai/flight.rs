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
//! **Move control.** The mob is pushed toward its waypoint by `flying_speed x
//! speed x multiplier x 0.98`, the part in front being at most 1, and the air
//! keeps 0.91 of its motion on every axis. A hovering mob's speed is its
//! `flying_speed` again, not its movement speed, and it is pushed forward by
//! [`HOVER_FORWARD`] of what it is pushed up or down by: BDS 1.26.51's bees
//! cruise at 0.163 and its allays at 0.073 blocks a tick, with Speed V and
//! Slowness IV too (`technical.py flying`). The parrot's speed is its movement,
//! which is not measured. That a flyer slows down where it is going, and holds
//! its place with the same push, is ours.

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
    FLY_DESCENT_KEPT, FLY_GROUND_SEARCH, FLY_NODE_BUDGET, FLY_NODES_PER_TICK, FLY_RETRY_TICKS,
    FLY_SEARCH_TICKS, FLY_SLOWDOWN, FLY_STOP_DIST, FLY_TURN_SPEED, LIQUID_JUMP_IMPULSE,
    LIVING_FRICTION_FACTOR, LIVING_GRAVITY, MOB_AIR_ACCELERATION, MOVE_INPUT_DECAY, PATH_MAX_RANGE,
    RANDOM_FLY_INTERVAL, RANDOM_POS_ATTEMPTS,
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

/// The share of its upward push that a hovering mob gets forward.
const HOVER_FORWARD: f64 = 2.0 / 3.0;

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

/// One tick of the move control: the body yaw and the velocity after it.
pub(super) fn steer(body: &Body, movement: &mut MoveControl, motion: Motion) -> (f32, DVec3) {
    let mut velocity = motion.velocity;
    if motion.jump && body.liquid.is_some() {
        velocity.y += LIQUID_JUMP_IMPULSE;
    }
    movement.speed = 0.0;
    let way = movement.wanted.map(|wanted| wanted - body.feet);
    let (speed, forward) = match motion.navigation {
        AirNavigation::Hover => (motion.flying_speed, HOVER_FORWARD),
        AirNavigation::Fly => (f64::from(body.movement), 1.0),
    };
    // The push of `multiplier` times its speed.
    let push = |multiplier: f32| {
        let input = speed * f64::from(multiplier * MOVE_INPUT_DECAY);
        motion.flying_speed * input.clamp(0.0, 1.0)
    };
    let Some(way) = way.filter(|way| way.length() >= FLY_STOP_DIST) else {
        movement.wanted = None;
        // It holds its place instead of drifting on; a liquid carries it.
        if body.liquid.is_none() {
            velocity -= velocity.clamp_length_max(push(1.0));
        }
        if motion.navigation == AirNavigation::Fly && !body.on_ground && body.liquid.is_none() {
            velocity.y -= LIVING_GRAVITY;
            if velocity.y < 0.0 {
                velocity.y *= FLY_DESCENT_KEPT;
            }
        }
        return (motion.yaw, velocity);
    };
    movement.speed = body.movement * movement.speed_multiplier;
    let push = push(movement.speed_multiplier);
    // The speed at which the air takes as much as the push gives.
    let top = push / (1.0 - LIVING_FRICTION_FACTOR);
    let distance = way.length();
    let mut speed = distance * FLY_SLOWDOWN;
    if !movement.final_node {
        speed = speed.max(top * FLY_TURN_SPEED);
    }
    let wanted = way * (speed.min(top) / distance);
    let level = wanted.with_y(0.0).clamp_length_max(top * forward);
    let more = (level - velocity.with_y(0.0)).clamp_length_max(push * forward);
    velocity += more.with_y((wanted.y - velocity.y).clamp(-push, push));
    let yaw = if way.x.hypot(way.z) > 0.05 {
        rotate_towards(motion.yaw, yaw_toward(way), motion.max_turn)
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
        let mut goal = feet + way.clamp_length_max(reach);
        let cell = goal.floor().as_ivec3();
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
                &mut self.states.swim,
                &mut self.states.staging,
                |cell| air_cell(world, table, &policy, in_water, cell),
            );
            if let Some(budget) = self.world.get_resource::<FlightBudget>() {
                budget.keep(self.states.swim.nodes_kept());
            }
            found
        };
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
    use crate::entity::mob::constants::FLY_END_REACH;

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

    /// Fly from rest at `wanted` for `ticks`; the positions.
    fn fly(wanted: DVec3, ticks: usize) -> Vec<DVec3> {
        let mut movement = MoveControl::default();
        let (mut feet, mut velocity) = (DVec3::ZERO, DVec3::ZERO);
        (0..ticks)
            .map(|_| {
                movement.set_wanted(wanted, 1.0, true);
                let from = motion(velocity, AirNavigation::Hover);
                velocity = steer(&bee(feet), &mut movement, from).1;
                feet += velocity;
                velocity *= LIVING_FRICTION_FACTOR;
                feet
            })
            .collect()
    }

    /// The first push of the parrot's flight from rest is the measured air push
    /// with the flying speed in place of its 0.02, and a long flight never beats
    /// the speed at which the air takes as much as that push gives.
    #[test]
    fn a_flyer_is_pushed_by_its_flying_speed() {
        let mut control = MoveControl::default();
        let (mut feet, mut velocity) = (DVec3::ZERO, DVec3::ZERO);
        let steps: Vec<f64> = (0..80)
            .map(|_| {
                control.set_wanted(DVec3::Z * 200.0, 1.0, true);
                let from = motion(velocity, AirNavigation::Fly);
                velocity = steer(&bee(feet), &mut control, from).1;
                let step = velocity.z;
                feet += velocity;
                velocity *= LIVING_FRICTION_FACTOR;
                step
            })
            .collect();
        let push = 0.15 * 0.3 * 0.98;
        assert!((steps[0] - push).abs() < 1.0e-6, "{}", steps[0]);
        let top = push / 0.09;
        let fastest = steps.into_iter().fold(0.0, f64::max);
        assert!((fastest - top).abs() < 0.01, "{fastest}, top speed {top}");
    }

    /// A long level flight is as fast as BDS 1.26.51's bees and allays, whose
    /// fastest ticks were 0.163 and 0.0735 blocks in eight flights each,
    /// whatever their movement speed.
    #[test]
    fn a_hovering_mob_cruises_as_fast_as_on_bds() {
        for (flying_speed, bds) in [(0.15, 0.163), (0.1, 0.073)] {
            for movement in [0.05, 0.3, 0.6] {
                let mut control = MoveControl::default();
                let (mut feet, mut velocity) = (DVec3::ZERO, DVec3::ZERO);
                let mut fastest = 0.0f64;
                for _ in 0..80 {
                    control.set_wanted(DVec3::Z * 200.0, 1.0, true);
                    let from = Motion {
                        flying_speed,
                        ..motion(velocity, AirNavigation::Hover)
                    };
                    let mob = Body {
                        movement,
                        ..bee(feet)
                    };
                    velocity = steer(&mob, &mut control, from).1;
                    fastest = fastest.max(velocity.z);
                    feet += velocity;
                    velocity *= LIVING_FRICTION_FACTOR;
                }
                assert!((fastest - bds).abs() < 0.001, "{fastest}, BDS {bds}");
            }
        }
    }

    /// A flyer ends up where it is going, above or beside it, and stays.
    #[test]
    fn a_flyer_stops_where_it_is_going() {
        for wanted in [
            DVec3::new(9.0, 0.0, 0.0),
            DVec3::new(0.0, 7.0, 0.0),
            DVec3::new(-3.0, -4.0, 5.0),
        ] {
            let path = fly(wanted, 200);
            assert!(
                path[120..]
                    .iter()
                    .all(|feet| feet.distance(wanted) < FLY_END_REACH),
                "{wanted}: {:?}",
                path.last()
            );
        }
    }

    /// With nowhere to go a hovering mob stays up and a flying one comes down.
    #[test]
    fn only_a_flying_mob_comes_down() {
        let mut movement = MoveControl::default();
        let still = |navigation, movement: &mut MoveControl| {
            steer(&bee(DVec3::ZERO), movement, motion(DVec3::ZERO, navigation)).1
        };
        assert_eq!(still(AirNavigation::Hover, &mut movement), DVec3::ZERO);
        assert!(still(AirNavigation::Fly, &mut movement).y < 0.0);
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
