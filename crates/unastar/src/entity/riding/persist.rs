//! Rides in storage.
//!
//! A mount's record lists its mob riders as Bedrock does (`LinksTag`, a list
//! of compounds with the rider's `entityID` and its place `linkID`); each
//! rider is saved as its own actor. A mount and its riders can be restored in
//! either order and from two chunks, so a restored mount waits for the riders
//! it names ([`PendingRiders`]) and keeps naming them until they come. A
//! player leaves its mount before it is saved (`super::saved_eye`).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use zuri_nbt::{NBTTag, tag};

use super::{Boarding, MAX_SEATS, mount, riders_of};
use crate::entity::mob::persistence::{ActorDecodeError, MobUniqueId};
use crate::entity::mob::state::Dead;

const LINKS: &str = "LinksTag";
const RIDER: &str = "entityID";
const PLACE: &str = "linkID";
/// How this server wrote [`PLACE`] before a BDS record was read.
const OLD_PLACE: &str = "LinkID";

/// Unique ids of the riders a restored mount still waits for, in order.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct PendingRiders(pub Vec<i64>);

/// The links `mount` is saved with, if it has mob riders.
pub fn save(world: &World, mount: Entity) -> Option<(&'static str, NBTTag)> {
    let riding = riders_of(world, mount)
        .iter()
        .filter(|rider| world.get::<Dead>(**rider).is_none())
        .filter_map(|rider| world.get::<MobUniqueId>(*rider).map(|id| id.0));
    let pending = world
        .get::<PendingRiders>(mount)
        .into_iter()
        .flat_map(|pending| pending.0.iter().copied());
    let links: Vec<NBTTag> = riding
        .chain(pending)
        .zip(0i32..)
        .map(|(id, place)| {
            NBTTag::Compound(
                tag::Compound::builder()
                    .with_long(RIDER, id)
                    .with_int(PLACE, place)
                    .build(),
            )
        })
        .collect();
    (!links.is_empty()).then_some((LINKS, NBTTag::List(tag::List(links))))
}

/// Read the links of a restored mount. More than any mob has seats are an error,
/// which costs it the links.
pub fn restore(
    world: &mut World,
    mount: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), ActorDecodeError> {
    let malformed = || ActorDecodeError::WrongType {
        name: LINKS,
        kind: "a short list of links",
    };
    let links = match fields.get(LINKS) {
        None => return Ok(()),
        Some(NBTTag::List(links)) if links.0.len() <= MAX_SEATS => &links.0,
        Some(_) => return Err(malformed()),
    };
    let mut riders = Vec::with_capacity(links.len());
    for link in links {
        let NBTTag::Compound(link) = link else {
            return Err(malformed());
        };
        let place = link.0.get(PLACE).or_else(|| link.0.get(OLD_PLACE));
        let (Some(NBTTag::Long(id)), Some(NBTTag::Int(place))) = (link.0.get(RIDER), place) else {
            return Err(malformed());
        };
        riders.push((place.0, id.0));
    }
    if riders.is_empty() {
        return Ok(());
    }
    riders.sort_by_key(|(place, _)| *place);
    let ids = riders.into_iter().map(|(_, id)| id).collect();
    world.entity_mut(mount).insert(PendingRiders(ids));
    Ok(())
}

/// A mount or one of its saved riders arrived since the system last ran.
type Arrived = Or<(Added<PendingRiders>, Added<MobUniqueId>)>;

/// System (exclusive, after chunks restored their actors): seat the riders
/// restored mounts wait for. Looks through the saved mobs only in ticks in
/// which a mount or a rider arrived.
pub fn seat_restored_riders(
    world: &mut World,
    waiting: &mut QueryState<(Entity, &PendingRiders)>,
    arrived: &mut QueryState<(), Arrived>,
    saved: &mut QueryState<(Entity, &MobUniqueId)>,
) {
    let mounts: Vec<(Entity, Vec<i64>)> = waiting
        .iter(world)
        .map(|(mount, pending)| (mount, pending.0.clone()))
        .collect();
    if mounts.is_empty() || arrived.iter(world).next().is_none() {
        return;
    }
    let loaded: HashMap<i64, Entity> = saved.iter(world).map(|(mob, id)| (id.0, mob)).collect();
    for (on, ids) in mounts {
        let mut missing = Vec::new();
        for id in ids {
            match loaded.get(&id) {
                // One that may not ride any more stays on its feet.
                Some(rider) => {
                    let _ = mount(world, *rider, on, Boarding::Belongs);
                }
                None => missing.push(id),
            }
        }
        let mut on = world.entity_mut(on);
        if missing.is_empty() {
            on.remove::<PendingRiders>();
        } else {
            on.insert(PendingRiders(missing));
        }
    }
}
