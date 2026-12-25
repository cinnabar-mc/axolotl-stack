//! What the shore animals add to a mob's saved record (`mob::persistence`):
//!
//! | Tag | Type | Meaning |
//! |---|---|---|
//! | `HomePos` | List of Float | where a mob with `minecraft:home` is at home |
//! | `TicksRemainingUntilDryOut` | Int | ticks left on `minecraft:drying_out_timer`, 0 once dried out |
//!
//! Names and types are those the public description of Bedrock's level format
//! gives BDS's records; no turtle or axolotl record of BDS is committed to
//! compare with. The rest is in the shared tags: a pregnant turtle or frog
//! and a dried out axolotl in `definitions`, its coat in `Variant`.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::DVec3;
use zuri_nbt::{NBTTag, tag};

use super::drying::Drying;
use crate::ecs::TickCounter;
use crate::entity::mob::components::{DryingOutConfig, Home};
use crate::entity::mob::persistence::ActorDecodeError;

const HOME: &str = "HomePos";
const DRY_IN: &str = "TicksRemainingUntilDryOut";

fn now(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current)
}

/// The tags of `mob`, none for a mob with nothing of the above.
pub fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let mut out = Vec::new();
    if let Some(home) = world.get::<Home>(mob) {
        let axes = home
            .0
            .to_array()
            .map(|axis| NBTTag::Float(tag::Float(axis as f32)));
        out.push((HOME, NBTTag::List(tag::List(axes.to_vec()))));
    }
    let left = match world.get::<Drying>(mob) {
        Some(Drying::Until(tick)) => Some(tick.saturating_sub(now(world))),
        Some(Drying::DriedOut) => Some(0),
        Some(Drying::Wet) | None => None,
    };
    if let Some(left) = left {
        let left = i32::try_from(left).unwrap_or(i32::MAX);
        out.push((DRY_IN, NBTTag::Int(left.into())));
    }
    out
}

/// Give a restored `mob` what `fields` says, when its definition has the
/// component for it.
pub fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), ActorDecodeError> {
    let home = home(fields)?;
    let dry_in = match fields.get(DRY_IN) {
        None => None,
        Some(NBTTag::Int(ticks)) => Some(ticks.0),
        Some(_) => {
            return Err(ActorDecodeError::WrongType {
                name: DRY_IN,
                kind: "an Int",
            });
        }
    };
    if let (Some(home), Some(mut place)) = (home, world.get_mut::<Home>(mob)) {
        place.0 = home;
    }
    if let (Some(ticks), Some(config)) = (dry_in, world.get::<DryingOutConfig>(mob)) {
        let left = u64::from(u32::try_from(ticks).unwrap_or(0).min(config.total_ticks));
        let drying = if left == 0 {
            Drying::DriedOut
        } else {
            Drying::Until(now(world) + left)
        };
        world.entity_mut(mob).insert(drying);
    }
    Ok(())
}

fn home(fields: &HashMap<String, NBTTag>) -> Result<Option<DVec3>, ActorDecodeError> {
    let wrong = || ActorDecodeError::WrongType {
        name: HOME,
        kind: "a list of three finite Floats",
    };
    let axes = match fields.get(HOME) {
        None => return Ok(None),
        Some(NBTTag::List(axes)) => &axes.0,
        Some(_) => return Err(wrong()),
    };
    let axes: Vec<f64> = axes
        .iter()
        .map(|axis| match axis {
            NBTTag::Float(axis) if axis.0.is_finite() => Ok(f64::from(axis.0)),
            _ => Err(wrong()),
        })
        .collect::<Result<_, _>>()?;
    match axes[..] {
        [x, y, z] => Ok(Some(DVec3::new(x, y, z))),
        _ => Err(wrong()),
    }
}
