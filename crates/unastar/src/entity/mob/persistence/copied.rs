//! Mobs as a structure keeps them: a whole saved record, from which any number
//! of new mobs can be made.

use bevy_ecs::prelude::*;
use glam::DVec3;
use zuri_nbt::{NBTTag, encoding::LittleEndian, tag};

use super::load::{ActorDecodeError, RestoreError, restore_mob};
use super::save::{encode_mob, list};

/// What ties a record to other actors of the world it was saved in: the one
/// that holds its lead, and its riders.
const TIES: [&str; 2] = ["LeasherID", "LinksTag"];

/// The record of `mob`, without what ties it to other actors.
pub(crate) fn copy_record(world: &World, mob: Entity) -> Option<tag::Compound> {
    let bytes = encode_mob(world, mob, 0);
    let Ok(NBTTag::Compound(mut record)) = NBTTag::read(&mut &bytes[..], LittleEndian) else {
        return None;
    };
    record.0.retain(|name, _| !TIES.contains(&name.as_str()));
    Some(record)
}

/// A new mob from `record`, standing at `feet` and turned to `yaw`.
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
        .write(&mut bytes, LittleEndian)
        .map_err(|_| {
            RestoreError::Decode(ActorDecodeError::WrongType {
                name: "structure actor",
                kind: "writable NBT",
            })
        })?;
    restore_mob(world, &bytes)
}
