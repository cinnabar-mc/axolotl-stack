//! What the shore animals add to a mob's saved record (`mob::persistence`):
//!
//! | Tag | Type | Meaning |
//! |---|---|---|
//! | `TicksRemainingUntilDryOut` | Int | ticks left on `minecraft:drying_out_timer`, 0 once dried out |
//!
//! Names and types are those the public description of Bedrock's level format
//! gives BDS's records; no turtle or axolotl record of BDS is committed to
//! compare with. The rest is in the shared tags: a pregnant turtle or frog
//! and a dried out axolotl in `definitions`, its coat in `Variant` and the
//! turtle's beach in `HomePos` (`super::wild_records`).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use zuri_nbt::NBTTag;

use super::drying::Drying;
use crate::ecs::TickCounter;
use crate::entity::mob::components::DryingOutConfig;
use crate::entity::mob::persistence::ActorDecodeError;

const DRY_IN: &str = "TicksRemainingUntilDryOut";

fn now(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current)
}

/// The tags of `mob`, none for a mob with nothing of the above.
pub fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let mut out = Vec::new();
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
