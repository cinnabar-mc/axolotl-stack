//! The actions of a mob's events besides group changes, properties and
//! triggers: `play_sound`, `emit_particle`, `reset_target`, `drop_item`,
//! `execute_event_on_home_block`, `set_home_position` and `emit_vibration`;
//! and the events a definition fires on the block of the event
//! ([`BlockEvent`]). Each is compiled with its archetype, so a definition with
//! an action the runtime cannot do does not spawn.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::IVec3;
use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;
use unastar_data::actor_components::body::EquipmentSlot;
use unastar_rules::event::EventAction;

use super::ai::drop_target;
use super::components::Home;
use super::constants::{CREAKING_CRUMBLE_PARTICLE, PROJECTILE_PARTICLE_LEVEL_EVENT};
use super::gear::{GearSlot, drop_slot};
use super::net::sound::{body_centre, level_event, play_level_sound};
use crate::entity::components::Position;
use crate::server::game::creaking_heart::{self, HeartEvent};
use crate::server::game::golem_statue;

/// Why an event action cannot be compiled.
#[derive(Debug, Error)]
pub enum ActionError {
    #[error("event action {0} is not implemented")]
    Unsupported(&'static str),
    #[error("event action {action}: {source}")]
    Body {
        action: &'static str,
        #[source]
        source: serde_json::Error,
    },
    #[error("particle {0:?} is not implemented")]
    Particle(String),
    #[error("home block event {0:?} is not implemented")]
    HomeEvent(String),
    #[error("drop_item from the body armour slot is not implemented")]
    BodySlot,
}

/// One compiled action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MobAction {
    /// Nothing listens for vibrations (sculk sensors, wardens and allays are
    /// not implemented).
    Vibration,
    /// A level sound at the middle of the mob.
    Sound(Arc<str>),
    /// A particle, by its number, at the middle of the mob.
    Particle(i32),
    ResetTarget,
    HomeBlock(HeartEvent),
    /// What the mob holds or wears in the slot falls to the ground.
    DropItem(GearSlot),
    /// The mob's home is where it is.
    HomeHere,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SoundBody {
    sound: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ParticleBody {
    particle: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HomeBody {
    event: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SlotBody {
    slot: EquipmentSlot,
}

/// `set_home_position`; no vanilla event says more.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HomeHereBody {}

fn body<T: for<'de> Deserialize<'de>>(
    action: EventAction,
    value: &Value,
) -> Result<T, ActionError> {
    T::deserialize(value).map_err(|source| ActionError::Body {
        action: action.key(),
        source,
    })
}

impl MobAction {
    pub fn compile(action: EventAction, value: &Value) -> Result<Self, ActionError> {
        Ok(match action {
            EventAction::EmitVibration => Self::Vibration,
            EventAction::PlaySound => {
                Self::Sound(Arc::from(body::<SoundBody>(action, value)?.sound))
            }
            EventAction::EmitParticle => {
                let ParticleBody { particle } = body(action, value)?;
                match particle.as_str() {
                    "creakingcrumble" => Self::Particle(CREAKING_CRUMBLE_PARTICLE),
                    _ => return Err(ActionError::Particle(particle)),
                }
            }
            EventAction::ResetTarget => Self::ResetTarget,
            EventAction::ExecuteEventOnHomeBlock => {
                let HomeBody { event } = body(action, value)?;
                let known = HeartEvent::from_name(&event);
                Self::HomeBlock(known.ok_or(ActionError::HomeEvent(event))?)
            }
            EventAction::DropItem => {
                let SlotBody { slot } = body(action, value)?;
                Self::DropItem(GearSlot::from_body(slot).ok_or(ActionError::BodySlot)?)
            }
            EventAction::SetHomePosition => {
                let HomeHereBody {} = body(action, value)?;
                Self::HomeHere
            }
            _ => return Err(ActionError::Unsupported(action.key())),
        })
    }

    /// Do it to `mob`.
    pub(super) fn run(&self, world: &mut World, mob: Entity) {
        match self {
            Self::Vibration => {}
            Self::Sound(sound) => {
                if let Some(centre) = body_centre(world, mob) {
                    play_level_sound(world, Some(mob), centre, sound, -1);
                }
            }
            Self::Particle(particle) => {
                if let Some(centre) = body_centre(world, mob) {
                    level_event(world, centre, PROJECTILE_PARTICLE_LEVEL_EVENT, *particle);
                }
            }
            Self::ResetTarget => drop_target(world, mob),
            Self::HomeBlock(event) => creaking_heart::home_event(world, mob, *event),
            Self::HomeHere => {
                let here = world.get::<Position>(mob).map(|position| position.0);
                if let (Some(here), Some(mut home)) = (here, world.get_mut::<Home>(mob)) {
                    home.0 = here;
                }
            }
            Self::DropItem(slot) => drop_slot(world, mob, *slot, 0.0),
        }
    }
}

/// An event a definition fires on its block. They are the block's own: no
/// pack defines them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockEvent {
    /// The block takes the mob in.
    SerializeEntity,
    /// The block strikes a pose.
    RandomizePose,
}

impl BlockEvent {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "minecraft:serialize_entity" => Self::SerializeEntity,
            "minecraft:randomize_pose" => Self::RandomizePose,
            _ => return None,
        })
    }

    /// Fire it on the block of the mob's event, if there is one.
    pub(super) fn fire(self, world: &mut World, mob: Entity) {
        let Some(EventBlock(pos)) = world.get::<EventBlock>(mob).copied() else {
            return;
        };
        match self {
            Self::SerializeEntity => golem_statue::take_in(world, pos, mob),
            Self::RandomizePose => golem_statue::strike_a_pose(world, pos),
        }
    }
}

/// The block the mob's events are about while one fires: the one it just
/// placed (`mob::ai::carry`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct EventBlock(pub IVec3);
