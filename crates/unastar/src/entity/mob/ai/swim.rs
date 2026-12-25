//! Swimmers: mobs with `minecraft:movement.sway` (the fish, the tadpole and
//! the pufferfish). This module holds their goals (`behavior.random_swim`,
//! `behavior.swim_wander`, `behavior.swim_idle`), how they pick a place to
//! swim to, and the swim control. Their paths are the swim paths of
//! `entity::navigation::swim`; `super::swim_flock` bends their course to
//! their school. Any other mob gets all of it by carrying the components.
//!
//! The control, measured on BDS 1.26.51's tadpole
//! (`docs/research/tadpole-and-vex-bds-1.26.51.md`): the body turns at most
//! `max_turn` a tick toward the point. Each tick adds underwater speed ×
//! movement speed × 0.98 along the body yaw, times the cosine of the pitch,
//! without a ramp. The water keeps 0.8 of the motion on every axis and pulls
//! nothing down. Up and down it pushes in proportion to the height left,
//! which grows no more past a quarter of a block. `SWIMMING` is raised while
//! it heads for a point.
//!
//! Provisional: BDS's vertical push follows its pitch of two ticks before,
//! which makes a tadpole bob; how that pitch moves is not known, so ours
//! goes straight for the height. A swimmer out of water falls (the fish
//! definitions turn gravity off, which only holds in water) and flops with
//! Java Edition's jump; the `flop` sound at its feet is BDS's (the
//! buckets-eggs capture).
//!
//! A block that keeps its water in the second layer (kelp, seagrass,
//! waterlogged blocks) is water to a swimmer. The physics step reads the
//! first layer only and drags such a mob like air; [`SwimState::undo_air`]
//! turns that into the water's drag.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use rand::rngs::StdRng;

use super::control::{Body, MoveControl, forward, rotate_towards, yaw_toward};
use super::goals::{Goal, GoalContext};
use super::swim_flock::FlockState;
use super::swim_squid::SquidState;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::swim::{
    RandomSwimGoal, SquidDiveGoal, SquidFleeGoal, SquidIdleGoal, SquidLeaveGroundGoal,
    SquidStrandedGoal, SwimIdleGoal, SwimWanderGoal,
};
use crate::entity::mob::constants::{
    FLOP_DRIFT, FLOP_JUMP, LIVING_FRICTION_FACTOR, LIVING_GRAVITY, LIVING_VERTICAL_DRAG,
    MOVE_ARRIVE_DIST_SQ, MOVE_INPUT_DECAY, RANDOM_POS_ATTEMPTS, SWIM_LIFT_FACTOR, SWIM_LIFT_REACH,
    SWIM_RETRY_TICKS, SWIM_SEARCH_TICKS, WATER_DRAG,
};
use crate::entity::systems::physics::{BlockSource, LayeredBlocks};
use crate::registry::block::LiquidKind;
use crate::registry::collision::Aabb;

/// What a swimmer keeps between ticks.
#[derive(Debug, Default)]
pub struct SwimState {
    /// The next tick a path may be searched.
    pub(super) search_at: u64,
    wander_ticks: u32,
    /// Yaw of the current wander.
    wander_yaw: f32,
    idle_ticks: u32,
    /// The water of the last tick was in the second block layer.
    layered: bool,
    /// `SWIMMING` as viewers last heard it.
    flagged: bool,
    pub(super) flock: FlockState,
    pub(super) squid: SquidState,
}

/// Whether `cell` is water, in either block layer.
pub(super) fn water_at(world: &World, cell: IVec3) -> bool {
    let water = |state: Option<u32>| {
        state
            .and_then(|state| world.registry().liquid_state(state))
            .is_some_and(|liquid| liquid.kind == LiquidKind::Water)
    };
    water(world.block_at(cell)) || water(world.second_layer_at(cell))
}

/// Whether a block the body overlaps keeps water in its second layer.
fn touches_layered_water(world: &World, body: &Body) -> bool {
    let aabb = Aabb::from_feet(body.feet, body.width, body.height);
    let (min, max) = (
        aabb.min.floor().as_ivec3(),
        (aabb.max - DVec3::splat(1.0e-7)).floor().as_ivec3(),
    );
    (min.x..=max.x).any(|x| {
        (min.y..=max.y).any(|y| (min.z..=max.z).any(|z| water_at(world, IVec3::new(x, y, z))))
    })
}

/// One tick of the swim control.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Stroke {
    pub yaw: f32,
    pub pitch: f32,
    pub velocity: DVec3,
    /// The mob is in water, which then does not pull it down.
    pub in_water: bool,
    /// The mob flopped on land this tick.
    pub flopped: bool,
}

