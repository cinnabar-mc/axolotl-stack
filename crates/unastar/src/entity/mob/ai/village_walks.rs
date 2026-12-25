//! The walks of a village: `minecraft:behavior.explore_outskirts`,
//! `.inspect_bookshelf`, `.move_indoors`, `.move_outdoors`, `.play`,
//! `.move_through_village` and `.stroll_towards_village`.
//!
//! - A villager without work walks to a random point of its village's border or
//!   up to `explore_dist` beyond it, and then to points around that one.
//! - A librarian goes to the nearest bookshelf in reach and looks at it.
//! - A villager under the open sky goes home at night and in the rain; one that
//!   celebrates goes out from under its roof.
//! - A child runs after the nearest other child, or away when there is none.
//! - A golem walks at night from place to place of the village it is in, to
//!   those first where it was not lately.
//! - A fox walks towards the middle of a village near it.
//!
//! The distances, speeds, chances and times are the packs'. Provisional, none is
//! captured from BDS: what sends a villager home (Java Edition's night and
//! rain), how long a bookshelf is looked at and how often one is looked for, and
//! how many places a golem remembers (Java Edition's 15).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::goals::{Goal, GoalContext};
use super::nearby::MobView;
use super::turns::next_turn;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::village_walks::{
    ExploreOutskirtsGoal, InspectBookshelfGoal, MoveIndoorsGoal, MoveOutdoorsGoal,
    MoveThroughVillageGoal, PlayGoal, SpotSearch, StrollTowardsVillageGoal,
};
use crate::entity::mob::constants::LOOK_AT_PLAYER_HEAD_TURN;
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::village::census::highest_floor;
use crate::entity::mob::village::poi::Claims;
use crate::entity::mob::village::settlement::{Bounds, Member, Villages};
use crate::entity::systems::BlockSource;
use crate::registry::collision::Aabb;
use crate::world::clock;
use crate::world::weather::sky::{open_to_sky, rain_height, rains_on};

/// Ticks until a walk without a way is tried again, where the packs give none.
const NO_WAY_TICKS: u64 = 200;
/// Ticks between two looks for a reason to walk.
const LOOK_TICKS: u64 = 20;
/// Ticks a walk may take, where the packs give no time.
const WALK_TICKS: u64 = 600;
/// How long a librarian looks at a bookshelf, and rests before the next.
const READ_TICKS: std::ops::RangeInclusive<u64> = 60..=100;
const READ_REST_TICKS: u64 = 600;
/// How far above and below its feet the ground of the outskirts is looked for.
const GROUND_REACH: i32 = 12;
/// The paths searched for one way out from under a roof.
const WAYS_OUT: usize = 3;
/// The places a golem remembers, and how near it goes to each.
const PLACES_SEEN: usize = 15;
const PLACE_RADIUS: f64 = 2.5;
/// Ticks between two paths to a friend.
const CHASE_TICKS: u64 = 10;

/// One walk.
#[derive(Debug, Default)]
struct Trip {
    /// It does not start before this tick.
    ready_at: u64,
    to: DVec3,
    /// The tick it ends at.
    until: u64,
    there: bool,
    /// The tick of its next step, where it has several.
    next: u64,
}

/// Runtime state of these goals.
#[derive(Debug, Default)]
pub struct VillageWalks {
    explore: Trip,
    shelf: Trip,
    indoors: Trip,
    outdoors: Trip,
    through: Trip,
    towards: Trip,
    play: Trip,
    friend: Option<Entity>,
    /// The places a golem was at lately, the oldest first.
    seen: Vec<IVec3>,
}

impl VillageWalks {
    fn trip(&mut self, goal: Goal) -> &mut Trip {
        match goal {
            Goal::ExploreOutskirts => &mut self.explore,
            Goal::InspectBookshelf => &mut self.shelf,
            Goal::MoveIndoors => &mut self.indoors,
            Goal::MoveOutdoors => &mut self.outdoors,
            Goal::MoveThroughVillage => &mut self.through,
            Goal::StrollTowardsVillage => &mut self.towards,
            _ => &mut self.play,
        }
    }
}

