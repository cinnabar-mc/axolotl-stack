//! Bringing carried items to somebody: the goals
//! `behavior.go_and_give_items_to_owner`,
//! `behavior.go_and_give_items_to_noteblock` and
//! `behavior.stay_near_noteblock`.
//!
//! A mob with something in its inventory flies or walks to the eyes of its
//! owner, or to the block above the note block it last heard
//! (`mob::life::hearing`), and throws one item a tick from closer than
//! `reach`, until it carries nothing. Every item leaves the inventory in the
//! moment it becomes an actor of its own ([`throw_item`]).
//!
//! The reach, the force and its vertical share are the definition's. BDS
//! 1.26.71 (`docs/research/flyers-bds-1.26.71.md`): how far the owner is does not
//! matter; the reach is measured from the mob's feet to the owner's eyes or to
//! the middle of the note block; an item starts at [`HAND`] of the mob's height
//! and flies at a point [`AIM_LIFT`] over the eyes, or in the middle of the
//! block above the note block.

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::goals::{Goal, GoalContext};
use crate::entity::components::{PhysicsBody, Position, Velocity};
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::deliver::{
    Delivery, GiveToNoteBlockGoal, GiveToOwnerGoal, StayNearNoteBlockGoal,
};
use crate::entity::mob::constants::{PET_HEAD_TURN, PET_REPATH_TICKS};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::life::hearing::liked_note_block;
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::spawn_item_drop;

/// It throws at a point this far above the eyes of its owner.
const AIM_LIFT: f64 = 1.0;
/// The share of its height it throws from.
const HAND: f64 = 0.9;
/// From the middle of a note block to that of the block above it.
const ABOVE_NOTE_BLOCK: f64 = 1.0;

/// Who gets the items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recipient {
    Owner,
    NoteBlock,
}

/// One item to throw this tick, and where.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Throw {
    pub to: Recipient,
    pub aim: DVec3,
}

/// Runtime state of the goals: ticks until the way is searched again.
#[derive(Debug, Default)]
pub struct DeliverState {
    repath: u32,
}

/// The delivery `mob` makes to `to`, if its definition has it.
fn delivery(mob: EntityRef<'_>, to: Recipient) -> Option<&Delivery> {
    match to {
        Recipient::Owner => mob.get::<GiveToOwnerGoal>().map(|goal| &goal.0),
        Recipient::NoteBlock => mob.get::<GiveToNoteBlockGoal>().map(|goal| &goal.delivery),
    }
}

/// The specs of these goals `entity` carries.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let give = |to| delivery(entity, to).map(|goal| (goal.priority, goal.controls));
    let goals = [
        (Goal::GiveToOwner, give(Recipient::Owner)),
        (Goal::GiveToNoteBlock, give(Recipient::NoteBlock)),
        (
            Goal::StayNearNoteBlock,
            entity
                .get::<StayNearNoteBlockGoal>()
                .map(|goal| (goal.priority, goal.controls)),
        ),
    ];
    out.extend(goals.into_iter().filter_map(|(goal, authored)| {
        let (priority, controls) = authored?;
        Some(GoalSpec {
            id: goal.id(),
            kind: GoalKind::Normal,
            priority,
            controls,
        })
    }));
}

impl GoalContext<'_> {
    /// The middle of the block above the note block the mob likes.
    fn note_block_place(&self) -> Option<DVec3> {
        liked_note_block(self.world, self.entity)
            .map(|block| block.as_dvec3() + DVec3::new(0.5, 1.5, 0.5))
    }

    fn recipient_place(&self, to: Recipient) -> Option<DVec3> {
        match to {
            Recipient::Owner => self.owner().map(|(_, eye)| eye),
            Recipient::NoteBlock => self.note_block_place(),
        }
    }

    /// Whether the mob is close enough to throw something to `to` at `place`.
    fn in_reach(&self, to: Recipient, place: DVec3, reach: f64) -> bool {
        let from = match to {
            Recipient::Owner => place,
            Recipient::NoteBlock => place - DVec3::Y * ABOVE_NOTE_BLOCK,
        };
        self.body.feet.distance(from) < reach
    }

    /// Whether the mob has something for `to` and may go there; one that is
    /// held back gives only what it can throw from where it is.
    pub(super) fn give_can_run(&self, to: Recipient) -> bool {
        let carries = self
            .config::<MobInventory>()
            .is_some_and(|inventory| inventory.items().next().is_some());
        let (true, Some(goal)) = (carries, delivery(self.world.entity(self.entity), to)) else {
            return false;
        };
        self.recipient_place(to)
            .is_some_and(|place| !self.held_back() || self.in_reach(to, place, goal.reach))
    }

    /// The way to a recipient or a note block is searched at once.
    pub(super) fn deliver_start(&mut self) {
        self.states.deliver.repath = 0;
    }

    fn approach(&mut self, place: DVec3, speed_multiplier: f32) {
        if self.states.deliver.repath > 0 {
            self.states.deliver.repath -= 1;
            return;
        }
        self.states.deliver.repath = PET_REPATH_TICKS;
        self.repath_toward(place, speed_multiplier);
    }

    pub(super) fn give_tick(&mut self, to: Recipient) {
        let Some(place) = self.recipient_place(to) else {
            return;
        };
        let Some(goal) = delivery(self.world.entity(self.entity), to) else {
            return;
        };
        self.look.look_at(place, PET_HEAD_TURN);
        if self.in_reach(to, place, goal.reach) {
            // It flies on meanwhile.
            self.effects.throw = Some(Throw {
                to,
                aim: aim_at(to, place),
            });
        } else {
            self.approach(place, goal.speed_multiplier);
        }
    }

    pub(super) fn stay_near_can_start(&self) -> bool {
        let Some(goal) = self.config::<StayNearNoteBlockGoal>() else {
            return false;
        };
        !self.held_back()
            && self
                .note_block_place()
                .is_some_and(|place| place.distance(self.body.feet) > goal.start_distance)
    }

    pub(super) fn stay_near_can_continue(&self) -> bool {
        let Some(goal) = self.config::<StayNearNoteBlockGoal>() else {
            return false;
        };
        !self.held_back()
            && self
                .note_block_place()
                .is_some_and(|place| place.distance(self.body.feet) > goal.stop_distance)
    }

    pub(super) fn stay_near_tick(&mut self) {
        if let (Some(goal), Some(place)) = (
            self.config::<StayNearNoteBlockGoal>(),
            self.note_block_place(),
        ) {
            self.approach(place, goal.speed_multiplier);
        }
    }
}

