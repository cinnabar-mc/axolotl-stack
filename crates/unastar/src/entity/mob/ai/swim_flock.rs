//! Schools of fish (`minecraft:flocking`): a swimmer's own course, bent
//! toward the school around it.
//!
//! The weights and distances are the pack's, with the meaning its published
//! field descriptions give them: the way to the fish's own goal counts
//! `goal_weight`; `cohesion_weight` pulls it to the school (its middle with
//! `use_center_of_mass`, else its nearest member) from `cohesion_threshold`
//! until it is within the inner threshold; `separation_weight` pushes it off
//! members closer than `separation_threshold`; `block_weight` pushes it back
//! from what is `block_distance` ahead; `breach_influence` pushes it down
//! where it would leave the water. `loner_chance` of the fish never join.
//! Fewer than `low_flock_limit` are no school yet: they keep their distance and
//! nothing else. A school lower than `min_height` over the ground goes no
//! deeper, one higher than `max_height` no higher.
//!
//! Provisional: how BDS combines them is not measured. Ours adds the
//! weighted unit vectors and takes the direction of the sum. No field says
//! how a school agrees on a way, and with their own goals only, simulated
//! schools fell apart at once; so a member first averages its own way with
//! the headings of the members it sees (the alignment rule of the usual
//! flocking model). From where the heights count, and what a flock below its
//! low bound does, no description says either.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_data_i_ds as ids;
use rand::Rng;
use rand::rngs::StdRng;
use std::sync::Arc;

use super::control::Body;
use super::nearby::{MobView, Nearby};
use super::swim::water_at;
use super::turns::next_turn;
use crate::entity::components::Velocity;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::swim::FlockingConfig;
use crate::entity::mob::constants::FLOCK_SENSE_TICKS;
use crate::registry::collision::Aabb;

/// A swimmer's school as it last looked.
#[derive(Debug, Default)]
pub struct FlockState {
    /// Drawn once: whether this fish swims alone.
    loner: Option<bool>,
    /// Its next turn to look; unset before it first swims.
    look_at: Option<u64>,
    /// Where cohesion pulls to.
    school: Option<DVec3>,
    /// The sum of the members' headings (unit vectors).
    heading: DVec3,
    /// Members too close, at most the config's neighbours.
    crowding: Vec<DVec3>,
    /// Cohesion pulls until the fish is within the inner threshold.
    closing_in: bool,
    /// How high over the ground a member of a school swims, as far as it looks.
    height: Option<f64>,
}

/// The actor data that tells two fish of a kind apart (`match_variants`).
const VARIANT_KEYS: [u32; 4] = [
    ids::VARIANT,
    ids::MARK_VARIANT,
    ids::COLOR_INDEX,
    ids::COLOR_2_INDEX,
];

/// Whether `other` may school with `mob`.
fn schools_with(world: &World, mob: Entity, other: Entity, config: &FlockingConfig) -> bool {
    let (Some(own), Some(theirs)) = (world.get::<MobKind>(mob), world.get::<MobKind>(other)) else {
        return false;
    };
    if !Arc::ptr_eq(&own.0, &theirs.0) {
        return false;
    }
    if !config.match_variants {
        return true;
    }
    let (Some(own), Some(theirs)) = (
        world.get::<EntityMetadata>(mob),
        world.get::<EntityMetadata>(other),
    ) else {
        return false;
    };
    VARIANT_KEYS
        .iter()
        .all(|&key| own.get(key) == theirs.get(key))
}

/// The deepest a school looks for the ground, whatever a pack authors.
const DEEPEST_LOOK: f64 = 16.0;

/// How high `feet` are over the ground under them: looked for down to just past
/// `most`, and more than that when it is deeper.
fn height_over_ground(world: &World, feet: DVec3, most: f64) -> f64 {
    let cell = feet.floor().as_ivec3();
    let deep = most.clamp(0.0, DEEPEST_LOOK).ceil() as i32 + 1;
    let water = (1..=deep)
        .take_while(|down| water_at(world, cell - glam::IVec3::Y * *down))
        .count();
    feet.y - feet.y.floor() + water as f64
}

impl FlockState {
    /// A swimmer that saw `school` when it last looked.
    #[cfg(test)]
    pub(in crate::entity::mob) fn with_school(school: DVec3, height: Option<f64>) -> Self {
        Self {
            loner: Some(false),
            look_at: Some(u64::MAX),
            school: Some(school),
            height,
            ..Self::default()
        }
    }

