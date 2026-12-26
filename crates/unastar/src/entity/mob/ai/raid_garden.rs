//! `minecraft:behavior.raid_garden`: a mob walks to a ripe crop and eats it
//! (the rabbit and carrots) or picks its berries (the fox).
//!
//! With mobGriefing on, the goal looks at one random block of its box a tick,
//! `search_range` blocks sideways and `search_height` up and down, and goes for
//! a ripe crop there. So one carrot is found once in minutes and a field at
//! once: rabbits and foxes of BDS 1.26.71 before 1, 9, 36 and 100 plants took
//! about 3,000 ticks divided by their number, and their boxes hold 3,267 and
//! 3,125 blocks. Within
//! `goal_radius` of the crop the mob stops and, after `initial_eat_delay`,
//! bites it every `eat_delay` seconds: a bite takes one growth stage off the
//! crop, and one at the first stage the crop itself, both with the block's
//! destroy particles. It eats on until the crop is gone or it has had
//! `max_to_eat` bites, which keep it full for `full_delay` seconds.
//!
//! A plant with berries is picked as a player picks it: they all drop, and a fox
//! with an empty mouth picks one up at once (`behavior.pickup_items`), which it
//! eats later (`behavior.eat_carried_item`). Walk paths go around berry bushes, so a
//! mob that cannot reach the plant itself walks beside it and then straight in.
//!
//! The bites are measured too: a stage every 41 ticks, six in all.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::LevelEventPacket;
use jolyne::valentine::types::Vec3;
use rand::Rng;

use super::MobBrain;
use super::carry::griefing;
use super::goals::GoalContext;
use crate::entity::mob::components::RaidGardenGoal;
use crate::entity::mob::components::raid_garden::{GROWTH_STATE, RIPE_GROWTH};
use crate::entity::mob::constants::{LEVEL_EVENT_PARTICLES_DESTROY_BLOCK, RAID_HEAD_TURN};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::growth::harvest;
use crate::world::chunk::blocks::AIR;

/// Runtime state of the raid garden goal.
#[derive(Debug, Default)]
pub struct RaidState {
    /// A mob that ate its fill looks for no crop before this tick.
    search_tick: Option<u64>,
    crop: Option<IVec3>,
    /// Bites since the mob was last full.
    bites: u32,
    /// Ticks until the next bite.
    timer: u32,
    /// Paths searched since the mob set out for the crop.
    paths: u32,
}

/// What a crop eater remembers across a save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Appetite {
    /// Bites since it was last full.
    pub bites: u32,
    /// Ticks until it looks for a crop again; 0 when it is hungry.
    pub wait: u64,
}

impl MobBrain {
    pub fn appetite(&self, now: u64) -> Appetite {
        let raid = &self.states.raid;
        Appetite {
            bites: raid.bites,
            wait: raid.search_tick.map_or(0, |next| next.saturating_sub(now)),
        }
    }

    pub fn set_appetite(&mut self, appetite: Appetite, now: u64) {
        let raid = &mut self.states.raid;
        raid.bites = appetite.bites;
        raid.search_tick = (appetite.wait > 0).then(|| now + appetite.wait);
    }
}

/// A mob that has not arrived after this many paths gives the crop up. A bound
/// on search work.
const MAX_PATHS: u32 = 16;

/// A mob within this many blocks of a berry plant's centre walks straight in:
/// a block and a half, the middle of any block beside it.
const BESIDE_CROP: f64 = 1.5;

/// The growth stage of crop state `state`.
fn growth(registry: &BlockRegistry, state: u32) -> Option<i32> {
    match registry
        .get_by_runtime_id(state)?
        .state_value(state, GROWTH_STATE)?
    {
        StateValue::Int(growth) => Some(growth),
        _ => None,
    }
}

