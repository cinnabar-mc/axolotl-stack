//! A mob carried in a bucket: the part of its saved record that is not about
//! where it was, kept in the bucket item's NBT.

use bevy_ecs::prelude::*;
use glam::DVec3;
use zuri_nbt::{NBTTag, encoding::LittleEndian, tag};

use super::load::{ActorDecodeError, RestoreError, restore_mob};
use super::save::{encode_mob, list};

/// The record's tags a bucket keeps: its component groups (size, variant and
/// colours are groups), health, colour, properties and growth. Reading
/// back takes these tags only, whatever else the item carries.
const KEPT: [&str; 7] = [
    "definitions",
    "Attributes",
    "Color",
    "properties",
    "Age",
    "GrowthPaused",
    // The block in a sulfur cube.
    "Mainhand",
];

/// What a bucket keeps of `mob`.
pub(crate) fn bucket_record(world: &World, mob: Entity) -> Option<tag::Compound> {
    let bytes = encode_mob(world, mob, 0);
    let Ok(NBTTag::Compound(mut record)) = NBTTag::read(&mut &bytes[..], LittleEndian) else {
        return None;
    };
    record.0.retain(|name, _| KEPT.contains(&name.as_str()));
    Some(record)
}

/// Put the mob of `record` back into the world as an `identifier` standing
/// at `feet`. It never despawns by distance again.
pub(crate) fn release_bucketed(
    world: &mut World,
    identifier: &str,
    record: &tag::Compound,
    feet: DVec3,
) -> Result<Entity, RestoreError> {
    let mut fields: std::collections::HashMap<String, NBTTag> = record
        .0
        .iter()
        .filter(|(name, _)| KEPT.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    fields.insert("identifier".into(), NBTTag::String(identifier.into()));
    fields.insert(
        "UniqueID".into(),
        NBTTag::Long(super::fresh_unique_id(world).into()),
    );
    fields.insert(
        "Pos".into(),
        list(feet.to_array().map(|v| tag::Float(v as f32))),
    );
    fields.insert("Persistent".into(), NBTTag::Byte(1u8.into()));
    let mut bytes = Vec::new();
    NBTTag::Compound(fields.into())
        .write(&mut bytes, LittleEndian)
        .map_err(|_| {
            RestoreError::Decode(ActorDecodeError::WrongType {
                name: "bucket record",
                kind: "writable NBT",
            })
        })?;
    restore_mob(world, &bytes)
}