/// Where an item that a mob with its feet at `feet` throws at `aim` starts, and
/// how it moves.
fn launch(feet: DVec3, height: f64, aim: DVec3, force: DVec3) -> (DVec3, DVec3) {
    let hand = feet + DVec3::Y * height * HAND;
    (hand, (aim - feet).normalize_or_zero() * force)
}

/// The point a mob throws at for a recipient at `place`.
fn aim_at(to: Recipient, place: DVec3) -> DVec3 {
    match to {
        Recipient::Owner => place + DVec3::Y * AIM_LIFT,
        Recipient::NoteBlock => place,
    }
}

/// `mob` throws one of the items it carries. One that has none left, because
/// it died or was emptied earlier in the tick, throws nothing.
pub(super) fn throw_item(world: &mut World, mob: Entity, throw: Throw) {
    let Ok(entity) = world.get_entity(mob) else {
        return;
    };
    let (Some(goal), Some(feet), Some(height)) = (
        delivery(entity, throw.to).cloned(),
        entity.get::<Position>().map(|position| position.0),
        entity.get::<PhysicsBody>().map(|body| body.height),
    ) else {
        return;
    };
    let Some(item) = world
        .get_mut::<MobInventory>(mob)
        .and_then(|mut inventory| inventory.take_one())
    else {
        return;
    };
    let (hand, motion) = launch(feet, height, throw.aim, goal.force);
    if let Some(item) = spawn_item_drop(world, hand, item, None)
        && let Some(mut velocity) = world.get_mut::<Velocity>(item)
    {
        velocity.0 = motion;
    }
    if let Some(sound) = goal.sound
        && let Some(centre) = body_centre(world, mob)
    {
        play_level_sound(world, Some(mob), centre, sound, -1);
    }
    for event in goal.on_throw.iter() {
        fire_named(world, mob, event, None, "give_items");
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;
    use crate::entity::item_drop::PLAYER_EYE_HEIGHT;

    #[derive(Deserialize)]
    struct Table {
        throws: Vec<Thrown>,
    }

    /// An item in the tick it came: an allay with its feet at `feet` threw it to
    /// the player whose feet are `at`, or to the note block there.
    #[derive(Deserialize)]
    struct Thrown {
        to: String,
        at: [f64; 3],
        feet: [f64; 3],
        from: [f64; 3],
        velocity: [f64; 3],
    }

    /// Two dozen throws of allays on BDS 1.26.71, each to a ten thousandth.
    #[test]
    fn allays_throw_as_on_bds() {
        let table: Table =
            serde_json::from_str(include_str!("../testdata/bds-1.26.71-flyers.json"))
                .expect("the flyers of BDS");
        assert!(table.throws.len() >= 20);
        for thrown in table.throws {
            let [at, feet, start, motion] =
                [thrown.at, thrown.feet, thrown.from, thrown.velocity].map(DVec3::from_array);
            let (to, place) = match thrown.to.as_str() {
                "owner" => (Recipient::Owner, at + DVec3::Y * PLAYER_EYE_HEIGHT),
                _ => (Recipient::NoteBlock, at + DVec3::new(0.5, 1.5, 0.5)),
            };
            let force = DVec3::new(0.2, 0.3, 0.2);
            let (from, velocity) = launch(feet, 0.6, aim_at(to, place), force);
            assert!(from.distance(start) < 2.0e-4, "{from}");
            let off = velocity.distance(motion);
            assert!(off < 3.0e-4, "{velocity}, on BDS {motion}");
        }
    }
}
