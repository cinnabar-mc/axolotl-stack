//! `minecraft:behavior.transport_items`: a copper golem carries items from
//! copper chests to other chests.
//!
//! With an empty hand it walks to a container of its source types, with an
//! item to one of its destination types, nearest first. Beside one that it
//! sees and that nobody else looks into, it opens the lid and looks in for
//! `interaction_time`; then it takes up to `max_stack_size` of the first
//! stack, or puts in what `place_strategy` lets it. A container that gave or
//! took nothing, or that it cannot get to, is not tried again until the mob
//! has moved something or, after `max_visited_containers` of them or when none
//! is left, rested for `idle_cooldown`.
//!
//! What a visit will come to shows when it begins
//! (`minecraft:transport_items.start_take_succeed` and its like, which the
//! definition turns into the `chest_interaction` property); the items move
//! when it ends, whatever is in the container by then
//! (`server::game::containers::golem`), and
//! `minecraft:transport_items.stop_interaction` follows. A mob that is
//! interrupted, dies or unloads, or whose container is broken, closes the lid
//! and has moved nothing.
//!
//! Measured on BDS 1.26.71 (`testdata/bds-1.26.71-golems.json`): the reach, the
//! lengths of visits and rests, that a double chest is one container, that the mob
//! waits for as long as another looks in, and all the above but a mob that dies or unloads.
//!
//! **Cost.** A search reads the block actors of the chunks in reach, once a
//! container; a mob looks for one way every [`SEARCH_TICKS`], and mobs loaded
//! together take turns.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::goals::GoalContext;
use super::sensing::{Sight, first_hit};
use super::turns::next_turn;
use crate::ecs::TickCounter;
use crate::entity::mob::components::copper_golem::TransportItemsGoal;
use crate::entity::mob::components::{SelfEvent, carry::CarryBlocks};
use crate::entity::mob::constants::{GO_HOME_LEG, PICKUP_HEAD_TURN};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::gear::{GearSlot, MobEquipment, mainhand, put_in_slot};
use crate::entity::mob::state::Dead;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::registry::collision::Aabb;
use crate::server::game::containers::golem as chests;

/// Ticks between two searches for a way: a bound on the work.
const SEARCH_TICKS: u64 = 5;
/// The mob reaches a container from this far along the ground on x and on z,
/// from its feet to the container's middle: 98 visits of BDS began within
/// 1.256, on the first or second tick inside.
const TOUCH: f64 = 1.28;
/// The same for a container over its head: 1.507 to 1.51.
const TOUCH_ABOVE: f64 = 1.53;
/// Where it may stand beside a container: how far its feet are above the
/// container's bottom, best first. One two blocks up is out of its reach.
const STANDS: [i32; 3] = [0, -1, 1];
/// In a pit that is too deep for that it stands on the container.
const LID_HEIGHT: f64 = 0.95;
const SIDES: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
/// A path ends so near its last place that a container on the mob's level is not in
/// reach yet: from this close on it walks straight there, for at most
/// [`CLOSING_TICKS`].
const CLOSING: f64 = 1.0;
const CLOSING_TICKS: u32 = 60;
/// Into a pit it steps from its rim: from this far, at most so deep (a golem of BDS
/// goes down to a chest whose lid is 3.05 below it; deeper was not asked).
const CLOSING_DOWN: f64 = 1.7;
const DEEPEST: f64 = 3.5;
/// How far past its place, of the way to the container's middle.
const CLOSING_PAST: f64 = 0.2;
/// A path search does not reach as far as the goal looks: a long way is walked
/// in legs, at most so many of them.
const MOST_LEGS: u32 = 8;

/// Where the goal stands.
#[derive(Debug, Default)]
pub struct TransportState {
    chest: Option<IVec3>,
    /// The next place beside `chest` to look for a way to.
    stand: usize,
    /// No search before this tick; `None` until the goal first runs.
    ready: Option<u64>,
    /// Ways searched since it set out.
    legs: u32,
    /// Ticks it walked straight to its place.
    closing: u32,
}

