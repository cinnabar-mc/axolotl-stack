//! A mob kept outside the world: in a bucket, the part of its saved record
//! that is not about where it was, in the item's NBT; in a beehive its whole
//! record, in the block's actor.

use bevy_ecs::prelude::*;
use glam::DVec3;
use zuri_nbt::{NBTTag, tag};

use super::load::{ActorDecodeError, RestoreError, restore_mob};
use super::save::{encode_mob, list};
use crate::item::nbt::DiskNbt;

/// The record's tags a bucket keeps: its component groups (size, variant and
/// colours are groups), health, colour, properties, growth and the pause after
/// breeding. Reading back takes these tags only, whatever else the item
/// carries.
const KEPT: [&str; 9] = [
    "definitions",
    "Attributes",
    "Color",
    "Color2",
    "properties",
    "Age",
    "GrowthPaused",
    // The block in a sulfur cube.
    "Mainhand",
    "BreedCooldown",
];

/// The tags a bee gets back when it leaves its hive. Its love is over by then.
const HOUSED: [&str; 11] = [
    "definitions",
    "Attributes",
    "Color",
    "properties",
    "Age",
    "GrowthPaused",
    "BreedCooldown",
    "CustomName",
    "CustomNameVisible",
    "Persistent",
    "Tags",
];

fn record(world: &World, mob: Entity, unique_id: i64) -> Option<tag::Compound> {
    let bytes = encode_mob(world, mob, unique_id);
    match NBTTag::read(&mut &bytes[..], DiskNbt) {
        Ok(NBTTag::Compound(record)) => Some(record),
        _ => None,
    }
}

/// What a bucket keeps of `mob`.
pub(crate) fn bucket_record(world: &World, mob: Entity) -> Option<tag::Compound> {
    let mut record = record(world, mob, 0)?;
    record.0.retain(|name, _| KEPT.contains(&name.as_str()));
    Some(record)
}

/// The record of `mob` as its chunk would save it.
pub(crate) fn whole_record(world: &mut World, mob: Entity) -> Option<tag::Compound> {
    let unique_id = super::unique_id(world, mob);
    record(world, mob, unique_id)
}

/// Put the mob of `record` back into the world as an `identifier` standing
/// at `feet`. It never despawns by distance again.
pub(crate) fn release_bucketed(
    world: &mut World,
    identifier: &str,
    record: &tag::Compound,
    feet: DVec3,
) -> Result<Entity, RestoreError> {
    let mut kept: std::collections::HashMap<String, NBTTag> = record.0.clone();
    kept.insert("Persistent".into(), NBTTag::Byte(1u8.into()));
    let tags = [&KEPT[..], &["Persistent"]].concat();
    release(world, identifier, &tag::Compound(kept), &tags, feet)
}

/// Put the mob of `record` that lived in a beehive back into the world as an
/// `identifier` at `feet`.
pub(crate) fn release_housed(
    world: &mut World,
    identifier: &str,
    record: &tag::Compound,
    feet: DVec3,
) -> Result<Entity, RestoreError> {
    release(world, identifier, record, &HOUSED, feet)
}

/// Restore an `identifier` at `feet` from the `tags` of `record`, whatever else
/// the record carries, with an id of its own.
fn release(
    world: &mut World,
    identifier: &str,
    record: &tag::Compound,
    tags: &[&str],
    feet: DVec3,
) -> Result<Entity, RestoreError> {
    let mut fields: std::collections::HashMap<String, NBTTag> = record
        .0
        .iter()
        .filter(|(name, _)| tags.contains(&name.as_str()))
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
    let mut bytes = Vec::new();
    NBTTag::Compound(fields.into())
        .write(&mut bytes, DiskNbt)
        .map_err(|_| {
            RestoreError::Decode(ActorDecodeError::WrongType {
                name: "kept record",
                kind: "writable NBT",
            })
        })?;
    restore_mob(world, &bytes)
}
