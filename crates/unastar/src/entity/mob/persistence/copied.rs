//! Actors as a structure keeps them: a whole saved record, from which any number
//! of new actors can be made.

use bevy_ecs::prelude::*;
use glam::DVec3;
use zuri_nbt::{NBTTag, tag};

use super::load::{ActorDecodeError, RestoreError, restore_mob};
use super::save::{encode_mob, list};
use crate::entity::mob::MobKind;
use crate::item::nbt::DiskNbt;

/// What ties a record to other actors of the world it was saved in: the one
/// that holds its lead, and its riders.
const TIES: [&str; 2] = ["LeasherID", "LinksTag"];

/// The record of `actor`, a mob, a dropped item, an orb or a falling block, without
/// what ties it to other actors.
pub(crate) fn copy_record(world: &World, actor: Entity) -> Option<tag::Compound> {
    if world.get::<MobKind>(actor).is_none() {
        return super::loose::copy(world, actor);
    }
    let bytes = encode_mob(world, actor, 0);
    let Ok(NBTTag::Compound(mut record)) = NBTTag::read(&mut &bytes[..], DiskNbt) else {
        return None;
    };
    record.0.retain(|name, _| !TIES.contains(&name.as_str()));
    Some(record)
}

/// A new actor from `record`, standing at `feet` and turned to `yaw`.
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