/// How a mob moves before this tick's stroke.
#[derive(Debug, Clone, Copy)]
pub(super) struct Motion {
    pub yaw: f32,
    pub velocity: DVec3,
    pub max_turn: f32,
    /// The gravity its physics body applies in air.
    pub gravity: f64,
    /// Its class flops on land.
    pub flops: bool,
}

impl SwimState {
    /// Read the water the physics step does not see: a body in second-layer
    /// water counts as in water, and the motion the last physics step
    /// dragged like air is dragged like water instead.
    pub fn undo_air(&mut self, world: &World, body: &mut Body, gravity: f64, velocity: &mut DVec3) {
        if self.layered {
            velocity.x *= WATER_DRAG / LIVING_FRICTION_FACTOR;
            velocity.z *= WATER_DRAG / LIVING_FRICTION_FACTOR;
            velocity.y = (velocity.y / LIVING_VERTICAL_DRAG + gravity) * WATER_DRAG;
        }
        self.layered = body.liquid.is_none() && touches_layered_water(world, body);
        if self.layered {
            body.liquid = Some(LiquidKind::Water);
        }
    }

    /// `SWIMMING` when it changed.
    pub fn flag_change(&mut self, swimming: bool) -> Option<bool> {
        (std::mem::replace(&mut self.flagged, swimming) != swimming).then_some(swimming)
    }

    /// Run the control: `course` turns the way to the wanted point into the
    /// way the mob takes (its school's pull).
    pub(super) fn stroke(
        body: &Body,
        movement: &mut MoveControl,
        motion: Motion,
        rng: &mut StdRng,
        course: impl FnOnce(DVec3, &mut StdRng) -> DVec3,
    ) -> Stroke {
        let mut out = Stroke {
            yaw: motion.yaw,
            pitch: 0.0,
            velocity: motion.velocity,
            in_water: body.liquid == Some(LiquidKind::Water),
            flopped: false,
        };
        movement.speed = 0.0;
        if !out.in_water {
            if motion.gravity == 0.0 {
                out.velocity.y -= LIVING_GRAVITY;
            }
            if motion.flops && body.on_ground && body.liquid.is_none() {
                out.velocity = DVec3::new(
                    out.velocity.x + rng.gen_range(-FLOP_DRIFT..=FLOP_DRIFT),
                    FLOP_JUMP,
                    out.velocity.z + rng.gen_range(-FLOP_DRIFT..=FLOP_DRIFT),
                );
                out.flopped = true;
            }
            return out;
        }
        let Some(wanted) = movement.wanted else {
            return out;
        };
        let delta = wanted - body.feet;
        if delta.length_squared() < MOVE_ARRIVE_DIST_SQ {
            movement.wanted = None;
            return out;
        }
        movement.speed = body.movement * movement.speed_multiplier;
        let straight = delta.normalize();
        let way = course(straight, rng);
        if way.x.hypot(way.z) > 1.0e-3 {
            out.yaw = rotate_towards(motion.yaw, yaw_toward(way), motion.max_turn);
        }
        let climb = way.y.atan2(way.x.hypot(way.z));
        out.pitch = -climb.to_degrees() as f32;
        let input = f64::from((movement.speed * MOVE_INPUT_DECAY).min(1.0));
        let push = f64::from(body.underwater) * input;
        out.velocity += forward(out.yaw) * (push * climb.cos());
        // The height left, bent by as much as the course was.
        let lift = (delta.y.clamp(-SWIM_LIFT_REACH, SWIM_LIFT_REACH)
            + (way.y - straight.y) * SWIM_LIFT_REACH)
            .clamp(-SWIM_LIFT_REACH, SWIM_LIFT_REACH);
        out.velocity.y += push * SWIM_LIFT_FACTOR * lift;
        out
    }
}

