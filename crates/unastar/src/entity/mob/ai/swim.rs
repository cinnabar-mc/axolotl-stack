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
//! goes straight for the height. A swimmer out of water falls, the fish too
//! although their definitions turn gravity off, and hops ([`Beached`]); the
//! `flop` sound at its feet is BDS's (the buckets-eggs capture). It also hops in
//! the first tick of its life, in the air as well.
//!
//! `sway_amplitude` swings the mob aside and up and down as it goes (the
//! guardians; every other swimmer authors 0), see `SwimMovement::sway`. A mob
//! with a home restriction picks no place outside of it.
//!
//! Water that a block keeps (kelp, seagrass, waterlogged blocks) is water to a
//! swimmer, as it is to its body and its breath ([`cell_liquid`]).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use rand::rngs::StdRng;

use super::control::{Body, MoveControl, forward, rotate_towards, yaw_toward};
use super::goals::{Goal, GoalContext};
use super::swim_flock::FlockState;
use super::swim_squid::SquidState;
use crate::entity::effects::{EffectPhysics, SLOW_FALLING_GRAVITY};
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::swim::{
    RandomSwimGoal, SquidDiveGoal, SquidFleeGoal, SquidIdleGoal, SquidLeaveGroundGoal,
    SquidStrandedGoal, SwimIdleGoal, SwimWanderGoal,
};
use crate::entity::mob::constants::{
    LIVING_GRAVITY, MOVE_ARRIVE_DIST_SQ, MOVE_INPUT_DECAY, RANDOM_POS_ATTEMPTS, SWIM_LIFT_FACTOR,
    SWIM_LIFT_REACH, SWIM_RETRY_TICKS, SWIM_SEARCH_TICKS,
};
use crate::entity::mob::native::Beached;
use crate::entity::systems::physics::cell_liquid;
use crate::registry::block::LiquidKind;

/// What a swimmer keeps between ticks.
#[derive(Debug, Default)]
pub struct SwimState {
    /// The next tick a path may be searched.
    pub(super) search_at: u64,
    wander_ticks: u32,
    /// Yaw of the current wander.
    wander_yaw: f32,
    idle_ticks: u32,
    /// `SWIMMING` as viewers last heard it.
    flagged: bool,
    pub(super) flock: FlockState,
    pub(super) squid: SquidState,
    /// It had a tick already.
    begun: bool,
}

/// Whether `cell` is water, also water that its block keeps.
pub(super) fn water_at(world: &World, cell: IVec3) -> bool {
    cell_liquid(world, cell).is_some_and(|liquid| liquid.kind == LiquidKind::Water)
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
    /// What its class does out of water.
    pub beached: Option<Beached>,
    /// This is its first tick ([`SwimState::first_tick`]).
    pub first: bool,
    /// What slow falling and levitation do to it.
    pub effects: EffectPhysics,
    /// What its sway adds aside and upward this tick.
    pub sway: (f64, f64),
}

impl Motion {
    /// The speed a swimmer that rises or falls at `up` loses out of the water
    /// on top of what its physics takes. A body without gravity (a fish) has
    /// nothing else that brings it down, so slow falling lets it down here as
    /// the physics step does others.
    fn pull(&self, class: Option<Beached>, up: f64) -> f64 {
        let weightless = self.gravity == 0.0;
        let full = match class {
            Some(class) => class.pull,
            None if weightless => LIVING_GRAVITY,
            None => 0.0,
        };
        match self.effects {
            EffectPhysics {
                levitation: Some(_),
                ..
            } => 0.0,
            EffectPhysics {
                slow_falling: true, ..
            } if weightless => {
                if up <= 0.0 {
                    SLOW_FALLING_GRAVITY
                } else {
                    full
                }
            }
            EffectPhysics {
                slow_falling: true, ..
            } => 0.0,
            _ => full,
        }
    }
}