    /// Where the school is that it saw, and its height over the ground.
    #[cfg(test)]
    pub(in crate::entity::mob) fn seen(&self) -> (Option<DVec3>, Option<f64>) {
        (self.school, self.height)
    }

    /// Look for the school around the mob.
    pub(in crate::entity::mob) fn look(
        &mut self,
        world: &World,
        nearby: &Nearby,
        mob: Entity,
        config: &FlockingConfig,
        body: &Body,
    ) {
        let reach = config.influence_radius;
        let area = Aabb::from_feet(body.feet, body.width, body.height).inflate(DVec3::splat(reach));
        let members = nearby
            .mobs_in(area)
            .filter(|other: &&MobView| {
                other.entity != mob
                    && !other.dead
                    && other.feet.distance_squared(body.feet) <= reach * reach
                    && schools_with(world, mob, other.entity, config)
            })
            .take(config.neighbours)
            .map(|other| {
                let velocity = world
                    .get::<Velocity>(other.entity)
                    .map_or(DVec3::ZERO, |v| v.0);
                (other.feet, velocity.normalize_or_zero())
            });
        self.crowding.clear();
        self.heading = DVec3::ZERO;
        let (mut sum, mut count) = (DVec3::ZERO, 0.0);
        let mut nearest: Option<DVec3> = None;
        let near = |feet: DVec3| feet.distance_squared(body.feet);
        for (feet, heading) in members {
            self.heading += heading;
            sum += feet;
            count += 1.0;
            if nearest.is_none_or(|known| near(feet) < near(known)) {
                nearest = Some(feet);
            }
            if near(feet) < config.separation_threshold * config.separation_threshold {
                self.crowding.push(feet);
            }
        }
        self.height = None;
        if (count as usize) < config.fewest {
            self.heading = DVec3::ZERO;
            self.school = None;
            return;
        }
        if count > 0.0 {
            self.height = Some(height_over_ground(world, body.feet, config.heights.1));
        }
        self.school = if config.use_center_of_mass {
            nearest.map(|_| sum / count)
        } else {
            nearest
        };
    }

    /// The way the mob takes for its own way `goal` (a unit vector).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::entity::mob) fn course(
        &mut self,
        world: &World,
        nearby: &Nearby,
        mob: Entity,
        config: &FlockingConfig,
        body: &Body,
        goal: DVec3,
        tick: u64,
        rng: &mut StdRng,
    ) -> DVec3 {
        let loner = *self
            .loner
            .get_or_insert_with(|| rng.r#gen::<f32>() < config.loner_chance);
        let turn = |from| next_turn(world, mob, from, FLOCK_SENSE_TICKS);
        if !loner && tick >= *self.look_at.get_or_insert_with(|| turn(tick)) {
            self.look_at = Some(turn(tick + 1));
            self.look(world, nearby, mob, config, body);
        }
        let shared = (goal + self.heading).normalize_or(goal);
        let mut way = shared * config.goal_weight;
        if !loner {
            if let Some(school) = self.school {
                let toward = school - body.feet;
                let distance = toward.length();
                self.closing_in = distance > config.cohesion_threshold
                    || (self.closing_in && distance > config.inner_cohesion_threshold);
                if self.closing_in {
                    way += toward.normalize_or_zero() * config.cohesion_weight;
                }
            }
            for member in &self.crowding {
                way += (body.feet - *member).normalize_or_zero() * config.separation_weight;
            }
        }
        let middle = body.centre();
        let ahead = middle + shared * config.block_distance;
        if !water_at(world, ahead.floor().as_ivec3()) {
            way -= shared * config.block_weight;
        }
        // Half a block above its back is out of the water: do not breach.
        let above = body.feet + DVec3::Y * (body.height + 0.5);
        if way.y > 0.0 && !water_at(world, above.floor().as_ivec3()) {
            way.y -= config.breach_influence;
        }
        let mut way = way.normalize_or(goal);
        if let Some(height) = self.height {
            let (least, most) = config.heights;
            if height < least {
                way.y = way.y.max(0.0);
            } else if height > most {
                way.y = way.y.min(0.0);
            }
        }
        way
    }
}