/// The containers a mob tried in vain since it last moved something.
#[derive(Component, Debug, Clone, Default)]
#[component(storage = "SparseSet")]
pub struct TriedChests {
    blocks: Vec<IVec3>,
    /// A double chest is one.
    containers: usize,
}

/// The mob looks into the container at `chest`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct ChestVisit {
    chest: IVec3,
    lid: IVec3,
    until: u64,
}

#[cfg(test)]
impl ChestVisit {
    pub fn chest(&self) -> IVec3 {
        self.chest
    }
}

/// What the goal asks of the world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportWork {
    /// Look into the container, unless another does.
    Open(IVec3),
    /// The container is no use.
    GiveUp(IVec3),
    /// Start over with every container.
    Forget,
    /// Stop looking in.
    Leave,
}

impl GoalContext<'_> {
    /// The containers the mob goes to now: its sources with an empty hand.
    fn wanted_chests<'g>(&self, goal: &'g TransportItemsGoal) -> &'g CarryBlocks {
        if mainhand(self.world, self.entity).is_none() {
            &goal.sources
        } else {
            &goal.destinations
        }
    }

    /// Whether the container the mob looks into is still there.
    fn still_looks_into(&self, goal: &TransportItemsGoal, visit: &ChestVisit) -> bool {
        self.world
            .block_at(visit.chest)
            .is_some_and(|state| goal.sources.contains(state) || goal.destinations.contains(state))
    }

    /// Whether the block at `chest` is still a container the mob goes to.
    fn wants_chest(&self, goal: &TransportItemsGoal, chest: IVec3) -> bool {
        self.world
            .block_at(chest)
            .is_some_and(|state| self.wanted_chests(goal).contains(state))
    }

    /// A container not tried yet.
    fn next_chest(&mut self, goal: &TransportItemsGoal) -> Option<IVec3> {
        let tried = self.config::<TriedChests>();
        let blocks = self.wanted_chests(goal);
        let mut found = chests::near(self.world, self.body.feet, goal.reach, |state| {
            blocks.contains(state)
        });
        found.retain(|chest| tried.is_none_or(|tried| !tried.blocks.contains(chest)));
        if !goal.nearest {
            return (!found.is_empty()).then(|| found[self.rng.gen_range(0..found.len())]);
        }
        let away = |chest: &IVec3| {
            (chest.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)).distance_squared(self.body.feet)
        };
        found.into_iter().min_by(|a, b| {
            away(a)
                .total_cmp(&away(b))
                .then_with(|| a.to_array().cmp(&b.to_array()))
        })
    }

    /// The places beside `chest` with room for the mob and ground under it,
    /// nearest first.
    fn stands_beside(&self, chest: IVec3) -> Vec<DVec3> {
        let (width, height) = (self.body.width, self.body.height);
        let free = |feet: DVec3, height: f64| {
            !collides_with_blocks(self.world, Aabb::from_feet(feet, width, height))
        };
        let mut places: Vec<DVec3> = SIDES
            .iter()
            .filter_map(|side| {
                STANDS.iter().find_map(|up| {
                    let cell = chest + *side + IVec3::Y * *up;
                    let feet = cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
                    let stands = free(feet, height) && !free(feet - DVec3::Y * 0.1, 0.05);
                    stands.then_some(feet)
                })
            })
            .collect();
        places.sort_by(|a, b| {
            let away = |place: &DVec3| place.distance_squared(self.body.feet);
            away(a).total_cmp(&away(b))
        });
        let top = chest.as_dvec3() + DVec3::new(0.5, LID_HEIGHT, 0.5);
        if places.is_empty() && free(top + DVec3::Y * 0.01, height) {
            places.push(top);
        }
        places
    }

    fn within_reach_of(&self, chest: IVec3) -> bool {
        let to = chest.as_dvec3() + DVec3::new(0.5, 0.0, 0.5) - self.body.feet;
        let touch = if to.y > 0.5 { TOUCH_ABOVE } else { TOUCH };
        to.x.abs() <= touch && to.z.abs() <= touch && (-1.1..=1.1).contains(&to.y)
    }

    fn sees_chest(&self, chest: IVec3) -> bool {
        let centre = chest.as_dvec3() + DVec3::splat(0.5);
        first_hit(self.world, self.eye(), centre) == Sight::Block(chest)
    }

    pub(super) fn transport_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<TransportItemsGoal>() else {
            return false;
        };
        let rested = |rest: u64| next_turn(self.world, self.entity, self.tick + rest, SEARCH_TICKS);
        let (first, again) = (rested(goal.initial_cooldown), rested(goal.idle_cooldown));
        let ready = *self.states.transport.ready.get_or_insert(first);
        if self.tick < ready || !self.body.on_ground {
            return false;
        }
        self.states.transport.ready = Some(next_turn(
            self.world,
            self.entity,
            self.tick + 1,
            SEARCH_TICKS,
        ));
        let tried = self
            .config::<TriedChests>()
            .map_or(0, |tried| tried.containers);
        let known = self
            .states
            .transport
            .chest
            .filter(|chest| self.wants_chest(goal, *chest));
        let next = known.or_else(|| {
            self.states.transport.stand = 0;
            (tried < goal.most_visited)
                .then(|| self.next_chest(goal))
                .flatten()
        });
        self.states.transport.chest = next;
        let Some(chest) = next else {
            self.states.transport.ready = Some(again);
            self.effects.transport.push(TransportWork::Forget);
            return false;
        };
        if self.within_reach_of(chest) && self.sees_chest(chest) {
            self.states.staging.clear();
            return true;
        }
        let place = self
            .stands_beside(chest)
            .get(self.states.transport.stand)
            .copied();
        self.states.transport.stand += 1;
        match place {
            Some(place) if self.closes_in_on(place) => {
                self.states.staging.clear();
                true
            }
            Some(place) => self.path_a_leg(place),
            None => {
                self.give_up_on(chest);
                false
            }
        }
    }

    /// Whether `place` is the next step, on the mob's level or down from it.
    fn closes_in_on(&self, place: DVec3) -> bool {
        let way = place - self.body.feet;
        let near = if way.y < -0.6 { CLOSING_DOWN } else { CLOSING };
        way.with_y(0.0).length() <= near && (-DEEPEST..0.6).contains(&way.y)
    }

    /// Search the way to `place`, or its next leg.
    fn path_a_leg(&mut self, place: DVec3) -> bool {
        let way = place - self.body.feet;
        if way.length() <= GO_HOME_LEG {
            self.path_to(place) || (way.y < -0.6 && self.path_to_rim_of(place))
        } else {
            self.path_toward(self.body.feet + way.normalize() * GO_HOME_LEG)
        }
    }

    /// Search the way to the rim of the pit `place` is in, to step in from there.
    fn path_to_rim_of(&mut self, place: DVec3) -> bool {
        let (width, height) = (self.body.width, self.body.height);
        let free = |feet: DVec3, height: f64| {
            !collides_with_blocks(self.world, Aabb::from_feet(feet, width, height))
        };
        let floor = place.floor();
        let mut rims: Vec<DVec3> = SIDES
            .iter()
            .filter_map(|side| {
                (1..=DEEPEST.ceil() as i32)
                    .map(|up| {
                        let cell = side.as_dvec3() + DVec3::Y * f64::from(up);
                        floor + cell + DVec3::new(0.5, 0.0, 0.5)
                    })
                    .find(|feet| free(*feet, height) && !free(*feet - DVec3::Y * 0.1, 0.05))
            })
            .collect();
        let from = self.body.feet;
        rims.sort_by(|a, b| {
            a.distance_squared(from)
                .total_cmp(&b.distance_squared(from))
        });
        rims.into_iter().any(|rim| self.path_to(rim))
    }

    fn give_up_on(&mut self, chest: IVec3) {
        self.states.transport.chest = None;
        self.effects.transport.push(TransportWork::GiveUp(chest));
    }

    pub(super) fn transport_start(&mut self) {
        self.states.transport.legs = 0;
        self.states.transport.closing = 0;
        if self.states.staging.waypoints.is_empty() {
            self.nav.stop(self.movement);
        } else {
            self.follow_staged(1.0);
        }
    }

    pub(super) fn transport_can_continue(&mut self) -> bool {
        let Some(goal) = self.config::<TransportItemsGoal>() else {
            return false;
        };
        if let Some(visit) = self.config::<ChestVisit>() {
            return self.still_looks_into(goal, visit);
        }
        self.states
            .transport
            .chest
            .is_some_and(|chest| self.wants_chest(goal, chest))
    }

    pub(super) fn transport_tick(&mut self) {
        let Some(chest) = self
            .config::<ChestVisit>()
            .map(|visit| visit.chest)
            .or(self.states.transport.chest)
        else {
            return;
        };
        let centre = chest.as_dvec3() + DVec3::splat(0.5);
        if self.config::<ChestVisit>().is_some() {
            // The visit ends by itself (`tick_visits`).
            self.look.look_at(centre, PICKUP_HEAD_TURN);
            self.states.transport.chest = None;
            return;
        }
        // From aslant the other half of a double chest may hide it: it walks on.
        if self.within_reach_of(chest) && self.body.on_ground && self.sees_chest(chest) {
            self.nav.stop(self.movement);
            self.look.look_at(centre, PICKUP_HEAD_TURN);
            // It waits here for as long as somebody else looks in.
            self.effects.transport.push(TransportWork::Open(chest));
        } else if self.nav.is_done() {
            // A leg of the way ended, or somebody pushed it away.
            let place = self.stands_beside(chest).first().copied();
            if let Some(place) = place.filter(|place| self.closes_in_on(*place))
                && self.states.transport.closing < CLOSING_TICKS
            {
                self.states.transport.closing += 1;
                // It stops up to a third of a block short of where it wants to.
                let past = centre.with_y(place.y);
                self.movement
                    .set_wanted(place.lerp(past, CLOSING_PAST), 1.0, true);
                return;
            }
            self.states.transport.legs += 1;
            if self.states.transport.legs <= MOST_LEGS
                && place.is_some_and(|place| self.path_a_leg(place))
            {
                self.follow_staged(1.0);
            } else {
                self.give_up_on(chest);
            }
        }
    }

    pub(super) fn transport_stop(&mut self) {
        self.nav.stop(self.movement);
        self.states.transport.chest = None;
        self.states.transport.stand = 0;
        if self.config::<ChestVisit>().is_some() {
            self.effects.transport.push(TransportWork::Leave);
        }
    }
}

