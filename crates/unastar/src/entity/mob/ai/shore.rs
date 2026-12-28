//! Goals of the shore mobs that go to a block they looked for:
//! `minecraft:behavior.move_to_water` and `move_to_land` (between the sea and
//! the beach), `lay_egg` (the turtle's eggs in sand, the frog's spawn on
//! water) and `stomp_turtle_egg` (the zombies). Also the paths that lead
//! across the shore, for every goal of a mob with
//! `minecraft:movement.amphibious`.
//!
//! A goal looks at `search_count` random blocks of its box each tick (the
//! published rule) and takes the nearest that suits, so a search never costs
//! more than [`SEEK_MAX_BLOCKS_A_TICK`] blocks a tick. The stomp goal looks
//! for the nearest egg at once and then once in `interval` ticks instead, and
//! skips every chunk section without one. The mob walks onto the clutch, hops
//! on it and breaks it after [`STOMP_TICKS`], as on BDS 1.26.71.
//!
//! Provisional (none of the others is measured): a mob that came ashore or
//! into the water by one of these goals stays there for
//! [`SEEK_REST_TICKS`] to twice that before it goes back; a search whose
//! block has no path waits [`SEEK_RETRY_TICKS`].

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::avoid_block::nearest_block;
use super::carry::griefing;
use super::goals::{Goal, GoalContext};
use super::path::solid;
use super::swim::water_at;
use crate::entity::components::Velocity;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::{
    AmphibiousMovement, BlockSeek, CroakGoal, EatMobGoal, EggRoom, FindTreasureGoal, LayEggGoal,
    MoveToLandGoal, MoveToWaterGoal, PlayDeadGoal, RandomBreachGoal, StompTurtleEggGoal,
    SwimUpForBreathGoal, SwimWithEntityGoal,
};
use crate::entity::mob::constants::{
    PANIC_WATER_RANGE, SEEK_MAX_BLOCKS_A_TICK, SEEK_REST_TICKS, SEEK_RETRY_TICKS, STOMP_HOP_DOWN,
    STOMP_HOP_SPEED, STOMP_HOP_TICKS, STOMP_HOP_UP, STOMP_SOUND_TICKS, STOMP_TICKS,
};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::cell_liquid;
use crate::registry::block::{BlockId, LiquidKind};
use crate::server::game::block_update::support::stays;
use crate::world::chunk::blocks::AIR;

/// Runtime state of these goals.
#[derive(Debug, Default)]
pub struct ShoreState {
    /// The ticks a mob may look for land and for water again.
    land_at: u64,
    water_at: u64,
    /// The tick it may look for a place for its egg again.
    lay_at: u64,
    /// The tick it may look for eggs to stomp again.
    stomp_at: u64,
    /// Where the running goal goes.
    target: DVec3,
    /// The block the running egg goal is about.
    block: Option<IVec3>,
    /// Ticks the mob has laid or stomped.
    worked: u32,
}

/// What an egg goal asks of the world after the mob's tick
/// (`server::game::eggs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EggWork {
    /// Lay the mob's egg on this block.
    Lay(IVec3),
    /// Break the eggs here.
    Stomp(IVec3),
}

/// The specs of the shore mobs' goals `entity` carries.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let seek = |goal, seek: BlockSeek| (goal, seek.priority, seek.controls);
    let goals = [
        entity
            .get::<MoveToWaterGoal>()
            .map(|g| seek(Goal::MoveToWater, g.0)),
        entity
            .get::<MoveToLandGoal>()
            .map(|g| seek(Goal::MoveToLand, g.0)),
        entity
            .get::<LayEggGoal>()
            .map(|g| seek(Goal::LayEgg, g.seek)),
        entity
            .get::<StompTurtleEggGoal>()
            .map(|g| seek(Goal::StompTurtleEgg, g.seek)),
        entity
            .get::<SwimUpForBreathGoal>()
            .map(|g| (Goal::SwimUpForBreath, g.priority, g.controls)),
        entity
            .get::<RandomBreachGoal>()
            .map(|g| (Goal::RandomBreach, g.priority, g.controls)),
        entity
            .get::<SwimWithEntityGoal>()
            .map(|g| (Goal::SwimWithEntity, g.priority, g.controls)),
        entity
            .get::<FindTreasureGoal>()
            .map(|g| (Goal::FindUnderwaterTreasure, g.priority, g.controls)),
        entity
            .get::<PlayDeadGoal>()
            .map(|g| (Goal::PlayDead, g.priority, g.controls)),
        entity
            .get::<CroakGoal>()
            .map(|g| (Goal::Croak, g.priority, g.controls)),
        entity
            .get::<EatMobGoal>()
            .map(|g| (Goal::EatMob, g.priority, g.controls)),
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

/// The bottom centre of `cell`.
fn foot(cell: IVec3) -> DVec3 {
    cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)
}