/// The goals of this module that `entity` has.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let goals = [
        entity
            .get::<ExploreOutskirtsGoal>()
            .map(|g| (Goal::ExploreOutskirts, g.base.priority, g.controls)),
        entity
            .get::<InspectBookshelfGoal>()
            .map(|g| (Goal::InspectBookshelf, g.base.priority, g.controls)),
        entity
            .get::<MoveIndoorsGoal>()
            .map(|g| (Goal::MoveIndoors, g.base.priority, g.controls)),
        entity
            .get::<MoveOutdoorsGoal>()
            .map(|g| (Goal::MoveOutdoors, g.base.priority, g.controls)),
        entity
            .get::<MoveThroughVillageGoal>()
            .map(|g| (Goal::MoveThroughVillage, g.base.priority, g.controls)),
        entity
            .get::<StrollTowardsVillageGoal>()
            .map(|g| (Goal::StrollTowardsVillage, g.base.priority, g.controls)),
        entity
            .get::<PlayGoal>()
            .map(|g| (Goal::Play, g.base.priority, g.controls)),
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

/// How far `feet` are from `point` sideways.
fn across(feet: DVec3, point: DVec3) -> f64 {
    (point - feet).with_y(0.0).length()
}

fn top_middle(block: IVec3) -> DVec3 {
    block.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)
}

/// Whether `point` is outside `bounds` or at most `margin` inside its border.
fn is_outskirts(bounds: Bounds, margin: DVec3, point: DVec3) -> bool {
    let low = bounds.min.as_dvec3() + margin;
    let high = bounds.max.as_dvec3() + 1.0 - margin;
    point.x < low.x || point.z < low.z || point.x > high.x || point.z > high.z
}

