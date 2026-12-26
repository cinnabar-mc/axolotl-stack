//! The goals of the fox (`super::{fox, pounce}`), the panda
//! (`super::panda`) and the sniffer (`super::dig`) as the goal selector calls
//! them, and the work on the world they leave for the end of the AI tick.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;

use super::goals::{Goal, GoalContext};
use super::pickup::take_from_ground;
use crate::entity::EntityRandom;
use crate::entity::components::{OnGround, Position, Velocity};
use crate::entity::goal_selector::GoalSpec;
use crate::entity::mob::components::JumpConfig;
use crate::entity::mob::constants::{DEFAULT_JUMP_POWER, EAT_SOUND};
use crate::entity::mob::gear::{GearSlot, MobEquipment, mainhand};
use crate::entity::mob::interaction::interact::{feed_event, roll_interaction_loot};
use crate::entity::mob::life::teleport::teleport_to;
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::state::{Dead, Persistent};
use crate::entity::spawn_item_drop;
use crate::server::game::item_use::food::take_effect;
use crate::server::game::world_stack;

/// What a land animal's goal changes besides the animal.
#[derive(Debug, Clone, PartialEq)]
pub enum LandWork {
    /// It chews what it holds: sound and crumbs.
    Chew,
    /// The crumbs of a chew alone: BDS 1.26.71 sends no sound for a panda's.
    Bite,
    /// How long it has been eating (`EATING_COUNTER`).
    Bites(i32),
    /// It begins to sit, to lie, or to get up.
    Pose { sits: bool, lies: bool },
    /// It has eaten one of what it holds.
    EatHeld,
    /// It takes one of an item actor into its empty hand.
    TakeSnack(Entity),
    /// Mobs that jump at a sneeze.
    Startle(Vec<Entity>),
    /// A loot table rolled for it, its items dropped at a place.
    Drop { table: Arc<str>, at: DVec3 },
}

pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    super::fox::goal_specs(entity, out);
    super::panda::goal_specs(entity, out);
    super::dig::goal_specs(entity, out);
}

/// Whether the goal is one of the panda's.
fn pandas(goal: Goal) -> bool {
    matches!(
        goal,
        Goal::LayDown
            | Goal::RandomSitting
            | Goal::Snacking
            | Goal::Scared
            | Goal::Sneeze
            | Goal::Roll
    )
}

impl GoalContext<'_> {
    pub(super) fn land_can_start(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::SearchAndDig => self.search_dig_can_start(),
            goal if pandas(goal) => self.panda_can_start(goal),
            goal => self.fox_can_start(goal),
        }
    }

    pub(super) fn land_can_continue(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::SearchAndDig => self.search_dig_can_continue(),
            goal if pandas(goal) => self.panda_can_continue(goal),
            goal => self.fox_can_continue(goal),
        }
    }

    pub(super) fn land_start(&mut self, goal: Goal) {
        match goal {
            Goal::SearchAndDig => self.search_dig_start(),
            goal if pandas(goal) => self.panda_start(goal),
            goal => self.fox_start(goal),
        }
    }

    pub(super) fn land_stop(&mut self, goal: Goal) {
        match goal {
            Goal::SearchAndDig => self.search_dig_stop(),
            goal if pandas(goal) => self.panda_stop(goal),
            goal => self.fox_stop(goal),
        }
    }

    pub(super) fn land_tick(&mut self, goal: Goal) {
        match goal {
            Goal::SearchAndDig => self.search_dig_tick(),
            goal if pandas(goal) => self.panda_tick(goal),
            goal => self.fox_tick(goal),
        }
    }
}

