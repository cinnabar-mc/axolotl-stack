//! Actors as a structure keeps them: a whole saved record, from which any number
//! of new actors can be made.

use bevy_ecs::prelude::*;
use glam::DVec3;
use zuri_nbt::{NBTTag, tag};

use super::load::{ActorDecodeError, RestoreError, restore_mob};
use super::save::{current_tick, encode_mob, list, remaining_ticks};
use super::{TIMER_AT, TIMER_REMAINING, TIMER_SPAN};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::Timer;
use crate::entity::mob::leash::knot::{self, LeashKnot};
use crate::entity::painting::{self, Painting};
use crate::item::nbt::DiskNbt;

/// What ties a record to other actors of the world it was saved in: the one
/// that holds its lead, and its riders.
const TIES: [&str; 2] = ["LeasherID", "LinksTag"];

/// The record of `actor`, a mob, a dropped item, an orb, a falling block, a painting or
/// a leash knot, without
/// what ties it to other actors. Its `minecraft:timer` has the ticks that are left, not
/// the tick of this world it runs out in.
pub(crate) fn copy_record(world: &World, actor: Entity) -> Option<tag::Compound> {
    let bytes = if world.get::<LeashKnot>(actor).is_some() {
        knot::encode(world, actor, 0)
    } else if world.get::<Painting>(actor).is_some() {
        painting::encode(world, actor, 0)
    } else if world.get::<MobKind>(actor).is_some() {
        encode_mob(world, actor, 0)
    } else {
        return super::loose::copy(world, actor);
    };
    let Ok(NBTTag::Compound(mut record)) = NBTTag::read(&mut &bytes[..], DiskNbt) else {
        return None;
    };
    record.0.retain(|name, _| !TIES.contains(&name.as_str()));
    // A copy waits outside of the time of the world.
    if let Some(timer) = world.get::<Timer>(actor)
        && record.0.remove(TIMER_AT).is_some()
    {
        let left = remaining_ticks(timer.deadline, current_tick(world));
        for (name, ticks) in [(TIMER_REMAINING, left), (TIMER_SPAN, timer.span_ticks)] {
            record.0.insert(name.into(), NBTTag::Int(ticks.into()));
        }
    }
    Some(record)
}

/// A new actor from `record`, standing at `feet` and turned to `yaw`. The place of a
/// vehicle is meant as its record means it ([`super::above_feet`]).
pub(crate) fn spawn_copy(
    world: &mut World,
    record: &tag::Compound,
    feet: DVec3,
    yaw: f32,
) -> Result<Entity, RestoreError> {
    let mut record = record.clone();
    record.0.retain(|name, _| !TIES.contains(&name.as_str()));
    let pitch = match record.0.get("Rotation") {
        Some(NBTTag::List(rotation)) => match rotation.0.get(1) {
            Some(NBTTag::Float(pitch)) => *pitch,
            _ => tag::Float(0.0),
        },
        _ => tag::Float(0.0),
    };
    let is_painting = matches!(
        record.0.get("identifier"),
        Some(NBTTag::String(name)) if name.0 == painting::IDENTIFIER
    );
    if is_painting {
        // It looks along its yaw, by a number of its own.
        let direction = ((yaw / 90.0).round() as i32).rem_euclid(4) as u8;
        for (name, direction) in [
            ("Dir", painting::other_direction(direction)),
            ("Direction", direction),
        ] {
            let direction = NBTTag::Byte(tag::Byte(direction));
            record.0.insert(name.into(), direction);
        }
    }
    let unique_id = super::fresh_unique_id(world);
    record
        .0
        .insert("UniqueID".into(), NBTTag::Long(unique_id.into()));
    record.0.insert(
        "Pos".into(),
        list(feet.to_array().map(|v| tag::Float(v as f32))),
    );
    record
        .0
        .insert("Rotation".into(), list([tag::Float(yaw), pitch]));
    let mut bytes = Vec::new();
    NBTTag::Compound(record)
        .write(&mut bytes, DiskNbt)
        .map_err(|_| {
            RestoreError::Decode(ActorDecodeError::WrongType {
                name: "structure actor",
                kind: "writable NBT",
            })
        })?;
    restore_mob(world, &bytes)
}