fn fire(world: &mut World, mob: Entity, event: &str) {
    let event = SelfEvent(format!("minecraft:transport_items.{event}").into());
    fire_named(world, mob, &event, None, "transport_items");
}

/// `mob` was restored: a visit it was saved in is over, so it no longer shows
/// one.
pub fn restored(world: &mut World, mob: Entity) {
    if world.get::<TransportItemsGoal>(mob).is_some() {
        fire(world, mob, "stop_interaction");
    }
}

/// Do what a transport goal asked for.
pub fn finish(world: &mut World, mob: Entity, work: TransportWork) {
    match work {
        TransportWork::Open(chest) => open(world, mob, chest),
        TransportWork::GiveUp(chest) => {
            let blocks = chests::blocks_of(world, chest);
            let mut mob = world.entity_mut(mob);
            let mut tried = mob.take::<TriedChests>().unwrap_or_default();
            tried.blocks.extend(blocks);
            tried.containers += 1;
            mob.insert(tried);
        }
        TransportWork::Forget => {
            world.entity_mut(mob).remove::<TriedChests>();
        }
        TransportWork::Leave => leave(world, mob),
    }
}

/// `mob` begins to look into the container at `chest`, unless another does.
fn open(world: &mut World, mob: Entity, chest: IVec3) {
    let Some(goal) = world.get::<TransportItemsGoal>(mob).cloned() else {
        return;
    };
    if world.get::<ChestVisit>(mob).is_some()
        || world.get::<Dead>(mob).is_some()
        || !goal.shares && chests::in_use(world, chest, mob)
    {
        return;
    }
    let Some(lid) = chests::look_in(world, chest, mob) else {
        return;
    };
    let until = world.resource::<TickCounter>().current + goal.visit;
    world
        .entity_mut(mob)
        .insert(ChestVisit { chest, lid, until });
    let event = match mainhand(world, mob).cloned() {
        None if chests::holds_any(world, chest) => "start_take_succeed",
        None => "start_take_fail",
        Some(held) if chests::takes(world, chest, &held, goal.place) => "start_place_succeed",
        Some(_) => "start_place_fail",
    };
    fire(world, mob, event);
}

