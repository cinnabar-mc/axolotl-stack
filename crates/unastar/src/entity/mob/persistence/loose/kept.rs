//! The records of dropped items and orbs, kept encoded.
//!
//! A farm or a blast leaves thousands of items in one chunk, for five minutes.
//! What makes encoding one dear is its stack; what changes from save to save is a
//! few numbers. So the encoded record stays with the actor ([`KeptRecord`]) and
//! [`encode`] writes the numbers into it. Only an actor whose stack, tags or
//! thrower changed is encoded again.

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::{NOBODY, PICKUP_DELAY, SavedOwner, THROW_DELAY, age_of, record_fields};
use crate::entity::components::{
    ItemEntityStack, OnGround, PhysicsBody, PickupDelay, Position, Rotation, Tags, Velocity,
};
use crate::entity::xp_orb::XpOrb;
use crate::item::ItemStack;
use crate::item::nbt::write_sorted_noting;

/// Whether a copy has the actors' ages as they are. An age changes on every
/// tick, and a chunk in which nothing else did need not be written for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ages {
    /// The last save of a stay in memory, and now and then one in between.
    Fresh,
    /// As in the last copy.
    Kept,
}

/// The tags whose numbers change while an actor lies there.
const CHANGING: [&str; 7] = [
    "Pos",
    "Motion",
    "Rotation",
    "OnGround",
    super::AGE,
    PICKUP_DELAY,
    THROW_DELAY,
];

/// The numbers of [`CHANGING`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Numbers {
    pub at: [f32; 3],
    pub motion: [f32; 3],
    pub rotation: [f32; 2],
    pub on_ground: bool,
    pub age: i16,
    pub gates: [u32; 2],
}

impl Numbers {
    /// The numbers of a loose actor. BDS saves an actor where it tells clients
    /// it is: an item 0.125 above its feet (its records of items on the ground).
    pub fn of(world: &World, actor: Entity) -> Self {
        let raised = world
            .get::<PhysicsBody>(actor)
            .map_or(0.0, |body| body.network_y_offset);
        let at = world.get::<Position>(actor).map_or(DVec3::ZERO, |at| at.0);
        let motion = world.get::<Velocity>(actor).map_or(DVec3::ZERO, |v| v.0);
        let rotation = world.get::<Rotation>(actor).copied().unwrap_or_default();
        let floats = |vector: DVec3| vector.to_array().map(|value| value as f32);
        Self {
            at: floats(at + DVec3::Y * raised),
            motion: floats(motion),
            rotation: [rotation.yaw, rotation.pitch],
            on_ground: world.get::<OnGround>(actor).is_some_and(|ground| ground.0),
            age: age_of(world, actor),
            gates: world
                .get::<PickupDelay>(actor)
                .map_or([0; 2], PickupDelay::left),
        }
    }
}

/// The record of an item or orb as it was last encoded, and what of.
#[derive(Component, Debug)]
#[component(storage = "SparseSet")]
pub struct KeptRecord {
    unique_id: i64,
    /// The item, or what the orb is worth.
    of: Result<ItemStack, u32>,
    owner: i64,
    tags: Vec<String>,
    record: Vec<u8>,
    /// Where the payload of each of [`CHANGING`] is.
    places: [Option<usize>; 7],
}

impl KeptRecord {
    /// Whether it says what `actor` is, once the numbers are put in.
    fn is_current(&self, world: &World, actor: Entity, unique_id: i64, now: &Numbers) -> bool {
        let same = match &self.of {
            Ok(stack) => world
                .get::<ItemEntityStack>(actor)
                .is_some_and(|now| now.0 == *stack),
            Err(value) => world
                .get::<XpOrb>(actor)
                .is_some_and(|orb| orb.value == *value),
        };
        let owner = world.get::<SavedOwner>(actor).map_or(NOBODY, |o| o.id);
        let tags = world.get::<Tags>(actor).map_or(&[][..], |tags| &tags.0);
        // A gate that is closed again has no place yet.
        let [.., pickup, throw] = self.places;
        let gates = [pickup, throw].into_iter().zip(now.gates);
        same && self.unique_id == unique_id
            && self.owner == owner
            && self.tags == tags
            && gates
                .into_iter()
                .all(|(place, left)| place.is_some() || left == 0)
    }

    fn put(&mut self, numbers: &Numbers, ages: Ages) {
        let [at, motion, rotation, on_ground, age, pickup, throw] = self.places;
        // A list begins with the type and the number of its values.
        let list = |place: Option<usize>| place.map(|place| place + 5);
        let mut write = |place: Option<usize>, bytes: &[u8]| {
            if let Some(place) = place {
                self.record[place..place + bytes.len()].copy_from_slice(bytes);
            }
        };
        write(list(at), &floats(numbers.at));
        write(list(motion), &floats(numbers.motion));
        write(list(rotation), &floats(numbers.rotation));
        write(on_ground, &[u8::from(numbers.on_ground)]);
        if ages == Ages::Fresh {
            write(age, &numbers.age.to_le_bytes());
        }
        for (place, left) in [pickup, throw].into_iter().zip(numbers.gates) {
            let left = i32::try_from(left).unwrap_or(i32::MAX);
            write(place, &left.to_le_bytes());
        }
    }
}

fn floats<const N: usize>(values: [f32; N]) -> Vec<u8> {
    values.into_iter().flat_map(f32::to_le_bytes).collect()
}

/// Whether [`encode`] keeps the record of `actor` and has none that is current.
pub(in crate::entity::mob::persistence) fn is_missing(
    world: &World,
    actor: Entity,
    unique_id: Option<i64>,
) -> bool {
    if world.get::<ItemEntityStack>(actor).is_none() && world.get::<XpOrb>(actor).is_none() {
        return false;
    }
    let (Some(kept), Some(unique_id)) = (world.get::<KeptRecord>(actor), unique_id) else {
        return true;
    };
    !kept.is_current(world, actor, unique_id, &Numbers::of(world, actor))
}

/// The record of an item or orb, from the kept one if that is current.
pub(super) fn encode(
    world: &mut World,
    actor: Entity,
    unique_id: i64,
    ages: Ages,
) -> Option<Vec<u8>> {
    let numbers = Numbers::of(world, actor);
    let current = world
        .get::<KeptRecord>(actor)
        .is_some_and(|kept| kept.is_current(world, actor, unique_id, &numbers));
    if current && let Some(mut kept) = world.get_mut::<KeptRecord>(actor) {
        kept.put(&numbers, ages);
        return Some(kept.record.clone());
    }
    let fields = record_fields(world, actor, unique_id, &numbers)?;
    let mut record = Vec::new();
    let places = match write_sorted_noting(&mut record, &fields.into(), CHANGING) {
        Ok(places) => places,
        Err(error) => {
            tracing::error!(%error, unique_id, "An actor cannot be saved");
            return None;
        }
    };
    let of = match world.get::<ItemEntityStack>(actor) {
        Some(stack) => Ok(stack.0.clone()),
        None => Err(world.get::<XpOrb>(actor)?.value),
    };
    let owner = world.get::<SavedOwner>(actor).map_or(NOBODY, |o| o.id);
    let tags = world.get::<Tags>(actor).map(|tags| tags.0.clone());
    world.entity_mut(actor).insert(KeptRecord {
        unique_id,
        of,
        owner,
        tags: tags.unwrap_or_default(),
        record: record.clone(),
        places,
    });
    Some(record)
}
