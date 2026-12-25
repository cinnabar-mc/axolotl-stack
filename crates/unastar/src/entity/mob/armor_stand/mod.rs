//! The armor stand: an actor with health and a living body, but no mind. It
//! comes from its definition as mobs do and spawns, falls, replicates and is
//! saved like them; what its definition does not say is here.
//!
//! - [`place`]: the stand from its item, by players and dispensers.
//! - [`hands`]: what a player gives it and takes from it.
//! - [`damage`]: what breaks it, and what is left.
//! - this file: its pose, which a player or a redstone signal changes, and
//!   the tags that keep it.
//!
//! What BDS 1.26.51 was measured doing: its `AddActor`; how it falls; that an
//! explosion takes it away in its own tick without leaving a stand
//! (`tnt_actors.json`); that `/kill` does so within a tick, and that its loot
//! table gives nothing (the command capture). The rest follows public
//! descriptions; the parity rows list what is provisional.

pub mod damage;
pub mod hands;
pub mod place;

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::actor_data_i_ds as ids;
use zuri_nbt::{NBTTag, tag};

use super::persistence::ActorDecodeError;
use super::state::Dead;
use crate::ecs::resources::TickCounter;
use crate::entity::components::Position;
use crate::entity::definition::metadata::EntityMetadata;
use crate::server::game::redstone::signal_at;

/// The poses a stand can take, 0 the one it is placed in.
pub const POSES: u8 = 13;
/// Ticks a hit rocks the stand. Provisional.
const HURT_TICKS: i32 = 10;

/// An armor stand's state beyond what every mob has. What it holds and wears
/// is its [`super::gear::MobEquipment`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmorStand {
    /// Below [`POSES`].
    pose: u8,
    /// The redstone signal it last saw: only a change of it changes the pose.
    signal: u8,
    /// The tick of the last hit that rocked it.
    hit: Option<u64>,
    hurt: i32,
    direction: i32,
}

impl Default for ArmorStand {
    fn default() -> Self {
        Self {
            pose: 0,
            signal: 0,
            hit: None,
            hurt: 0,
            direction: 1,
        }
    }
}

/// What the `AddActor` of BDS 1.26.51's summon carries beyond every mob's.
pub(super) fn actor_data(data: &mut EntityMetadata) {
    show(data, &ArmorStand::default());
}

fn show(data: &mut EntityMetadata, stand: &ArmorStand) {
    data.set_int(ids::HURT, stand.hurt);
    data.set_int(ids::HURT_DIR, stand.direction);
    data.set_int(ids::POSE_INDEX, i32::from(stand.pose));
}

/// Change `stand`, and show it.
fn change(world: &mut World, stand: Entity, edit: impl FnOnce(&mut ArmorStand)) {
    let Some(mut state) = world.get_mut::<ArmorStand>(stand) else {
        return;
    };
    let before = *state;
    edit(&mut state);
    let after = *state;
    if before != after
        && let Some(mut data) = world.get_mut::<EntityMetadata>(stand)
    {
        show(&mut data, &after);
    }
}

/// The pose after this one; the first comes after the last.
fn next_pose(world: &mut World, stand: Entity) {
    change(world, stand, |state| state.pose = (state.pose + 1) % POSES);
}

/// The pose a signal gives: its own number, the last one for a signal beyond.
fn pose_of(signal: u8) -> u8 {
    signal.min(POSES - 1)
}

/// System (exclusive, after the circuit's step): a stand whose redstone
/// signal changed takes the pose of the new one, and a rocking stand comes to
/// rest. The circuit works every other tick, and so does the look at it: half
/// of the stands in one tick, half in the next.
pub fn tick(
    world: &mut World,
    stands: &mut QueryState<(Entity, &Position, &ArmorStand), Without<Dead>>,
    mut due: Local<Vec<(Entity, Option<u8>)>>,
) {
    let now = world.resource::<TickCounter>().current;
    due.extend(stands.iter(world).filter_map(|(stand, position, state)| {
        let signal = (now ^ stand.to_bits())
            .is_multiple_of(2)
            .then(|| signal_at(world, position.0.floor().as_ivec3()))
            .flatten()
            .filter(|signal| *signal != state.signal);
        (signal.is_some() || state.hurt > 0).then_some((stand, signal))
    }));
    for (stand, signal) in due.drain(..) {
        change(world, stand, |state| {
            state.hurt = (state.hurt - 1).max(0);
            if let Some(signal) = signal {
                state.signal = signal;
                state.pose = pose_of(signal);
            }
        });
    }
}

const POSE: &str = "Pose";
const POSE_INDEX: &str = "PoseIndex";
const LAST_SIGNAL: &str = "LastSignal";

/// The tags of an armor stand, none for another mob: `Pose`, a Compound of
/// two Ints, `PoseIndex` and `LastSignal` (Minecraft Wiki, "Entity format").
pub fn save(world: &World, mob: Entity) -> Option<(&'static str, NBTTag)> {
    let stand = world.get::<ArmorStand>(mob)?;
    let pose = tag::Compound::builder()
        .with_int(POSE_INDEX, i32::from(stand.pose))
        .with_int(LAST_SIGNAL, i32::from(stand.signal))
        .build();
    Some((POSE, NBTTag::Compound(pose)))
}

/// Give a restored stand the pose `fields` has. A number no pose has becomes
/// the nearest that one has.
pub fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), ActorDecodeError> {
    let wrong = || ActorDecodeError::WrongType {
        name: POSE,
        kind: "a compound of Ints",
    };
    if world.get::<ArmorStand>(mob).is_none() {
        return Ok(());
    }
    let pose = match fields.get(POSE) {
        None => return Ok(()),
        Some(NBTTag::Compound(pose)) => &pose.0,
        Some(_) => return Err(wrong()),
    };
    let int = |name: &str, most: u8| match pose.get(name) {
        None => Ok(0),
        Some(NBTTag::Int(value)) => Ok(value.0.clamp(0, i32::from(most)) as u8),
        Some(_) => Err(wrong()),
    };
    let (pose, signal) = (int(POSE_INDEX, POSES - 1)?, int(LAST_SIGNAL, 15)?);
    change(world, mob, |state| {
        state.pose = pose;
        state.signal = signal;
    });
    Ok(())
}

/// The pose of `stand`, and the signal it last saw.
#[cfg(test)]
pub(super) fn state_of(world: &World, stand: Entity) -> (u8, u8) {
    let state = world.get::<ArmorStand>(stand).unwrap();
    (state.pose, state.signal)
}
