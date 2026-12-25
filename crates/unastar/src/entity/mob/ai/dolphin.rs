//! The dolphin's goals in the water: `minecraft:behavior.swim_up_for_breath`,
//! `random_breach`, `swim_with_entity` and `find_underwater_treasure`. It swims with the swim control of
//! the fish (`super::swim`), as any mob whose navigation only swims and whose
//! definition names no move control.
//!
//! Provisional, none of it is measured: the air left when it goes for a
//! breath ([`BREATH_ALARM_TICKS`]) and the forward push of a leap
//! ([`BREACH_PUSH`]) are Java Edition's; it leaps only where the water goes
//! on for [`BREACH_RUN`] blocks ahead, so that it does not strand itself.
//! A dolphin that was bribed swims toward the nearest shipwreck or ocean ruin the
//! loaded chunks know (`world::known_structures`), until it is there or has swum
//! `stop_distance`. That its `search_range` counts chunks is ours: 30 blocks would
//! be less than the 50 it swims.
//!
//! The speed boost a player gets from a dolphin beside it is not given: the
//! server's own copy of the player's movement knows no such boost and would
//! correct a client that had it.

use bevy_ecs::prelude::Entity;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::control::forward;
use super::goals::{Goal, GoalContext};
use super::path::solid;
use super::swim::water_at;
use super::targeting::Candidate;
use crate::entity::components::AirSupply;
use crate::entity::mob::components::{
    FindTreasureGoal, JumpConfig, RandomBreachGoal, SwimUpForBreathGoal, SwimWithEntityGoal,
};
use crate::entity::mob::constants::{
    BREACH_MAX_TICKS, BREACH_PUSH, BREACH_RISE_TICKS, BREACH_RUN, BREATH_ALARM_TICKS,
    BREATH_MAX_TICKS, DEFAULT_JUMP_POWER, LOOK_AT_PLAYER_HEAD_TURN, RANDOM_POS_ATTEMPTS,
    SEEK_RETRY_TICKS,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::interaction::bribe::Bribed;
use crate::entity::riding;
use crate::entity::systems::physics::living_liquid;
use crate::registry::block::LiquidKind;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords};
use crate::world::known_structures::KnownStructure;

/// Feet this far above the bottom of the top block of water hold the head in
/// the air.
const HEAD_OUT: f64 = 0.9;
/// The feet are at least this far above the bottom of the top block of water
/// when a leap starts.
const BREACH_DEPTH: f64 = 0.2;
/// How far ahead a dolphin beside its friend steers.
const ALONGSIDE: f64 = 4.0;

/// How far ahead a dolphin that leads somewhere steers.
const LEG: f64 = 8.0;
/// This near to the middle of a treasure, on the level, it has arrived.
const ARRIVED: f64 = 8.0;

