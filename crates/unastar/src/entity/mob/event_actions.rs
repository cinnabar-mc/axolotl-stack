//! The actions of a mob's events besides group changes, properties and
//! triggers: `play_sound`, `emit_particle`, `reset_target`,
//! `execute_event_on_home_block`, `set_home_position`, `stop_movement` and
//! `emit_vibration`. Each is compiled with
//! its archetype, so a definition with an action the runtime cannot do does
//! not spawn.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;
use unastar_rules::event::EventAction;

use super::ai::drop_target;
use super::components::Home;
use super::constants::{CREAKING_CRUMBLE_PARTICLE, PROJECTILE_PARTICLE_LEVEL_EVENT};
use super::net::sound::{body_centre, level_event, play_level_sound};
use crate::entity::components::{Position, Velocity};
use crate::server::game::creaking_heart::{self, HeartEvent};
use crate::server::game::vibration::{GameEvent, by_actor};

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
    #[error("vibration {0:?} is not implemented")]
    Vibration(String),
    #[error("particle {0:?} is not implemented")]
    Particle(String),
    #[error("home block event {0:?} is not implemented")]
    HomeEvent(String),
}

/// One compiled action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MobAction {
    /// Something sensors, wardens and allays may hear.
    Vibration(GameEvent),
    /// A level sound at the middle of the mob.
    Sound(Arc<str>),
    /// A particle, by its number, at the middle of the mob.
    Particle(i32),
    ResetTarget,
    HomeBlock(HeartEvent),
    /// Its `minecraft:home` is where it is now.
    SetHome,
    /// It stands still from now on: its motion is gone on the published axes.
    Stop {
        level: bool,
        upright: bool,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VibrationBody {
    vibration: String,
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

/// The published fields: both axes stop unless one is kept.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StopBody {
    #[serde(default = "stops")]
    stop_horizontal_movement: bool,
    #[serde(default = "stops")]
    stop_vertical_movement: bool,
}

fn stops() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyBody {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HomeBody {
    event: String,
}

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
            EventAction::EmitVibration => {
                let VibrationBody { vibration } = body(action, value)?;
                let known = GameEvent::from_name(&vibration);
                Self::Vibration(known.ok_or(ActionError::Vibration(vibration))?)
            }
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
            EventAction::SetHomePosition => {
                body::<EmptyBody>(action, value)?;
                Self::SetHome
            }
            EventAction::StopMovement => {
                let stop: StopBody = body(action, value)?;
                Self::Stop {
                    level: stop.stop_horizontal_movement,
                    upright: stop.stop_vertical_movement,
                }
            }
            _ => return Err(ActionError::Unsupported(action.key())),
        })
    }

    /// Do it to `mob`.
    pub(super) fn run(&self, world: &mut World, mob: Entity) {
        match self {
            Self::Vibration(event) => by_actor(world, mob, *event),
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
            Self::SetHome => {
                let feet = world.get::<Position>(mob).map(|position| position.0);
                if let (Some(feet), Some(mut home)) = (feet, world.get_mut::<Home>(mob)) {
                    home.0 = feet;
                }
            }
            Self::Stop { level, upright } => {
                if let Some(mut velocity) = world.get_mut::<Velocity>(mob) {
                    let (across, up) = (velocity.0.with_y(0.0), velocity.0.with_x(0.0).with_z(0.0));
                    velocity.0 = if *level { DVec3::ZERO } else { across };
                    if !*upright {
                        velocity.0 += up;
                    }
                }
            }
        }
    }
}