/// Whether a mob can stand at `cell`, out of the water.
fn dry_land(world: &World, cell: IVec3) -> bool {
    let below = cell - IVec3::Y;
    !solid(world, cell)
        && solid(world, below)
        && cell_liquid(world, cell).is_none()
        && cell_liquid(world, below).is_none()
}

/// Whether `goal` lays its egg on the block at `on` as it is now: one the
/// definition names, with room above it, on which the egg stays. The frog's
/// names sand too, where frog spawn does not (the measured soils).
pub(crate) fn takes_egg(world: &World, goal: &LayEggGoal, on: IVec3) -> bool {
    let room = |cell: IVec3| match cell_liquid(world, cell).map(|liquid| liquid.kind) {
        Some(LiquidKind::Water) => Some(EggRoom::Water),
        Some(LiquidKind::Lava) => Some(EggRoom::Lava),
        None => (world.block_at(cell) == Some(*AIR)).then_some(EggRoom::Air),
    };
    let block = world
        .block_at(on)
        .and_then(|state| world.registry().block_id(state));
    block.is_some_and(|block| goal.on.contains(&block.0))
        && goal
            .room
            .iter()
            .zip(1..)
            .all(|(wanted, up)| room(on + IVec3::Y * up) == Some(*wanted))
        && world
            .registry()
            .get_by_runtime_id(goal.egg)
            .is_some_and(|egg| stays(world, on + IVec3::Y, egg, goal.egg))
}

/// Whether the block at `pos` is a turtle's clutch.
pub(crate) fn clutch_at(world: &World, pos: IVec3) -> bool {
    world
        .block_at(pos)
        .is_some_and(|state| world.registry().is(state, BlockId::TURTLE_EGG))
}