/// `mob` stops looking into a container.
fn leave(world: &mut World, mob: Entity) {
    let Some(visit) = world.entity_mut(mob).take::<ChestVisit>() else {
        return;
    };
    chests::look_away(world, visit.lid, mob);
    if world.get::<Dead>(mob).is_none() {
        fire(world, mob, "stop_interaction");
    }
}

/// Move the items of a visit that ends. Whether any moved.
fn transfer(world: &mut World, mob: Entity, chest: IVec3) -> bool {
    let Some(goal) = world.get::<TransportItemsGoal>(mob).cloned() else {
        return false;
    };
    let source = mainhand(world, mob).is_none();
    let blocks = if source {
        &goal.sources
    } else {
        &goal.destinations
    };
    if !world
        .block_at(chest)
        .is_some_and(|state| blocks.contains(state))
    {
        return false;
    }
    if source {
        let Some(stack) = chests::take(world, chest, goal.most) else {
            return false;
        };
        put_in_slot(world, mob, GearSlot::Mainhand, stack);
        return true;
    }
    let Some(held) = world
        .get_mut::<MobEquipment>(mob)
        .map(|mut gear| gear.take(GearSlot::Mainhand).stack)
    else {
        return false;
    };
    let count = held.count;
    let rest = chests::put(world, chest, held, goal.place);
    let moved = rest.count < count;
    if !rest.is_empty() {
        put_in_slot(world, mob, GearSlot::Mainhand, rest);
    }
    moved
}

/// System (exclusive): end the visits that are over, and close the containers
/// of mobs that are gone.
pub fn tick_visits(
    world: &mut World,
    visits: &mut QueryState<(Entity, &ChestVisit), Without<Dead>>,
    mut over: Local<Vec<(Entity, IVec3)>>,
) {
    let now = world.resource::<TickCounter>().current;
    over.extend(
        visits
            .iter(world)
            .filter(|(_, visit)| now >= visit.until)
            .map(|(mob, visit)| (mob, visit.chest)),
    );
    for (mob, chest) in over.drain(..) {
        let work = if transfer(world, mob, chest) {
            TransportWork::Forget
        } else {
            TransportWork::GiveUp(chest)
        };
        finish(world, mob, work);
        leave(world, mob);
    }
    for (lid, mob) in chests::lookers(world) {
        let there = world
            .get::<ChestVisit>(mob)
            .is_some_and(|visit| visit.lid == lid);
        if !there || world.get::<Dead>(mob).is_some() {
            chests::look_away(world, lid, mob);
        }
    }
}