/// Whether a dolphin leads to `structure`: a shipwreck or an ocean ruin.
fn is_treasure(structure: &KnownStructure) -> bool {
    use unastar_data::structure_names::java;
    let named = |names: &[String]| names.iter().any(|name| **name == *structure.name);
    named(java("shipwreck")) || named(java("ruins"))
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum Breach {
    #[default]
    Over,
    /// On its way to the surface.
    Rising,
    /// Out of the water for so many ticks.
    Leaping(u32),
}

impl DolphinState {
    /// It leapt out of the water by its own goal.
    pub(super) fn leaping(&self) -> bool {
        matches!(self.breach, Breach::Leaping(_))
    }
}

/// Runtime state of these goals.
#[derive(Debug, Default)]
pub struct DolphinState {
    /// The running breath goal gives up, and the next may start, at this tick.
    breath_at: u64,
    /// Where the mob holds its head into the air.
    surface: DVec3,
    breach: Breach,
    /// The mob gives up rising, and may breach again, at this tick.
    breach_at: u64,
    /// Whom the mob swims with, where that one was at the last check and the
    /// ticks to the next.
    friend: Option<Entity>,
    friend_at: DVec3,
    check_in: u32,
    /// Where the treasure is, where the mob set off to it, and the tick it may
    /// look for one again.
    treasure: DVec3,
    set_off: DVec3,
    treasure_at: u64,
}

impl GoalContext<'_> {
    /// The top block of the water over `cell`, at most `height` up, when
    /// `room` blocks above it are free.
    fn surface_over(&self, cell: IVec3, height: i32, room: i32) -> Option<IVec3> {
        let top = (0..=height)
            .map(|up| cell + IVec3::Y * up)
            .take_while(|&at| water_at(self.world, at))
            .last()?;
        let free = (1..=room).all(|up| {
            let above = top + IVec3::Y * up;
            !water_at(self.world, above) && !solid(self.world, above)
        });
        free.then_some(top)
    }

    pub(super) fn dolphin_can_start(&mut self, goal: Goal) -> bool {
        if !self.swimming() {
            return false;
        }
        match goal {
            Goal::SwimUpForBreath => self.breath_can_start(),
            Goal::RandomBreach => self.breach_can_start(),
            Goal::SwimWithEntity => self.friend_can_start(),
            Goal::FindUnderwaterTreasure => self.treasure_can_start(),
            _ => false,
        }
    }

    pub(super) fn dolphin_can_continue(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::SwimUpForBreath => {
                self.swimming()
                    && self.tick < self.states.dolphin.breath_at
                    && self
                        .config::<AirSupply>()
                        .is_some_and(|air| air.current_ticks < air.max_ticks)
            }
            Goal::RandomBreach => match self.states.dolphin.breach {
                Breach::Over => false,
                Breach::Rising => self.swimming() && self.tick < self.states.dolphin.breach_at,
                // The tick it leaps it is still in the water.
                Breach::Leaping(ticks) => {
                    ticks < BREACH_MAX_TICKS
                        && !self.body.on_ground
                        && (ticks < 4 || !self.swimming())
                }
            },
            Goal::SwimWithEntity => self.swimming() && self.states.dolphin.friend.is_some(),
            Goal::FindUnderwaterTreasure => self.treasure_can_continue(),
            _ => false,
        }
    }

    pub(super) fn dolphin_start(&mut self, goal: Goal) {
        let speed = match goal {
            Goal::SwimUpForBreath => {
                self.states.dolphin.breath_at = self.tick + BREATH_MAX_TICKS;
                self.config::<SwimUpForBreathGoal>()
                    .map(|goal| goal.speed_multiplier)
            }
            Goal::RandomBreach => {
                self.states.dolphin.breach = Breach::Rising;
                self.states.dolphin.breach_at = self.tick + BREACH_RISE_TICKS;
                self.config::<RandomBreachGoal>()
                    .map(|goal| goal.speed_multiplier)
            }
            // The first check, this tick, sets off.
            _ => return,
        };
        self.follow_staged(speed.unwrap_or(1.0));
    }

    pub(super) fn dolphin_stop(&mut self, goal: Goal) {
        self.nav.stop(self.movement);
        match goal {
            Goal::SwimUpForBreath => {
                self.states.dolphin.breath_at = self.tick + SEEK_RETRY_TICKS;
            }
            Goal::RandomBreach => {
                if matches!(self.states.dolphin.breach, Breach::Leaping(_)) && self.swimming() {
                    self.effects.sounds.push("splash".into());
                }
                let cooldown = self
                    .config::<RandomBreachGoal>()
                    .map_or(0, |goal| goal.cooldown_ticks);
                self.states.dolphin.breach = Breach::Over;
                self.states.dolphin.breach_at = self.tick + u64::from(cooldown);
            }
            Goal::FindUnderwaterTreasure => {
                self.states.dolphin.treasure_at = self.tick + SEEK_RETRY_TICKS;
            }
            _ => self.states.dolphin.friend = None,
        }
    }

    pub(super) fn dolphin_tick(&mut self, goal: Goal) {
        match goal {
            Goal::SwimUpForBreath if self.nav.is_done() => {
                let speed = self
                    .config::<SwimUpForBreathGoal>()
                    .map_or(1.0, |goal| goal.speed_multiplier);
                self.movement
                    .set_swim_wanted(self.states.dolphin.surface, speed, true);
            }
            Goal::RandomBreach => self.breach_tick(),
            Goal::SwimWithEntity => self.friend_tick(),
            Goal::FindUnderwaterTreasure => self.treasure_tick(),
            _ => {}
        }
    }

    // ----- swim_up_for_breath -----

    fn breath_can_start(&mut self) -> bool {
        let (Some(goal), Some(air)) = (
            self.config::<SwimUpForBreathGoal>(),
            self.config::<AirSupply>(),
        ) else {
            return false;
        };
        if air.current_ticks >= BREATH_ALARM_TICKS || self.tick < self.states.dolphin.breath_at {
            return false;
        }
        let here = self.body.feet.floor().as_ivec3();
        // Straight up, else up a column beside it.
        let mut top = self.surface_over(here, goal.height, 1);
        for _ in 0..RANDOM_POS_ATTEMPTS {
            if top.is_some() {
                break;
            }
            let aside = IVec3::new(
                self.rng.gen_range(-goal.radius..=goal.radius),
                0,
                self.rng.gen_range(-goal.radius..=goal.radius),
            );
            top = self.surface_over(here + aside, goal.height, 1);
        }
        // Published: with no air in reach it heads straight up.
        let target =
            top.unwrap_or(here + IVec3::Y * goal.height).as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
        if top != Some(here) && !self.path_to(target) {
            self.states.dolphin.breath_at = self.tick + SEEK_RETRY_TICKS;
            return false;
        }
        if top == Some(here) {
            // Under the surface already: only its head has to go up.
            self.states.staging.clear();
        }
        self.states.dolphin.surface = target + DVec3::Y * HEAD_OUT;
        true
    }

    // ----- random_breach -----

    fn breach_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<RandomBreachGoal>() else {
            return false;
        };
        if self.tick < self.states.dolphin.breach_at
            || (goal.interval > 0 && self.rng.gen_range(0..goal.interval) != 0)
        {
            return false;
        }
        let here = self.body.feet.floor().as_ivec3();
        let top = (0..RANDOM_POS_ATTEMPTS).find_map(|_| {
            let aside = IVec3::new(
                self.rng.gen_range(-goal.xz_dist..=goal.xz_dist),
                0,
                self.rng.gen_range(-goal.xz_dist..=goal.xz_dist),
            );
            if aside == IVec3::ZERO {
                return None;
            }
            self.surface_over(here + aside, goal.y_dist, 2)
        });
        let Some(top) = top else {
            return false;
        };
        self.states.dolphin.surface = top.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
        self.path_to(self.states.dolphin.surface)
    }

    fn breach_tick(&mut self) {
        match self.states.dolphin.breach {
            Breach::Rising if self.nav.is_done() => {
                let surface = self.states.dolphin.surface.y;
                if self.body.feet.y < surface + BREACH_DEPTH {
                    // The water would hold back a leap from deeper down.
                    let up = self.body.feet.with_y(surface + HEAD_OUT);
                    self.movement.set_swim_wanted(up, 1.0, true);
                    return;
                }
                let ahead = forward(self.yaw);
                let clear = (0..=BREACH_RUN).all(|k| {
                    let at = (self.body.feet + ahead * f64::from(k)).with_y(surface);
                    let cell = at.floor().as_ivec3();
                    water_at(self.world, cell) && !solid(self.world, cell + IVec3::Y)
                });
                if !clear {
                    self.states.dolphin.breach = Breach::Over;
                    return;
                }
                let power = self
                    .config::<JumpConfig>()
                    .map_or(DEFAULT_JUMP_POWER, |jump| jump.jump_power);
                self.effects.leap = Some(ahead * BREACH_PUSH + DVec3::Y * f64::from(power));
                self.effects.sounds.push("jump".into());
                self.states.dolphin.breach = Breach::Leaping(0);
            }
            Breach::Leaping(ticks) => self.states.dolphin.breach = Breach::Leaping(ticks + 1),
            Breach::Rising | Breach::Over => {}
        }
    }

    // ----- swim_with_entity -----

    /// Whether `other` is in water, on nothing it rides.
    fn swims_along(&self, other: &Candidate) -> bool {
        riding::mount_of(self.world, other.entity).is_none()
            && living_liquid(self.world, other.aabb) == Some(LiquidKind::Water)
    }

    fn friend_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<SwimWithEntityGoal>() else {
            return false;
        };
        if self.rng.r#gen::<f32>() >= goal.success_rate {
            return false;
        }
        let feet = self.body.feet;
        let area = self.aabb().inflate(DVec3::splat(goal.search_range));
        let friend = self
            .nearby
            .players_within(feet, goal.search_range)
            .map(|player| player.entity)
            .chain(self.nearby.mobs_in(area).map(|mob| mob.entity))
            .filter(|&other| other != self.entity)
            .filter(|&other| {
                let facts = MobFacts {
                    world: self.world,
                    entity: self.entity,
                    other: Some(other),
                };
                goal.types.iter().any(|filter| filter.evaluate(&facts))
            })
            .filter_map(|other| Candidate::of(self.world, other))
            .filter(|other| self.swims_along(other))
            .min_by(|a, b| {
                a.feet()
                    .distance_squared(feet)
                    .total_cmp(&b.feet().distance_squared(feet))
            });
        let state = &mut self.states.dolphin;
        state.friend = friend.map(|friend| friend.entity);
        state.friend_at = friend.map_or(DVec3::ZERO, |friend| friend.feet());
        state.check_in = 0;
        friend.is_some()
    }

    fn friend_tick(&mut self) {
        let (Some(goal), Some(friend)) = (
            self.config::<SwimWithEntityGoal>(),
            self.states
                .dolphin
                .friend
                .and_then(|friend| Candidate::of(self.world, friend)),
        ) else {
            self.states.dolphin.friend = None;
            return;
        };
        self.look.look_at(friend.eye, LOOK_AT_PLAYER_HEAD_TURN);
        if self.states.dolphin.check_in > 0 {
            self.states.dolphin.check_in -= 1;
            return;
        }
        self.states.dolphin.check_in = goal.check_ticks - 1;
        let at = friend.feet();
        let heading = at - std::mem::replace(&mut self.states.dolphin.friend_at, at);
        let distance = at.distance(self.body.feet);
        let leaves = !self.swims_along(&friend) && self.rng.r#gen::<f32>() < goal.chance_to_stop;
        if leaves || distance > goal.search_range {
            self.states.dolphin.friend = None;
            return;
        }
        if distance > goal.match_distance {
            let hurry = if distance > goal.catch_up_distance {
                goal.catch_up_multiplier
            } else {
                1.0
            };
            if self.path_to(at) {
                self.follow_staged(goal.speed_multiplier * hurry);
            }
            return;
        }
        // Beside its friend it goes the way that one goes.
        self.nav.stop(self.movement);
        if heading.length_squared() > 1.0e-4 {
            let ahead = self.body.feet + heading.normalize() * ALONGSIDE;
            self.movement
                .set_swim_wanted(ahead, goal.speed_multiplier, false);
        }
    }

    // ----- find_underwater_treasure -----

    fn treasure_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<FindTreasureGoal>() else {
            return false;
        };
        if self.config::<Bribed>().is_none() || self.tick < self.states.dolphin.treasure_at {
            return false;
        }
        // Whatever comes of it, the next look waits.
        self.states.dolphin.treasure_at = self.tick + SEEK_RETRY_TICKS;
        let feet = self.body.feet;
        let Some(treasure) = self.nearest_treasure(goal.range) else {
            return false;
        };
        let state = &mut self.states.dolphin;
        state.treasure = treasure;
        state.set_off = feet;
        treasure.with_y(feet.y).distance(feet) > ARRIVED
    }

    /// The middle of the nearest treasure the loaded chunks up to `range` away
    /// know. A look at some thousand short lists, twice for a bribe at most.
    fn nearest_treasure(&self, range: i32) -> Option<DVec3> {
        let feet = self.body.feet;
        let cell = feet.floor().as_ivec3();
        let (cx, cz) = world_to_chunk_coords(cell.x, cell.z);
        let chunks = self.world.get_resource::<ChunkManager>()?;
        (cx - range..=cx + range)
            .flat_map(|x| (cz - range..=cz + range).map(move |z| (x, z)))
            .filter_map(|(x, z)| self.world.get::<ChunkData>(chunks.get_by_coords(x, z)?))
            .filter_map(|chunk| chunk.inner.known_structures())
            .flatten()
            .filter(|structure| is_treasure(structure))
            .map(|known| (known.bounds.min + known.bounds.max).as_dvec3() / 2.0)
            .min_by(|a, b| {
                let away = |at: &DVec3| at.with_y(feet.y).distance_squared(feet);
                away(a).total_cmp(&away(b))
            })
    }

    fn treasure_can_continue(&self) -> bool {
        let (feet, state) = (self.body.feet, &self.states.dolphin);
        self.swimming()
            && state.treasure.with_y(feet.y).distance(feet) > ARRIVED
            && self
                .config::<FindTreasureGoal>()
                .is_some_and(|goal| feet.distance(state.set_off) < goal.stop_distance)
    }

    fn treasure_tick(&mut self) {
        if !self.nav.is_done() {
            return;
        }
        let Some(goal) = self.config::<FindTreasureGoal>() else {
            return;
        };
        let feet = self.body.feet;
        let way = self.states.dolphin.treasure.with_y(feet.y) - feet;
        let ahead = feet + way.clamp_length_max(LEG);
        if self.path_to(ahead) {
            self.follow_staged(goal.speed_multiplier);
        } else {
            self.movement
                .set_swim_wanted(ahead, goal.speed_multiplier, false);
        }
    }
}