impl GoalContext<'_> {
    /// Whether the mob's paths cross the shore.
    pub(super) fn amphibious(&self) -> bool {
        self.config::<AmphibiousMovement>().is_some()
            && self.policy.can_swim
            && self.policy.can_walk
    }

    /// Search a path to `goal` that may lead over land and through water,
    /// whichever the mob is in. It ends as close to `goal` as it gets.
    pub(super) fn path_across_shore(&mut self, goal: DVec3) -> bool {
        let starts_dry = !self.in_water();
        super::path::find_swim(
            self.world,
            self.table,
            self.physics,
            self.policy,
            self.body.feet,
            goal,
            starts_dry,
            &mut self.scratch.swim,
            &mut self.states.staging,
        )
    }

    /// The nearest of `count` random blocks up to `range` across and `height`
    /// up or down that `suits`.
    fn look_for(
        &mut self,
        (range, height): (i32, i32),
        count: u32,
        suits: impl Fn(IVec3) -> bool,
    ) -> Option<IVec3> {
        let origin = self.body.feet.floor().as_ivec3();
        let mut nearest: Option<(i32, IVec3)> = None;
        for _ in 0..count.min(SEEK_MAX_BLOCKS_A_TICK) {
            let offset = IVec3::new(
                self.rng.gen_range(-range..=range),
                self.rng.gen_range(-height..=height),
                self.rng.gen_range(-range..=range),
            );
            let distance = offset.length_squared();
            if nearest.is_none_or(|(best, _)| distance < best) && suits(origin + offset) {
                nearest = Some((distance, origin + offset));
            }
        }
        nearest.map(|(_, cell)| cell)
    }

    /// Prepare a path to water close by, for the panic of a mob that prefers
    /// it (`prefer_water`, the turtle) and is not in any.
    pub(super) fn prepare_water_path(&mut self) -> Option<DVec3> {
        if self.in_water() {
            return None;
        }
        let world = self.world;
        let water = self.look_for(PANIC_WATER_RANGE, SEEK_MAX_BLOCKS_A_TICK, |cell| {
            water_at(world, cell)
        });
        water
            .map(foot)
            .filter(|target| self.path_across_shore(*target))
    }

    /// The box and the medium (water or not) the goal takes the mob to.
    fn seek_of(&self, goal: Goal) -> Option<(BlockSeek, bool)> {
        match goal {
            Goal::MoveToWater => Some((self.config::<MoveToWaterGoal>()?.0, true)),
            Goal::MoveToLand => Some((self.config::<MoveToLandGoal>()?.0, false)),
            _ => None,
        }
    }

    fn seek_can_start(&mut self, goal: Goal) -> bool {
        let Some((seek, water)) = self.seek_of(goal) else {
            return false;
        };
        let shore = &self.states.shore;
        let ready = if water { shore.water_at } else { shore.land_at };
        if self.in_water() == water || self.tick < ready {
            return false;
        }
        let world = self.world;
        let found = self.look_for((seek.range, seek.height), seek.per_tick, |cell| {
            if water {
                water_at(world, cell)
            } else {
                dry_land(world, cell)
            }
        });
        let Some(target) = found.map(foot) else {
            return false;
        };
        if !self.path_across_shore(target) {
            self.wait_to_seek(water, SEEK_RETRY_TICKS);
            return false;
        }
        self.states.shore.target = target;
        true
    }

    fn wait_to_seek(&mut self, water: bool, ticks: u64) {
        let until = self.tick + ticks;
        if water {
            self.states.shore.water_at = until;
        } else {
            self.states.shore.land_at = until;
        }
    }

    fn seek_can_continue(&self, goal: Goal) -> bool {
        self.seek_of(goal).is_some_and(|(seek, water)| {
            let close = self.body.feet.distance(self.states.shore.target) <= seek.radius;
            !(self.nav.is_done() || close && self.in_water() == water)
        })
    }

    fn seek_stop(&mut self, goal: Goal) {
        self.nav.stop(self.movement);
        let water = goal == Goal::MoveToWater;
        if self.in_water() == water {
            // There: it stays a while before it looks for the way back.
            let rest = SEEK_REST_TICKS + self.rng.gen_range(0..=SEEK_REST_TICKS);
            self.wait_to_seek(!water, rest);
        } else {
            self.wait_to_seek(water, SEEK_RETRY_TICKS);
        }
    }

    pub(super) fn shore_can_start(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::LayEgg => self.lay_can_start(),
            Goal::StompTurtleEgg => self.stomp_can_start(),
            _ => self.seek_can_start(goal),
        }
    }

    pub(super) fn shore_can_continue(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::LayEgg => self.lay_can_continue(),
            Goal::StompTurtleEgg => {
                griefing(self.world)
                    && self
                        .states
                        .shore
                        .block
                        .is_some_and(|egg| clutch_at(self.world, egg))
                    && (self.at_clutch() || !self.nav.is_done())
            }
            _ => self.seek_can_continue(goal),
        }
    }

    pub(super) fn shore_start(&mut self, goal: Goal) {
        self.states.shore.worked = 0;
        let speed = match goal {
            Goal::LayEgg => self
                .config::<LayEggGoal>()
                .map(|goal| goal.seek.speed_multiplier),
            Goal::StompTurtleEgg if self.at_clutch() => {
                self.nav.stop(self.movement);
                return;
            }
            Goal::StompTurtleEgg => self
                .config::<StompTurtleEggGoal>()
                .map(|goal| goal.seek.speed_multiplier),
            _ => self.seek_of(goal).map(|(seek, _)| seek.speed_multiplier),
        };
        self.follow_staged(speed.unwrap_or(1.0));
    }

    pub(super) fn shore_stop(&mut self, goal: Goal) {
        match goal {
            Goal::LayEgg => self.lay_stop(),
            Goal::StompTurtleEgg => self.nav.stop(self.movement),
            _ => self.seek_stop(goal),
        }
        self.states.shore.block = None;
    }

    pub(super) fn shore_tick(&mut self, goal: Goal) {
        match goal {
            Goal::LayEgg => self.lay_tick(),
            Goal::StompTurtleEgg => self.stomp_tick(),
            _ => {}
        }
    }

    // ----- lay_egg -----

    fn lay_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<LayEggGoal>() else {
            return false;
        };
        if self.tick < self.states.shore.lay_at {
            return false;
        }
        let (world, seek) = (self.world, goal.seek);
        let found = self.look_for((seek.range, seek.height), seek.per_tick, |cell| {
            takes_egg(world, goal, cell)
        });
        let Some(on) = found else {
            return false;
        };
        // A mob that lays from below swims into the water it lays on.
        let target = if goal.from_below && water_at(world, on) {
            foot(on)
        } else {
            foot(on + IVec3::Y)
        };
        if !self.path_across_shore(target) {
            self.states.shore.lay_at = self.tick + SEEK_RETRY_TICKS;
            return false;
        }
        self.states.shore.target = target;
        self.states.shore.block = Some(on);
        true
    }

    /// Whether the mob is close enough to where its egg will be.
    fn at_nest(&self, goal: &LayEggGoal, on: IVec3) -> bool {
        self.body.feet.distance(foot(on + IVec3::Y)) <= goal.seek.radius
    }

    fn lay_can_continue(&self) -> bool {
        let (Some(goal), Some(on)) = (self.config::<LayEggGoal>(), self.states.shore.block) else {
            return false;
        };
        takes_egg(self.world, goal, on) && (self.at_nest(goal, on) || !self.nav.is_done())
    }

    fn lay_tick(&mut self) {
        let (Some(goal), Some(on)) = (self.config::<LayEggGoal>(), self.states.shore.block) else {
            return;
        };
        if !self.at_nest(goal, on) {
            return;
        }
        if self.states.shore.worked == 0 {
            self.nav.stop(self.movement);
            if goal.animate {
                self.effects.flags.push((actor_flags::LAYING_EGG, true));
            }
        }
        self.states.shore.worked += 1;
        if self.states.shore.worked >= goal.lay_ticks {
            self.effects.egg = Some(EggWork::Lay(on));
            self.states.shore.block = None;
        }
    }

    fn lay_stop(&mut self) {
        self.nav.stop(self.movement);
        self.states.shore.lay_at = self.tick + SEEK_RETRY_TICKS;
        if self.states.shore.worked > 0 {
            self.effects.flags.push((actor_flags::LAYING_EGG, false));
        }
    }

    // ----- stomp_turtle_egg -----

    fn stomp_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<StompTurtleEggGoal>() else {
            return false;
        };
        if self.tick < self.states.shore.stomp_at || !griefing(self.world) {
            return false;
        }
        self.states.shore.stomp_at = self.tick + u64::from(goal.interval.max(1).unsigned_abs());
        let reach = IVec3::new(goal.seek.range, goal.seek.height, goal.seek.range);
        let registry = self.world.registry();
        let is_egg = |state| registry.is(state, BlockId::TURTLE_EGG);
        let Some(egg) = nearest_block(self.world, self.body.feet, reach, is_egg) else {
            return false;
        };
        let egg = egg.floor().as_ivec3();
        self.states.shore.block = Some(egg);
        self.at_clutch() || self.path_toward(foot(egg))
    }

    /// Whether the mob stands on or against the eggs it goes for.
    fn at_clutch(&self) -> bool {
        let (Some(goal), Some(egg)) =
            (self.config::<StompTurtleEggGoal>(), self.states.shore.block)
        else {
            return false;
        };
        let way = foot(egg) - self.body.feet;
        // Its hops count: a drowned of BDS 1.26.71 that rose 1.62 over the clutch
        // broke it on the same tick as the others.
        way.with_y(0.0).length() <= goal.seek.radius.max(1.0) && (-2.0..=1.0).contains(&way.y)
    }

    fn stomp_tick(&mut self) {
        let Some(egg) = self.states.shore.block else {
            return;
        };
        if !self.at_clutch() {
            return;
        }
        self.look.look_at(
            foot(egg),
            crate::entity::mob::constants::LOOK_AT_PLAYER_HEAD_TURN,
        );
        self.states.shore.worked += 1;
        let worked = self.states.shore.worked;
        let on_it = self.body.on_ground && self.body.feet.floor().as_ivec3() == egg;
        let hop = match worked % STOMP_HOP_TICKS {
            STOMP_HOP_UP if on_it => Some(STOMP_HOP_SPEED),
            STOMP_HOP_DOWN => Some(-STOMP_HOP_SPEED),
            _ => None,
        };
        if let Some(speed) = hop {
            let now = self
                .config::<Velocity>()
                .map_or(DVec3::ZERO, |velocity| velocity.0);
            self.effects.leap = Some(now.with_y(speed));
        }
        if worked >= STOMP_TICKS {
            self.effects.egg = Some(EggWork::Stomp(egg));
            self.states.shore.block = None;
        } else if worked.is_multiple_of(STOMP_SOUND_TICKS) {
            self.effects.sounds.push("block.turtle_egg.attack".into());
        }
    }
}