/// The specs of the swimming goals `entity` carries.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let squid = |goal, authored: Option<crate::entity::mob::components::swim::SquidGoal>| {
        authored.map(|g| (goal, g.priority, g.controls))
    };
    let goals = [
        entity
            .get::<RandomSwimGoal>()
            .map(|g| (Goal::RandomSwim, g.priority, g.controls)),
        entity
            .get::<SwimWanderGoal>()
            .map(|g| (Goal::SwimWander, g.priority, g.controls)),
        entity
            .get::<SwimIdleGoal>()
            .map(|g| (Goal::SwimIdle, g.priority, g.controls)),
        squid(
            Goal::SquidLeaveGround,
            entity.get::<SquidLeaveGroundGoal>().map(|g| g.0),
        ),
        squid(Goal::SquidIdle, entity.get::<SquidIdleGoal>().map(|g| g.0)),
        squid(Goal::SquidDive, entity.get::<SquidDiveGoal>().map(|g| g.0)),
        squid(
            Goal::SquidStranded,
            entity.get::<SquidStrandedGoal>().map(|g| g.0),
        ),
        squid(Goal::SquidFlee, entity.get::<SquidFleeGoal>().map(|g| g.0)),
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

/// Yaw offsets a wander tries when its way is blocked, nearest first.
const WANDER_TURNS: [f32; 8] = [0.0, 45.0, -45.0, 90.0, -90.0, 135.0, -135.0, 180.0];

impl GoalContext<'_> {
    /// Whether the mob only moves in water: its navigation swims and does
    /// not walk (the fish; not the drowned, which does both).
    pub(super) fn swims_only(&self) -> bool {
        self.policy.can_swim && !self.policy.can_walk
    }

    /// Prepare a path to a random water block up to `xz` across and `y` up or
    /// down, not toward `away`; with `avoid_surface` one with water above it.
    pub(super) fn prepare_swim_path(
        &mut self,
        xz: i32,
        y: i32,
        away: Option<DVec3>,
        avoid_surface: bool,
    ) -> Option<DVec3> {
        if !self.swimming() || self.tick < self.states.swimmer.search_at {
            return None;
        }
        let origin = self.body.feet.floor().as_ivec3();
        let (xz, y) = (xz.max(1), y.max(1));
        let flee = away.map(|from| self.body.feet - from);
        let cell = (0..RANDOM_POS_ATTEMPTS).find_map(|_| {
            let offset = IVec3::new(
                self.rng.gen_range(-xz..=xz),
                self.rng.gen_range(-y..=y),
                self.rng.gen_range(-xz..=xz),
            );
            let toward = flee.is_some_and(|flee| {
                f64::from(offset.x) * flee.x + f64::from(offset.z) * flee.z < 0.0
            });
            let cell = origin + offset;
            (offset != IVec3::ZERO
                && !toward
                && water_at(self.world, cell)
                && (!avoid_surface || water_at(self.world, cell + IVec3::Y)))
            .then_some(cell)
        });
        let target = cell.map(|cell| cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5));
        let found = target.filter(|target| self.path_to(*target));
        self.states.swimmer.search_at = self.tick
            + if found.is_some() {
                SWIM_SEARCH_TICKS
            } else {
                SWIM_RETRY_TICKS
            };
        found
    }

    pub(super) fn swim_can_start(&mut self, goal: Goal) -> bool {
        if !self.swimming() {
            return false;
        }
        match goal {
            Goal::RandomSwim => {
                let Some(goal) = self.config::<RandomSwimGoal>() else {
                    return false;
                };
                if goal.interval > 0 && self.rng.gen_range(0..goal.interval) != 0 {
                    return false;
                }
                self.prepare_swim_path(goal.xz_dist, goal.y_dist, None, goal.avoid_surface)
                    .is_some()
            }
            Goal::SwimWander => {
                self.nav.is_done()
                    && self
                        .config::<SwimWanderGoal>()
                        .is_some_and(|goal| self.rng.r#gen::<f32>() < goal.chance)
            }
            Goal::SwimIdle => {
                self.nav.is_done()
                    && self
                        .config::<SwimIdleGoal>()
                        .is_some_and(|goal| self.rng.r#gen::<f32>() < goal.success_rate)
            }
            _ => false,
        }
    }

    pub(super) fn swim_can_continue(&mut self, goal: Goal) -> bool {
        self.swimming()
            && match goal {
                Goal::RandomSwim => !self.nav.is_done(),
                Goal::SwimWander => self.states.swimmer.wander_ticks > 0,
                Goal::SwimIdle => self.states.swimmer.idle_ticks > 0,
                _ => false,
            }
    }

    pub(super) fn swim_start(&mut self, goal: Goal) {
        match goal {
            Goal::RandomSwim => {
                let speed = self
                    .config::<RandomSwimGoal>()
                    .map_or(1.0, |goal| goal.speed_multiplier);
                self.follow_staged(speed);
            }
            Goal::SwimWander => {
                let ticks = self
                    .config::<SwimWanderGoal>()
                    .map_or(0, |goal| goal.wander_ticks);
                self.states.swimmer.wander_ticks = ticks;
                self.states.swimmer.wander_yaw = self.rng.gen_range(-180.0..180.0);
            }
            Goal::SwimIdle => {
                self.nav.stop(self.movement);
                self.states.swimmer.idle_ticks = self
                    .config::<SwimIdleGoal>()
                    .map_or(0, |goal| goal.idle_ticks);
            }
            _ => {}
        }
    }

    pub(super) fn swim_stop(&mut self) {
        self.nav.stop(self.movement);
    }

    pub(super) fn swim_tick(&mut self, goal: Goal) {
        match goal {
            Goal::SwimWander => {
                let Some(goal) = self.config::<SwimWanderGoal>() else {
                    return;
                };
                let state = &mut self.states.swimmer;
                state.wander_ticks = state.wander_ticks.saturating_sub(1);
                let ahead = |yaw: f32| self.body.feet + forward(yaw) * goal.look_ahead;
                let clear = |yaw: f32| {
                    let half = self.body.feet + forward(yaw) * (goal.look_ahead / 2.0);
                    [half, ahead(yaw)]
                        .iter()
                        .all(|point| water_at(self.world, point.floor().as_ivec3()))
                };
                let from = state.wander_yaw;
                match WANDER_TURNS
                    .iter()
                    .map(|turn| from + turn)
                    .find(|yaw| clear(*yaw))
                {
                    Some(yaw) => {
                        state.wander_yaw = yaw;
                        self.movement
                            .set_swim_wanted(ahead(yaw), goal.speed_multiplier, false);
                    }
                    // Walled in: stay.
                    None => self.movement.wanted = None,
                }
            }
            Goal::SwimIdle => {
                let state = &mut self.states.swimmer;
                state.idle_ticks = state.idle_ticks.saturating_sub(1);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;

    use super::*;

    fn tadpole(feet: DVec3) -> Body {
        Body {
            feet,
            width: 0.8,
            height: 0.6,
            step_height: 0.5625,
            on_ground: false,
            liquid: Some(LiquidKind::Water),
            movement: 0.1,
            underwater: 0.1,
        }
    }

    fn stroke(body: &Body, movement: &mut MoveControl, yaw: f32, velocity: DVec3) -> Stroke {
        let motion = Motion {
            yaw,
            velocity,
            max_turn: 30.0,
            gravity: LIVING_GRAVITY,
            flops: true,
        };
        let mut rng = StdRng::seed_from_u64(1);
        SwimState::stroke(body, movement, motion, &mut rng, |way, _| way)
    }

    /// The pushes measured on BDS 1.26.51's tadpole: 0.0098 a tick along the
    /// yaw on the level, 0.049 a block of height up or down and never more
    /// than 0.01225, and a top speed of 0.049 with the water's 0.8 drag.
    #[test]
    fn a_tadpole_pushes_as_bds_measured() {
        let body = tadpole(DVec3::ZERO);
        let mut movement = MoveControl::default();
        movement.set_swim_wanted(DVec3::new(0.0, 0.0, 6.0), 1.0, true);
        let level = stroke(&body, &mut movement, 0.0, DVec3::ZERO);
        assert!((level.velocity.z - 0.0098).abs() < 1e-6, "{level:?}");
        assert_eq!(level.velocity.y, 0.0);
        for (height, push) in [(0.1, 0.0049), (-0.1, -0.0049), (2.0, 0.01225)] {
            movement.set_swim_wanted(DVec3::new(0.0, height, 6.0), 1.0, true);
            let up = stroke(&body, &mut movement, 0.0, DVec3::ZERO);
            assert!(
                (up.velocity.y - push).abs() < 1e-6,
                "{height}: {:?}",
                up.velocity
            );
        }
        let (mut feet, mut velocity) = (DVec3::ZERO, DVec3::ZERO);
        let mut fastest: f64 = 0.0;
        for _ in 0..60 {
            movement.set_swim_wanted(DVec3::new(0.0, 0.0, 6.0), 1.0, true);
            velocity = stroke(&tadpole(feet), &mut movement, 0.0, velocity).velocity;
            feet += velocity;
            fastest = fastest.max(velocity.z);
            velocity *= WATER_DRAG;
        }
        assert!((fastest - 0.049).abs() < 1e-4, "{fastest}");
    }

    /// BDS's tadpole turned 30 degrees a tick to a new heading.
    #[test]
    fn a_swimmer_turns_at_most_its_max_turn() {
        let mut movement = MoveControl::default();
        movement.set_swim_wanted(DVec3::new(0.0, 0.0, -6.0), 1.0, true);
        let turned = stroke(&tadpole(DVec3::ZERO), &mut movement, 0.0, DVec3::ZERO);
        assert_eq!(turned.yaw.abs(), 30.0);
    }

    /// A swimmer settles at the height of its point instead of circling it.
    #[test]
    fn a_swimmer_settles_at_its_height() {
        let mut movement = MoveControl::default();
        let (mut feet, mut velocity) = (DVec3::ZERO, DVec3::ZERO);
        for _ in 0..200 {
            movement.set_swim_wanted(DVec3::new(0.0, 2.0, feet.z + 6.0), 1.0, false);
            velocity = stroke(&tadpole(feet), &mut movement, 0.0, velocity).velocity;
            feet += velocity;
            velocity *= WATER_DRAG;
        }
        assert!((feet.y - 2.0).abs() < 0.02, "{feet}");
    }
}