/// Do the work of `mob`'s goals. A mob that died in this tick leaves it.
pub(super) fn finish(world: &mut World, mob: Entity, work: LandWork) {
    if world.get_entity(mob).is_err() || world.get::<Dead>(mob).is_some() {
        return;
    }
    match work {
        LandWork::Chew => chew(world, mob),
        LandWork::Bite => {
            if let Some(held) = mainhand(world, mob).cloned() {
                feed_event(world, mob, &held);
            }
        }
        LandWork::Bites(ticks) => super::panda::count_bites(world, mob, ticks),
        LandWork::Pose { sits, lies } => super::panda::pose(world, mob, sits, lies),
        LandWork::EatHeld => eat_held(world, mob),
        LandWork::TakeSnack(item) => {
            if mainhand(world, mob).is_none()
                && let Some(taken) = take_from_ground(world, mob, item, 1)
            {
                hold(world, mob, taken);
            }
        }
        LandWork::Startle(mobs) => {
            for startled in mobs {
                startle(world, startled);
            }
        }
        LandWork::Drop { table, at } => {
            for stack in roll_interaction_loot(world, mob, &table) {
                spawn_item_drop(world, at, stack, None);
            }
        }
    }
}

/// Put `stack` in the empty main hand of `mob`; it is the mob's now, so it
/// drops when the mob dies and the mob stays in the world.
pub(crate) fn hold(world: &mut World, mob: Entity, stack: crate::item::ItemStack) {
    let mut equipment = world
        .entity_mut(mob)
        .take::<MobEquipment>()
        .unwrap_or_default();
    equipment.set(GearSlot::Mainhand, stack, true);
    world.entity_mut(mob).insert((equipment, Persistent));
}

fn chew(world: &mut World, mob: Entity) {
    let Some(held) = mainhand(world, mob).cloned() else {
        return;
    };
    feed_event(world, mob, &held);
    if let Some(centre) = body_centre(world, mob) {
        play_level_sound(world, Some(mob), centre, EAT_SOUND, -1);
    }
}

/// The places a chorus fruit tries before its eater stays where it is.
const CHORUS_TRIES: u32 = 16;

/// Use up one of the held food, which does to the mob what it does to a player
/// but feed it (BDS 1.26.71: a fox's golden apple, stew, spider eye and chorus
/// fruit); a bowl or a bottle stays in the hand.
fn eat_held(world: &mut World, mob: Entity) {
    let Some(held) = mainhand(world, mob).cloned() else {
        return;
    };
    if let Some(entry) = held.item()
        && let Some(food) = entry.components().food.as_ref()
    {
        take_effect(world, mob, food, &held, |world, range| {
            for _ in 0..CHORUS_TRIES {
                let Some(feet) = world.get::<Position>(mob).map(|at| at.0) else {
                    return;
                };
                let rng = &mut world.resource_mut::<EntityRandom>().0;
                let by = DVec3::from_array(range.map(|reach| {
                    let reach = f64::from(reach.max(0.0));
                    (rng.r#gen::<f64>() * 2.0 - 1.0) * reach
                }));
                if teleport_to(world, mob, feet + by) {
                    return;
                }
            }
        });
    }
    let left = held.grow(-1);
    let empty = held
        .item()
        .and_then(|item| item.components().food.as_ref()?.using_converts_to.clone())
        .and_then(|name| {
            // The food documents leave the namespace out.
            let name = if name.contains(':') {
                name
            } else {
                format!("minecraft:{name}")
            };
            world_stack(world, &name, 1)
        });
    if let Some(mut equipment) = world.get_mut::<MobEquipment>(mob) {
        let picked_up = equipment.item(GearSlot::Mainhand).picked_up;
        // One at a time: a stack is only left when a definition allows one.
        let next = if left.is_empty() {
            empty.unwrap_or(left)
        } else {
            left
        };
        equipment.set(GearSlot::Mainhand, next, picked_up);
    }
}

/// A sneeze makes `mob` jump.
fn startle(world: &mut World, mob: Entity) {
    let power = world
        .get::<JumpConfig>(mob)
        .map_or(DEFAULT_JUMP_POWER, |jump| jump.jump_power);
    if world.get::<OnGround>(mob).is_some_and(|ground| ground.0)
        && let Some(mut velocity) = world.get_mut::<Velocity>(mob)
    {
        velocity.0.y = f64::from(power);
    }
}
