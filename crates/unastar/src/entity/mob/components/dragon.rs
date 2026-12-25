//! The ender dragon's goals (run by `entity::dragon`). The definition gives
//! them priorities; everything else is the published defaults of their forms:
//! speeds, distances, times and counts.
//!
//! `flight_speed`, the speed "while this behavior is not active", is not read:
//! what else the dragon does has a speed of its own.

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, FloatRange};

use super::common::{insert, insert_infallible};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// The largest values these goals work with; the published ones stay below.
const MAX_DISTANCE: f32 = 512.0;
const MAX_SPEED: f32 = 16.0;
const MAX_SECONDS: f32 = 3600.0;
const MAX_CLOUD: f32 = 16.0;

/// Why a dragon goal cannot be compiled.
#[derive(Debug, Error)]
pub enum DragonError {
    #[error("{field} {value} is outside 0..={max}")]
    Range {
        field: &'static str,
        value: f32,
        max: f32,
    },
    #[error("smoke_color {0:?} is not #RRGGBB")]
    Colour(String),
}

impl ComponentError for DragonError {}

/// `minecraft:behavior.dragonholdingpattern`: fly rounds.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragonHoldingPattern;

/// `minecraft:behavior.dragonlanding`: come down to perch.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragonLanding;

/// `minecraft:behavior.dragontakeoff`: leave the perch.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragonTakeoff;

/// `minecraft:behavior.dragonscanning`: look for players from the perch.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragonScanning;

/// `minecraft:behavior.dragondeath`: die with a show.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragonDeath;

/// `minecraft:behavior.dragonchargeplayer`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct DragonCharge {
    pub speed: f64,
    pub turn: f64,
    /// Distances from the point it charges at.
    pub zone: (f64, f64),
    /// It gives up this many ticks after it left the zone.
    pub give_up: u32,
}

/// `minecraft:behavior.dragonstrafeplayer`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct DragonStrafe {
    pub speed: f64,
    pub turn: f64,
    pub zone: (f64, f64),
    /// It shoots at a target this near...
    pub range: f64,
    /// ... that it has seen for this many ticks...
    pub seen: u32,
    /// ... and that is within this many degrees of its heading.
    pub view: f64,
    /// The chance that it turns around for a new round.
    pub switch: f64,
}

/// `minecraft:behavior.dragonflaming`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct DragonFlaming {
    pub roar: u32,
    /// Ticks from the roar's end to the cloud, the last of the roar included.
    pub flame: u32,
    /// Ticks from the roar's end until it looks around again, or leaves.
    pub cycle: u32,
    /// Breaths before it takes off.
    pub count: u32,
    pub cloud_radius: f32,
    pub cloud_ticks: u32,
    /// RGB, without the alpha other clouds' colours have, as BDS 1.26.51 sends it.
    pub cloud_colour: i32,
}

fn bounded(field: &'static str, value: f32, max: f32) -> Result<f32, DragonError> {
    if (0.0..=max).contains(&value) {
        Ok(value)
    } else {
        Err(DragonError::Range { field, value, max })
    }
}

fn ticks(field: &'static str, seconds: f32) -> Result<u32, DragonError> {
    Ok((bounded(field, seconds, MAX_SECONDS)? * TICKS_PER_SECOND).round() as u32)
}

fn zone(range: FloatRange) -> Result<(f64, f64), DragonError> {
    let min = f64::from(bounded("target_zone", range.min, MAX_DISTANCE)?);
    let max = f64::from(bounded("target_zone", range.max, MAX_DISTANCE)?);
    Ok((min, max.max(min)))
}

/// `#RRGGBB` as a number.
fn colour(text: &str) -> Result<i32, DragonError> {
    let digits = text.strip_prefix('#').filter(|digits| digits.len() == 6);
    digits
        .and_then(|digits| u32::from_str_radix(digits, 16).ok())
        .map(|rgb| rgb as i32)
        .ok_or_else(|| DragonError::Colour(text.to_owned()))
}

fn compile_charge(b: body::BehaviorDragonchargeplayer) -> Result<DragonCharge, DragonError> {
    Ok(DragonCharge {
        speed: f64::from(bounded("active_speed", b.active_speed, MAX_SPEED)?),
        turn: f64::from(bounded("turn_speed", b.turn_speed, MAX_SPEED)?),
        zone: zone(b.target_zone)?,
        give_up: ticks(
            "continue_charge_threshold_time",
            b.continue_charge_threshold_time,
        )?,
    })
}

fn compile_strafe(b: body::BehaviorDragonstrafeplayer) -> Result<DragonStrafe, DragonError> {
    Ok(DragonStrafe {
        speed: f64::from(bounded("active_speed", b.active_speed, MAX_SPEED)?),
        turn: f64::from(bounded("turn_speed", b.turn_speed, MAX_SPEED)?),
        zone: zone(b.target_zone)?,
        range: f64::from(bounded("fireball_range", b.fireball_range, MAX_DISTANCE)?),
        seen: ticks(
            "target_in_range_and_in_view_time",
            b.target_in_range_and_in_view_time,
        )?,
        view: f64::from(bounded("view_angle", b.view_angle, 180.0)?),
        switch: f64::from(bounded(
            "switch_direction_probability",
            b.switch_direction_probability,
            1.0,
        )?),
    })
}

fn compile_flaming(b: body::BehaviorDragonflaming) -> Result<DragonFlaming, DragonError> {
    Ok(DragonFlaming {
        roar: ticks("roar_time", b.roar_time)?,
        flame: ticks("flame_time", b.flame_time)?,
        cycle: ticks("cooldown_time", b.cooldown_time)?,
        count: u32::try_from(b.ground_flame_count).unwrap_or(0),
        cloud_radius: bounded("smoke_radius", b.smoke_radius, MAX_CLOUD)?,
        cloud_ticks: ticks("smoke_time", b.smoke_time)?,
        cloud_colour: colour(&b.smoke_color)?,
    })
}

/// Register the dragon's goal kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |_: body::BehaviorDragonholdingpattern| {
        DragonHoldingPattern
    })?;
    insert_infallible(builder, |_: body::BehaviorDragonlanding| DragonLanding)?;
    insert_infallible(builder, |_: body::BehaviorDragontakeoff| DragonTakeoff)?;
    insert_infallible(builder, |_: body::BehaviorDragonscanning| DragonScanning)?;
    insert_infallible(builder, |_: body::BehaviorDragondeath| DragonDeath)?;
    insert(builder, compile_charge)?;
    insert(builder, compile_strafe)?;
    insert(builder, compile_flaming)
}