impl SwimState {
    /// Whether this is the first tick it is asked in. One loaded from storage in
    /// the air hops as well.
    pub(super) fn first_tick(&mut self) -> bool {
        !std::mem::replace(&mut self.begun, true)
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
            match motion.beached {
                Some(class) if body.liquid.is_none() && (body.on_ground || motion.first) => {
                    let Beached { aside, up, .. } = class;
                    out.velocity = DVec3::new(
                        out.velocity.x + rng.gen_range(-aside..=aside),
                        // On top of the speed it rests with: BDS 1.26.51's
                        // guardians rise 0.4216 from the floor and 0.5 in the
                        // air (`mobs/census.json`).
                        out.velocity.y.clamp(-LIVING_GRAVITY, 0.0) + up,
                        out.velocity.z + rng.gen_range(-aside..=aside),
                    );
                    out.flopped = body.on_ground;
                }
                class => out.velocity.y -= motion.pull(class, out.velocity.y),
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
        let (aside, up) = motion.sway;
        let (sin, cos) = f64::from(out.yaw).to_radians().sin_cos();
        out.velocity += DVec3::new(aside * cos, up * (sin + cos), aside * sin);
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
                && self.within_home(cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5), false)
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
                let off = self.states.beam.take_swim_off();
                if !off && goal.interval > 0 && self.rng.gen_range(0..goal.interval) != 0 {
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
                let from = state.wander_yaw;
                let ahead = |yaw: f32| self.body.feet + forward(yaw) * goal.look_ahead;
                let clear = |yaw: f32| {
                    let half = self.body.feet + forward(yaw) * (goal.look_ahead / 2.0);
                    [half, ahead(yaw)]
                        .iter()
                        .all(|point| water_at(self.world, point.floor().as_ivec3()))
                        && self.within_home(ahead(yaw), false)
                };
                let way = WANDER_TURNS
                    .iter()
                    .map(|turn| from + turn)
                    .find(|yaw| clear(*yaw))
                    .map(|yaw| (yaw, ahead(yaw)));
                match way {
                    Some((yaw, point)) => {
                        self.states.swimmer.wander_yaw = yaw;
                        self.movement
                            .set_swim_wanted(point, goal.speed_multiplier, false);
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
    use crate::entity::mob::constants::WATER_DRAG;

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
            lava: 0.02,
            lava_walker: false,
            climb_speed: None,
            jump_scale: 1.0,
        }
    }

    fn stroke(body: &Body, movement: &mut MoveControl, yaw: f32, velocity: DVec3) -> Stroke {
        let motion = Motion {
            yaw,
            velocity,
            max_turn: 30.0,
            gravity: LIVING_GRAVITY,
            beached: None,
            first: false,
            effects: EffectPhysics::default(),
            sway: (0.0, 0.0),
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

    /// A fish has no gravity: under slow falling it still comes down from its
    /// hop, and slower than without; levitation alone is left to the physics.
    #[test]
    fn slow_falling_lets_a_hopping_fish_down() {
        let class = Beached {
            aside: 0.0,
            up: 0.5,
            pull: 0.1,
        };
        let hop = |effects: EffectPhysics| {
            let (mut feet, mut velocity) = (DVec3::ZERO, DVec3::ZERO);
            let mut highest: f64 = 0.0;
            for tick in 1..=200 {
                let body = Body {
                    liquid: None,
                    on_ground: tick == 1,
                    ..tadpole(feet)
                };
                let motion = Motion {
                    yaw: 0.0,
                    velocity,
                    max_turn: 30.0,
                    gravity: 0.0,
                    beached: Some(class),
                    first: false,
                    effects,
                    sway: (0.0, 0.0),
                };
                let mut rng = StdRng::seed_from_u64(1);
                let mut movement = MoveControl::default();
                velocity = SwimState::stroke(&body, &mut movement, motion, &mut rng, |way, _| way)
                    .velocity;
                feet += velocity;
                highest = highest.max(feet.y);
                if tick > 1 && feet.y <= 0.0 {
                    return (tick, highest);
                }
            }
            (u64::MAX, highest)
        };
        let (plain, slow) = (
            hop(EffectPhysics::default()),
            hop(EffectPhysics {
                slow_falling: true,
                ..EffectPhysics::default()
            }),
        );
        assert!((plain.1 - 1.5).abs() < 1e-9, "{plain:?}");
        assert!((slow.1 - 1.5).abs() < 1e-9, "{slow:?}");
        assert!(plain.0 < slow.0 && slow.0 < 40, "{plain:?} {slow:?}");
    }

    /// BDS's tadpole turned 30 degrees a tick to a new heading.
    #[test]
    fn a_swimmer_turns_at_most_its_max_turn() {
        let mut movement = MoveControl::default();
        movement.set_swim_wanted(DVec3::new(0.0, 0.0, -6.0), 1.0, true);
        let turned = stroke(&tadpole(DVec3::ZERO), &mut movement, 0.0, DVec3::ZERO);
        assert_eq!(turned.yaw.abs(), 30.0);
    }

    /// `movement.sway` as the guardians have it (0.05, 0.5): on its way north
    /// to south the mob swings to both sides and comes out where it was going.
    #[test]
    fn a_sway_swings_a_swimmer_around_its_way() {
        use crate::entity::mob::components::swim::SwimMovement;
        let sway = SwimMovement {
            max_turn: 30.0,
            sway_amplitude: 0.05,
            sway_frequency: 0.5,
        };
        assert_eq!(sway.sway(0), (0.0, 0.0));
        let mut movement = MoveControl::default();
        let (mut feet, mut velocity) = (DVec3::ZERO, DVec3::ZERO);
        let (mut left, mut right) = (0.0f64, 0.0f64);
        for tick in 0..200 {
            movement.set_swim_wanted(DVec3::new(0.0, 0.0, feet.z + 6.0), 1.0, false);
            let motion = Motion {
                yaw: 0.0,
                velocity,
                max_turn: 0.0,
                gravity: LIVING_GRAVITY,
                beached: None,
                first: false,
                effects: EffectPhysics::default(),
                sway: sway.sway(tick),
            };
            let mut rng = StdRng::seed_from_u64(1);
            velocity =
                SwimState::stroke(&tadpole(feet), &mut movement, motion, &mut rng, |way, _| {
                    way
                })
                .velocity;
            feet += velocity;
            velocity *= WATER_DRAG;
            (left, right) = (left.max(velocity.x), right.min(velocity.x));
        }
        assert!(left > 0.02 && right < -0.02, "{left} {right}");
        assert!(feet.z > 3.0 && feet.x.abs() < 1.0, "{feet}");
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