impl GoalContext<'_> {
    fn walk_speed(&self, goal: Goal) -> f32 {
        let base = match goal {
            Goal::ExploreOutskirts => self.config::<ExploreOutskirtsGoal>().map(|g| g.base),
            Goal::InspectBookshelf => self.config::<InspectBookshelfGoal>().map(|g| g.base),
            Goal::MoveIndoors => self.config::<MoveIndoorsGoal>().map(|g| g.base),
            Goal::MoveOutdoors => self.config::<MoveOutdoorsGoal>().map(|g| g.base),
            Goal::MoveThroughVillage => self.config::<MoveThroughVillageGoal>().map(|g| g.base),
            Goal::StrollTowardsVillage => self.config::<StrollTowardsVillageGoal>().map(|g| g.base),
            _ => self.config::<PlayGoal>().map(|g| g.base),
        };
        base.map_or(1.0, |base| base.speed_multiplier)
    }

    /// Set out for `to` until `until`, or wait `rest` ticks when no path is
    /// staged.
    fn set_out(&mut self, goal: Goal, to: Option<DVec3>, ticks: u64, rest: u64) -> bool {
        let tick = self.tick;
        // Nobody searched: it asks again soon.
        let rest = if self.search_refused() { 1 } else { rest };
        let trip = self.states.walks.trip(goal);
        *trip = match to {
            Some(to) => Trip {
                to,
                until: tick + ticks,
                ..Trip::default()
            },
            None => Trip {
                ready_at: tick + rest,
                ..Trip::default()
            },
        };
        to.is_some()
    }

    /// Whether it is this mob's turn to look for a reason to run `goal`.
    fn looks_for(&mut self, goal: Goal) -> bool {
        self.tick >= self.states.walks.trip(goal).ready_at
            && next_turn(self.world, self.entity, self.tick, LOOK_TICKS) == self.tick
    }

    pub(super) fn walk_can_start(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::ExploreOutskirts => self.explore_can_start(),
            Goal::InspectBookshelf => self.shelf_can_start(),
            Goal::MoveIndoors => self.indoors_can_start(),
            Goal::MoveOutdoors => self.outdoors_can_start(),
            Goal::MoveThroughVillage => self.through_can_start(),
            Goal::StrollTowardsVillage => self.towards_can_start(),
            _ => self.play_can_start(),
        }
    }

    pub(super) fn walk_start(&mut self, goal: Goal) {
        let speed = self.walk_speed(goal);
        self.follow_staged(speed);
    }

    pub(super) fn walk_can_continue(&mut self, goal: Goal) -> bool {
        self.tick < self.states.walks.trip(goal).until
    }

    pub(super) fn walk_tick(&mut self, goal: Goal) {
        match goal {
            Goal::ExploreOutskirts => self.explore_tick(),
            Goal::InspectBookshelf => self.shelf_tick(),
            Goal::MoveIndoors => {
                let block = self.body.feet.floor().as_ivec3();
                let inside = !open_to_sky(self.world, block);
                self.walk_on(goal, if inside { f64::MAX } else { 1.0 });
            }
            Goal::MoveOutdoors => {
                let radius = self.config::<MoveOutdoorsGoal>().map_or(0.0, |g| g.radius);
                self.walk_on(goal, radius);
            }
            Goal::MoveThroughVillage => {
                if self.walk_on(goal, PLACE_RADIUS) {
                    let place = self.states.walks.through.to.floor().as_ivec3();
                    let seen = &mut self.states.walks.seen;
                    if seen.len() >= PLACES_SEEN {
                        seen.remove(0);
                    }
                    seen.push(place);
                }
            }
            Goal::StrollTowardsVillage => {
                let radius = self
                    .config::<StrollTowardsVillageGoal>()
                    .map_or(0.0, |g| g.radius);
                self.walk_on(goal, radius);
            }
            _ => self.play_tick(),
        }
    }

    pub(super) fn walk_stop(&mut self, goal: Goal) {
        self.nav.stop(self.movement);
        let rest = match goal {
            Goal::InspectBookshelf => READ_REST_TICKS,
            Goal::StrollTowardsVillage => self
                .config::<StrollTowardsVillageGoal>()
                .map_or(0, |g| g.cooldown_ticks),
            _ => 0,
        };
        self.states.walks.friend = None;
        let ready_at = self.tick + rest;
        *self.states.walks.trip(goal) = Trip {
            ready_at,
            ..Trip::default()
        };
    }

    /// Walk on to where the trip of `goal` leads. It ends within `radius` of it,
    /// for which this returns `true`, or without a way.
    fn walk_on(&mut self, goal: Goal, radius: f64) -> bool {
        let to = self.states.walks.trip(goal).to;
        let there = across(self.body.feet, to) <= radius;
        if there {
            self.states.walks.trip(goal).until = 0;
        } else if self.nav.is_done() {
            if self.leg_toward(to) {
                let speed = self.walk_speed(goal);
                self.follow_staged(speed);
            } else if !self.search_refused() {
                self.states.walks.trip(goal).until = 0;
            }
        }
        there
    }

    /// The bounds of the village the mob belongs to.
    fn own_bounds(&self) -> Option<Bounds> {
        let member = self.config::<Member>()?;
        let villages = self.world.get_resource::<Villages>()?;
        Some(villages.get(member.village)?.bounds())
    }

    // ----- behavior.explore_outskirts -----

    /// A random point of the border of `bounds`, or up to `beyond` outside it.
    fn border_point(&mut self, bounds: Bounds, beyond: f64) -> Option<DVec3> {
        let out = self.rng.gen_range(0.0..=beyond).round() as i32;
        let (min, max) = (bounds.min, bounds.max);
        let x = self.rng.gen_range(min.x..=max.x);
        let z = self.rng.gen_range(min.z..=max.z);
        let (x, z) = match self.rng.gen_range(0..4) {
            0 => (min.x - out, z),
            1 => (max.x + out, z),
            2 => (x, min.z - out),
            _ => (x, max.z + out),
        };
        let top = self.body.feet.floor().as_ivec3().y + GROUND_REACH;
        let ground = highest_floor(self.world, IVec3::new(x, top, z), 2 * GROUND_REACH)?;
        Some(top_middle(ground + IVec3::Y))
    }

    fn explore_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<ExploreOutskirtsGoal>() else {
            return false;
        };
        if !self.looks_for(Goal::ExploreOutskirts) {
            return false;
        }
        let Some(bounds) = self.own_bounds() else {
            return false;
        };
        let size = (bounds.max - bounds.min + IVec3::ONE).as_dvec3();
        if 2.0 * (size.x + size.z) < goal.perimeter {
            return false;
        }
        let to = self
            .border_point(bounds, goal.beyond)
            .filter(|point| self.leg_toward(*point));
        self.set_out(Goal::ExploreOutskirts, to, goal.travel_ticks, NO_WAY_TICKS)
    }

    fn explore_tick(&mut self) {
        let Some(goal) = self.config::<ExploreOutskirtsGoal>() else {
            return;
        };
        if !self.states.walks.explore.there {
            if self.walk_on(Goal::ExploreOutskirts, goal.near) {
                self.nav.stop(self.movement);
                let (least, most) = goal.wait;
                let first = self.rng.gen_range(least..=most);
                let trip = &mut self.states.walks.explore;
                trip.there = true;
                trip.until = self.tick + most;
                trip.next = self.tick + first;
            }
            return;
        }
        if !self.nav.is_done() || self.tick < self.states.walks.explore.next {
            return;
        }
        let wait = self.rng.gen_range(goal.wait.0..=goal.wait.1) as f64 / goal.ratio;
        self.states.walks.explore.next = self.tick + (wait as u64).max(1);
        let (sideways, up) = goal.next;
        let offset = IVec3::new(
            self.rng.gen_range(-sideways..=sideways),
            self.rng.gen_range(-up..=up),
            self.rng.gen_range(-sideways..=sideways),
        );
        let point = self.states.walks.explore.to + offset.as_dvec3();
        let outside = self
            .own_bounds()
            .is_some_and(|bounds| is_outskirts(bounds, goal.margin, point));
        if outside && self.path_toward(point) {
            self.follow_staged(goal.base.speed_multiplier);
        }
    }

    // ----- behavior.inspect_bookshelf -----

    /// The nearest block in reach of `search` whose state is in `states`.
    fn nearest_of(&mut self, search: SpotSearch, states: (u32, u32)) -> Option<IVec3> {
        let origin = self.body.feet.floor().as_ivec3();
        let SpotSearch {
            range,
            height,
            count,
        } = search;
        let wanted = |world: &World, offset: &IVec3| {
            world
                .block_at(origin + *offset)
                .is_some_and(|state| (states.0..=states.1).contains(&state))
        };
        let found = if count > 0 {
            let mut offsets = Vec::new();
            for _ in 0..count {
                offsets.push(IVec3::new(
                    self.rng.gen_range(-range..=range),
                    self.rng.gen_range(-height..=height),
                    self.rng.gen_range(-range..=range),
                ));
            }
            offsets.retain(|offset| wanted(self.world, offset));
            offsets.into_iter().min_by_key(|o| o.length_squared())
        } else {
            (-height..=height)
                .flat_map(|y| {
                    (-range..=range)
                        .flat_map(move |x| (-range..=range).map(move |z| IVec3::new(x, y, z)))
                })
                .filter(|offset| wanted(self.world, offset))
                .min_by_key(|o| o.length_squared())
        };
        found.map(|offset| origin + offset)
    }

    /// How far the mob is from the side of the block `shelf`.
    fn from_block(&self, shelf: IVec3) -> f64 {
        let low = shelf.as_dvec3();
        let feet = self.body.feet;
        across(feet, feet.clamp(low, low + 1.0))
    }

    fn shelf_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<InspectBookshelfGoal>() else {
            return false;
        };
        if !self.looks_for(Goal::InspectBookshelf) {
            return false;
        }
        let shelf = self.nearest_of(goal.search, goal.shelves).filter(|shelf| {
            self.states.staging.clear();
            self.from_block(*shelf) <= goal.radius || self.stage_errand(*shelf, false)
        });
        self.set_out(
            Goal::InspectBookshelf,
            shelf.map(|shelf| shelf.as_dvec3() + 0.5),
            WALK_TICKS,
            NO_WAY_TICKS,
        )
    }

    fn shelf_tick(&mut self) {
        let Some(goal) = self.config::<InspectBookshelfGoal>() else {
            return;
        };
        let to = self.states.walks.shelf.to;
        let shelf = to.floor().as_ivec3();
        let stands = self
            .world
            .block_at(shelf)
            .is_some_and(|state| (goal.shelves.0..=goal.shelves.1).contains(&state));
        if !stands {
            self.states.walks.shelf.until = 0;
            return;
        }
        if self.states.walks.shelf.there {
            self.look.look_at(to, LOOK_AT_PLAYER_HEAD_TURN);
        } else if self.from_block(shelf) <= goal.radius {
            self.nav.stop(self.movement);
            let ticks = self.rng.gen_range(READ_TICKS);
            self.states.walks.shelf.there = true;
            self.states.walks.shelf.until = self.tick + ticks;
        } else if self.nav.is_done() {
            // It got as near as it can.
            self.states.walks.shelf.until = 0;
        }
    }

    // ----- behavior.move_indoors and behavior.move_outdoors -----

    fn indoors_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<MoveIndoorsGoal>() else {
            return false;
        };
        if !self.looks_for(Goal::MoveIndoors) {
            return false;
        }
        let block = self.body.feet.floor().as_ivec3();
        if !open_to_sky(self.world, block)
            || (clock::is_daytime(self.world) && !rains_on(self.world, block))
        {
            return false;
        }
        let home = self
            .config::<Claims>()
            .and_then(Claims::home)
            .or_else(|| self.nearest_place());
        // Who is at home already has no roof there.
        let to = home
            .map(top_middle)
            .filter(|home| across(self.body.feet, *home) > 1.0 && self.leg_toward(*home));
        self.set_out(Goal::MoveIndoors, to, WALK_TICKS, goal.timeout_ticks)
    }

    fn outdoors_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<MoveOutdoorsGoal>() else {
            return false;
        };
        let feet = self.body.feet.floor().as_ivec3();
        if !self.looks_for(Goal::MoveOutdoors) || open_to_sky(self.world, feet) {
            return false;
        }
        let SpotSearch {
            range,
            height,
            count,
        } = goal.search;
        let mut spots = Vec::new();
        for _ in 0..count.max(1) {
            let x = feet.x + self.rng.gen_range(-range..=range);
            let z = feet.z + self.rng.gen_range(-range..=range);
            // The top of a roof is under the open sky too, but no path leads up.
            let top = rain_height(self.world, x, z).filter(|y| (y - feet.y).abs() <= height);
            spots.extend(top.map(|y| top_middle(IVec3::new(x, y, z))));
        }
        let mut to = None;
        for spot in spots.into_iter().take(WAYS_OUT) {
            if self.path_toward(spot) {
                to = Some(spot);
                break;
            }
        }
        self.set_out(Goal::MoveOutdoors, to, WALK_TICKS, goal.timeout_ticks)
    }

    // ----- behavior.move_through_village -----

    fn through_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<MoveThroughVillageGoal>() else {
            return false;
        };
        if !self.looks_for(Goal::MoveThroughVillage)
            || (goal.only_at_night && clock::is_daytime(self.world))
        {
            return false;
        }
        let feet = self.body.feet;
        let village = self.world.get_resource::<Villages>().and_then(|villages| {
            let id = villages.at(feet.floor().as_ivec3())?;
            villages.get(id)
        });
        let Some(village) = village else {
            self.states.walks.seen.clear();
            return false;
        };
        let seen = &self.states.walks.seen;
        let fresh: Vec<IVec3> = village
            .places()
            .iter()
            .filter(|place| !seen.contains(place))
            .copied()
            .collect();
        if fresh.is_empty() {
            // It was everywhere: it starts over.
            self.states.walks.seen.clear();
            return false;
        }
        let place = fresh[self.rng.gen_range(0..fresh.len())];
        let to = Some(top_middle(place)).filter(|to| self.leg_toward(*to));
        self.set_out(Goal::MoveThroughVillage, to, WALK_TICKS, NO_WAY_TICKS)
    }

    // ----- behavior.stroll_towards_village -----

    fn towards_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<StrollTowardsVillageGoal>() else {
            return false;
        };
        if self.tick < self.states.walks.towards.ready_at || self.rng.r#gen::<f32>() >= goal.chance
        {
            return false;
        }
        let feet = self.body.feet;
        let middle = self
            .world
            .get_resource::<Villages>()
            .and_then(|villages| villages.closest(feet.floor().as_ivec3(), Some(goal.range)))
            .map(|village| top_middle(village.bounds().centre()));
        let Some(middle) = middle.filter(|middle| across(feet, *middle) > goal.radius) else {
            return false;
        };
        let to = Some(middle).filter(|to| self.leg_toward(*to));
        self.set_out(
            Goal::StrollTowardsVillage,
            to,
            WALK_TICKS,
            goal.cooldown_ticks,
        )
    }

    // ----- behavior.play -----

    /// The nearest child to play with.
    fn nearest_friend(&self, goal: &PlayGoal) -> Option<Entity> {
        let feet = self.body.feet;
        self.nearby
            .mobs_in(Aabb::new(feet - goal.area, feet + goal.area))
            .filter(|other| other.entity != self.entity && !other.dead)
            .filter(|other| {
                let facts = MobFacts {
                    world: self.world,
                    entity: self.entity,
                    other: Some(other.entity),
                };
                goal.friends
                    .iter()
                    .any(|entry| entry.filter.evaluate(&facts))
            })
            .min_by(|a, b| {
                a.feet
                    .distance_squared(feet)
                    .total_cmp(&b.feet.distance_squared(feet))
            })
            .map(|other| other.entity)
    }

    fn play_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<PlayGoal>() else {
            return false;
        };
        if self.rng.r#gen::<f32>() >= goal.chance {
            return false;
        }
        let friend = self.nearest_friend(goal);
        self.states.staging.clear();
        let (xz, y) = goal.run;
        if friend.is_none() && self.prepare_random_path(xz, y, None).is_none() {
            return false;
        }
        self.set_out(Goal::Play, Some(self.body.feet), goal.ticks, 0);
        self.states.walks.friend = friend;
        true
    }

    fn play_tick(&mut self) {
        let Some(goal) = self.config::<PlayGoal>() else {
            return;
        };
        let speed = goal.base.speed_multiplier;
        let friend = self
            .states
            .walks
            .friend
            .and_then(|friend| MobView::of(self.world, friend, self.tick))
            .filter(|friend| !friend.dead);
        let Some(friend) = friend else {
            self.states.walks.friend = None;
            let (xz, y) = goal.run;
            if self.nav.is_done()
                && self.tick >= self.states.walks.play.next
                && self.prepare_random_path(xz, y, None).is_some()
            {
                self.follow_staged(speed);
            }
            if self.nav.is_done() {
                self.states.walks.play.next = self.tick + CHASE_TICKS;
            }
            return;
        };
        if friend.feet.distance(self.body.feet) > goal.follow
            && self.tick >= self.states.walks.play.next
        {
            self.states.walks.play.next = self.tick + CHASE_TICKS;
            self.repath_toward(friend.feet, speed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outskirts_are_outside_the_village_or_just_within_its_border() {
        let bounds = Bounds {
            min: IVec3::new(-32, 60, -32),
            max: IVec3::new(32, 84, 32),
        };
        let margin = DVec3::new(5.0, 0.0, 5.0);
        let at = |x: f64, z: f64| is_outskirts(bounds, margin, DVec3::new(x, 70.0, z));
        assert!(at(-36.0, 0.0) && at(0.0, 40.0));
        assert!(at(-28.0, 0.0) && at(0.0, 28.5));
        assert!(!at(0.0, 0.0) && !at(-26.0, 27.0));
    }
}
