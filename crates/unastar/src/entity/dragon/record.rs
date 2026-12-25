//! What the dragon and its crystals save beside what every mob saves, as BDS
//! 1.26.51 does: a dying dragon that it is dead and for how many ticks (`Dead`,
//! `DeathTime`: 41 in the record of a world stopped two seconds after its dragon
//! was killed), a crystal of a tower that its foot shows (`ShowBottom`).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;
use zuri_nbt::{NBTTag, tag};

use super::phases::FADING;
use super::{Dragon, HealsDragons, Phase, crystals};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::persistence::ActorDecodeError;
use crate::entity::mob::state::Dead;

const DEAD: &str = "Dead";
const DEATH_TIME: &str = "DeathTime";
const SHOW_BOTTOM: &str = "ShowBottom";

pub(in crate::entity) fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let mut tags = Vec::new();
    if world.get::<Dead>(mob).is_some()
        && let Some(state) = world.get::<Dragon>(mob)
    {
        let ticks = match state.phase {
            Phase::Fading(ticks) => ticks,
            _ => 0,
        };
        tags.push((DEAD, NBTTag::Byte(tag::Byte(1))));
        let ticks = i16::try_from(ticks).unwrap_or(i16::MAX);
        tags.push((DEATH_TIME, NBTTag::Short(tag::Short(ticks))));
    }
    let foot = world.get::<HealsDragons>(mob).is_some()
        && world
            .get::<ActorFlags>(mob)
            .and_then(|flags| flags.get(actor_flags::SHOW_BOTTOM).ok())
            == Some(true);
    if foot {
        tags.push((SHOW_BOTTOM, NBTTag::Byte(tag::Byte(1))));
    }
    tags
}

pub(in crate::entity) fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), ActorDecodeError> {
    let flag = |name: &'static str| match fields.get(name) {
        None => Ok(false),
        Some(NBTTag::Byte(value)) => Ok(value.0 != 0),
        Some(_) => Err(ActorDecodeError::WrongType {
            name,
            kind: "a Byte",
        }),
    };
    if world.get::<Dragon>(mob).is_some() && flag(DEAD)? {
        let ticks = match fields.get(DEATH_TIME) {
            None => 0,
            Some(NBTTag::Short(ticks)) => u32::try_from(ticks.0).unwrap_or(0),
            Some(_) => {
                return Err(ActorDecodeError::WrongType {
                    name: DEATH_TIME,
                    kind: "a Short",
                });
            }
        };
        world.entity_mut(mob).insert(Dead);
        if ticks > 0
            && let Some(mut state) = world.get_mut::<Dragon>(mob)
        {
            // Its death was told already.
            state.phase = Phase::Fading(ticks.min(FADING - 1));
        }
    }
    if world.get::<HealsDragons>(mob).is_some() && flag(SHOW_BOTTOM)? {
        crystals::show_bottom(world, mob);
    }
    Ok(())
}
