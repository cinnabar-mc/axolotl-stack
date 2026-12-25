//! What a mob does with the items it carries for somebody (run by
//! `mob::ai::deliver`): `minecraft:behavior.go_and_give_items_to_owner`,
//! `minecraft:behavior.go_and_give_items_to_noteblock` and
//! `minecraft:behavior.stay_near_noteblock`; and `minecraft:vibration_listener`,
//! which lets it hear the note block (`mob::life::hearing`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body::{self, ActorDefinitionTrigger, EventTrigger};

use super::common::{SelfEvent, SelfEventError, insert, insert_infallible, self_event};
use super::hostile::controls;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Why a delivery goal cannot be compiled.
#[derive(Debug, Error)]
pub enum DeliverError {
    #[error(transparent)]
    Event(#[from] SelfEventError),
}

impl ComponentError for DeliverError {}

/// How a mob brings what it carries.
#[derive(Debug, Clone, PartialEq)]
pub struct Delivery {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// It throws from closer than this.
    pub reach: f64,
    /// The speed of a thrown item on each axis.
    pub force: DVec3,
    /// Fired with every item.
    pub on_throw: Arc<[SelfEvent]>,
    pub sound: Option<&'static str>,
}

/// `minecraft:behavior.go_and_give_items_to_owner`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct GiveToOwnerGoal(pub Delivery);

/// `minecraft:behavior.go_and_give_items_to_noteblock`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct GiveToNoteBlockGoal {
    pub delivery: Delivery,
    /// Ticks after it heard the note block.
    pub listen_ticks: u64,
}

/// `minecraft:behavior.stay_near_noteblock`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct StayNearNoteBlockGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// The goal starts this far from the block and ends within
    /// `stop_distance`.
    pub start_distance: f64,
    pub stop_distance: f64,
    pub listen_ticks: u64,
}

/// `minecraft:vibration_listener`: the mob hears what happens around it
/// (`mob::life::hearing` says what of it).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct VibrationListener;

/// Seconds a pack authors, as ticks.
fn listen_ticks(seconds: i32) -> u64 {
    u64::from(seconds.max(0).unsigned_abs()) * TICKS_PER_SECOND as u64
}

fn events(triggers: &[ActorDefinitionTrigger]) -> Result<Arc<[SelfEvent]>, SelfEventError> {
    triggers
        .iter()
        .map(|trigger| self_event(&EventTrigger::Trigger(trigger.clone())))
        .collect()
}

/// `throw_force` across, times `vertical_throw_mul` up.
fn force(throw_force: f32, vertical: f32) -> DVec3 {
    let across = f64::from(throw_force);
    DVec3::new(across, across * f64::from(vertical), across)
}

/// Register the kinds of this file.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    let default = GoalControls::MOVE | GoalControls::LOOK;
    insert(
        builder,
        move |b: body::BehaviorGoAndGiveItemsToOwner| -> Result<_, DeliverError> {
            Ok(GiveToOwnerGoal(Delivery {
                priority: b.priority,
                controls: controls(&b.control_flags, default),
                speed_multiplier: b.run_speed,
                reach: f64::from(b.reach_mob_distance),
                force: force(b.throw_force, b.vertical_throw_mul),
                on_throw: events(&b.on_item_throw)?,
                sound: b.throw_sound.sound_name(),
            }))
        },
    )?;
    insert(
        builder,
        move |b: body::BehaviorGoAndGiveItemsToNoteblock| -> Result<_, DeliverError> {
            Ok(GiveToNoteBlockGoal {
                delivery: Delivery {
                    priority: b.priority,
                    controls: controls(&b.control_flags, default),
                    speed_multiplier: b.run_speed,
                    reach: f64::from(b.reach_block_distance),
                    force: force(b.throw_force, b.vertical_throw_mul),
                    on_throw: events(&b.on_item_throw)?,
                    sound: b.throw_sound.sound_name(),
                },
                listen_ticks: listen_ticks(b.listen_time),
            })
        },
    )?;
    insert_infallible(builder, |b: body::BehaviorStayNearNoteblock| {
        StayNearNoteBlockGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            speed_multiplier: b.speed,
            start_distance: f64::from(b.start_distance),
            stop_distance: f64::from(b.stop_distance),
            listen_ticks: listen_ticks(b.listen_time),
        }
    })?;
    insert_infallible(builder, |_: body::VibrationListener| VibrationListener)
}