impl GoalContext<'_> {
    /// The random block the goal looks at this tick, if it is a ripe crop.
    fn ripe_crop(&mut self, goal: &RaidGardenGoal) -> Option<IVec3> {
        let mut within = |reach: i32| self.rng.gen_range(-reach..=reach);
        let offset = IVec3::new(
            within(goal.search_range),
            within(goal.search_height),
            within(goal.search_range),
        );
        let crop = self.body.feet.floor().as_ivec3() + offset;
        let state = self.world.block_at(crop)?;
        let ripe = goal.picks(state)
            || goal.eats(state) && growth(self.world.registry(), state) == Some(RIPE_GROWTH);
        ripe.then_some(crop)
    }

    /// Whether the mob stands close enough to `crop` to eat it.
    fn at_crop(&self, goal: &RaidGardenGoal, crop: IVec3) -> bool {
        let delta = centre(crop) - self.body.feet;
        delta.with_y(0.0).length() <= goal.goal_radius
            && (self.body.feet.y - f64::from(crop.y)).abs() <= 1.0
    }

    /// Whether the mob stands beside a plant it has to walk straight into.
    fn beside(&self, goal: &RaidGardenGoal, crop: IVec3) -> bool {
        let delta = foot(crop) - self.body.feet;
        self.picks_at(goal, crop)
            && delta.with_y(0.0).length() <= BESIDE_CROP
            && delta.y.abs() <= 1.0
    }

    fn picks_at(&self, goal: &RaidGardenGoal, crop: IVec3) -> bool {
        self.world
            .block_at(crop)
            .is_some_and(|state| goal.picks(state))
    }

    /// Stage a path to `crop`, or for a plant with berries to a block beside
    /// it.
    fn crop_path(&mut self, goal: &RaidGardenGoal, crop: IVec3) -> bool {
        self.path_toward(foot(crop))
            || self.picks_at(goal, crop)
                && [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z]
                    .into_iter()
                    .any(|side| self.path_toward(foot(crop + side)))
    }

    pub(super) fn raid_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<RaidGardenGoal>() else {
            return false;
        };
        // Full, until then.
        if self
            .states
            .raid
            .search_tick
            .is_some_and(|next| self.tick < next)
            || !griefing(self.world)
        {
            return false;
        }
        let Some(crop) = self.ripe_crop(goal) else {
            return false;
        };
        if !self.at_crop(goal, crop) && !self.crop_path(goal, crop) {
            return false;
        }
        self.states.raid.crop = Some(crop);
        true
    }

    pub(super) fn raid_start(&mut self) {
        let (Some(goal), Some(crop)) = (self.config::<RaidGardenGoal>(), self.states.raid.crop)
        else {
            return;
        };
        self.states.raid.timer = goal.initial_eat_ticks;
        self.states.raid.paths = 0;
        if !self.at_crop(goal, crop) {
            self.follow_staged(goal.base.speed_multiplier);
        }
    }

    pub(super) fn raid_can_continue(&self) -> bool {
        let (Some(goal), Some(crop)) = (self.config::<RaidGardenGoal>(), self.states.raid.crop)
        else {
            return false;
        };
        griefing(self.world)
            && goal
                .max_to_eat
                .is_none_or(|most| self.states.raid.bites < most)
            && self
                .world
                .block_at(crop)
                .is_some_and(|state| goal.eats(state))
    }

    pub(super) fn raid_tick(&mut self) {
        let (Some(goal), Some(crop)) = (self.config::<RaidGardenGoal>(), self.states.raid.crop)
        else {
            return;
        };
        if !self.at_crop(goal, crop) {
            // A hop can carry the mob past its crop: walk back.
            if self.nav.is_done() && self.body.on_ground {
                if self.beside(goal, crop) {
                    let speed = goal.base.speed_multiplier;
                    self.movement.set_wanted(foot(crop), speed, true);
                } else if self.states.raid.paths < MAX_PATHS && self.crop_path(goal, crop) {
                    self.states.raid.paths += 1;
                    self.follow_staged(goal.base.speed_multiplier);
                } else {
                    self.states.raid.crop = None;
                }
            }
            return;
        }
        self.nav.stop(self.movement);
        self.look.look_at(centre(crop), RAID_HEAD_TURN);
        if self.states.raid.timer > 0 {
            self.states.raid.timer -= 1;
            return;
        }
        self.states.raid.timer = goal.eat_ticks;
        self.states.raid.bites += 1;
        self.effects.bite = Some(crop);
    }

    pub(super) fn raid_stop(&mut self) {
        self.nav.stop(self.movement);
        self.states.raid.crop = None;
        let Some(goal) = self.config::<RaidGardenGoal>() else {
            return;
        };
        if goal
            .max_to_eat
            .is_some_and(|most| self.states.raid.bites >= most)
        {
            self.states.raid.bites = 0;
            self.states.raid.search_tick = Some(self.tick + u64::from(goal.full_ticks));
        }
    }
}

fn centre(block: IVec3) -> DVec3 {
    block.as_dvec3() + DVec3::splat(0.5)
}

/// Where a mob stands in the crop's block.
fn foot(crop: IVec3) -> DVec3 {
    crop.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)
}

/// `mob` bites the crop at `pos` (see the module docs).
pub(super) fn bite(world: &mut World, mob: Entity, pos: IVec3) {
    let Some(goal) = world.get::<RaidGardenGoal>(mob).cloned() else {
        return;
    };
    let Some(state) = world.block_at(pos).filter(|&state| goal.eats(state)) else {
        return;
    };
    if goal.picks(state) {
        pick_berries(world, mob, pos);
        return;
    }
    let registry = world.registry();
    let eaten = match growth(registry, state) {
        Some(stage) if stage > 0 => registry
            .get_by_runtime_id(state)
            .and_then(|crop| crop.with_state_value(state, GROWTH_STATE, StateValue::Int(stage - 1)))
            .unwrap_or(*AIR),
        _ => *AIR,
    };
    let at = centre(pos);
    let particles = LevelEventPacket {
        event_id: LEVEL_EVENT_PARTICLES_DESTROY_BLOCK,
        position: Vec3 {
            x: at.x as f32,
            y: at.y as f32,
            z: at.z as f32,
        },
        data: crate::server::game::types::block_network_ids(world).to_wire(state) as i32,
    };
    super::eat_block::replace_block(world, pos, eaten, particles);
}

/// `mob` picks the berries at `pos`: they drop one by one, and it may pick one
/// up again like any item (BDS 1.26.71: two ticks later).
fn pick_berries(world: &mut World, mob: Entity, pos: IVec3) {
    for mut stack in harvest::pick(world, mob, pos).unwrap_or_default() {
        while !stack.is_empty() {
            let (one, rest) = stack.split(1);
            harvest::drop_at(world, pos, one);
            stack = rest;
        }
    }
}
