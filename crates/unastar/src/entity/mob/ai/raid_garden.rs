//! `minecraft:behavior.raid_garden`: a mob walks to a crop and eats it
//! (the rabbit and carrots) or picks its berries (the fox).
//!
//! With mobGriefing on, the goal looks for the nearest grown crop of its list
//! within `search_range` blocks sideways and `search_height` up and down
//! every [`RAID_SEARCH_TICKS`] to twice that many ticks, the first time within
//! that many. Within
//! `goal_radius` of the crop the mob stops and, after `initial_eat_delay`,
//! bites it every `eat_delay` seconds: a bite takes one growth stage off the
//! crop, with the block's destroy particles. It eats on until the first stage is
//! left, which it leaves, or it has had
//! `max_to_eat` bites, which keep it full for `full_delay` seconds.
//!
//! A plant with berries is picked as a player picks it. The first berry goes in
//! an empty mouth, where the fox eats it later (`behavior.eat_carried_item`);
//! the others drop (Minecraft Wiki). Walk paths go around berry bushes, so a
//! mob that cannot reach the plant itself walks beside it and then straight in.
//!
//! What a bite does is measured (`data/measured/mobs/wilds.json`: 41 ticks apart, six
//! at most); how often the goal looks is provisional (Java Edition's rabbit), the numbers are the definition's and the published
//! defaults.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::LevelEventPacket;
use jolyne::valentine::types::Vec3;
use rand::Rng;

use super::MobBrain;
use super::carry::griefing;
use super::goals::GoalContext;
use crate::entity::mob::components::RaidGardenGoal;
use crate::entity::mob::components::raid_garden::GROWTH_STATE;
use crate::entity::mob::constants::{
    LEVEL_EVENT_PARTICLES_DESTROY_BLOCK, RAID_HEAD_TURN, RAID_SEARCH_TICKS,
};
use crate::entity::mob::gear::mainhand;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::growth::harvest;
use crate::world::chunk::blocks::AIR;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};

/// Runtime state of the raid garden goal.
#[derive(Debug, Default)]
pub struct RaidState {
    /// The next tick the mob looks for a crop; drawn when first asked, so
    /// mobs that appear together do not all look in one tick.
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
    /// Ticks until it looks for a crop again; 0 when that is not decided.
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

/// A plant with berries, or a crop past its first stage: BDS 1.26.51's rabbits bite
/// carrots of every other one, and leave a crop of the first alone.
fn worth_a_bite(registry: &BlockRegistry, goal: &RaidGardenGoal, state: u32) -> bool {
    goal.picks(state) || goal.eats(state) && growth(registry, state).is_none_or(|growth| growth > 0)
}

impl GoalContext<'_> {
    /// The nearest crop that is worth a bite in the goal's search box: for the rabbit 33 x 33
    /// blocks in three layers. A layer of a chunk is read only when the
    /// palette of its section lists a crop, so away from a garden a search
    /// reads no blocks.
    fn ripe_crop(&self, goal: &RaidGardenGoal) -> Option<IVec3> {
        let origin = self.body.feet.floor().as_ivec3();
        let reach = IVec3::new(goal.search_range, goal.search_height, goal.search_range);
        let (min, max) = (origin - reach, origin + reach);
        let (first, last) = (
            world_to_chunk_coords(min.x, min.z),
            world_to_chunk_coords(max.x, max.z),
        );
        let chunks = self.world.get_resource::<ChunkManager>()?;
        let registry = self.world.registry();
        let mut nearest: Option<(i32, IVec3)> = None;
        for cx in first.0..=last.0 {
            for cz in first.1..=last.1 {
                let Some(chunk) = chunks
                    .get_by_coords(cx, cz)
                    .and_then(|chunk| self.world.get::<ChunkData>(chunk))
                else {
                    continue;
                };
                for y in min.y..=max.y {
                    if !chunk.inner.section_may_contain(y, |state| goal.eats(state)) {
                        continue;
                    }
                    for x in min.x.max(cx * 16)..=max.x.min(cx * 16 + 15) {
                        for z in min.z.max(cz * 16)..=max.z.min(cz * 16 + 15) {
                            let (lx, ly, lz) = world_to_local_coords(x, y, z);
                            let state = chunk.inner.get_block(lx, ly, lz);
                            if !worth_a_bite(registry, goal, state) {
                                continue;
                            }
                            let pos = IVec3::new(x, y, z);
                            let distance = (pos - origin).length_squared();
                            if nearest.is_none_or(|(best, _)| distance < best) {
                                nearest = Some((distance, pos));
                            }
                        }
                    }
                }
            }
        }
        nearest.map(|(_, pos)| pos)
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
        let Some(next) = self.states.raid.search_tick else {
            let wait = self.rng.gen_range(1..=RAID_SEARCH_TICKS);
            self.states.raid.search_tick = Some(self.tick + wait);
            return false;
        };
        if self.tick < next || !griefing(self.world) {
            return false;
        }
        self.states.raid.search_tick =
            Some(self.tick + RAID_SEARCH_TICKS + self.rng.gen_range(0..RAID_SEARCH_TICKS));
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
                .is_some_and(|state| worth_a_bite(self.world.registry(), goal, state))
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

/// `mob` picks the berries at `pos`: one for its empty mouth, the rest drop.
fn pick_berries(world: &mut World, mob: Entity, pos: IVec3) {
    for mut stack in harvest::pick(world, mob, pos).unwrap_or_default() {
        if mainhand(world, mob).is_none() && !stack.is_empty() {
            let (one, rest) = stack.split(1);
            super::land::hold(world, mob, one);
            stack = rest;
        }
        harvest::drop_at(world, pos, stack);
    }
}
