//! What a mob with `minecraft:vibration_listener` hears: note blocks. The
//! allay brings its items to the one it heard and stays near it
//! (`mob::ai::deliver`).
//!
//! A note played within [`HEARING_RANGE`] blocks is heard unless wool lies on
//! the straight line to the mob. A mob keeps to the first note block it hears:
//! while it still listens to one, only that one's notes count, and each starts
//! its `listen_time` again.
//!
//! Range, wool and keeping to one note block are the Minecraft Wiki's
//! description of the allay on both editions; no capture shows one hearing. A
//! note reaches it in the tick it plays, where the wiki's vibration takes a
//! while to arrive. What a mob heard is not saved.

use std::collections::BTreeSet;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use crate::ecs::resources::TickCounter;
use crate::entity::components::{PhysicsBody, Position};
use crate::entity::mob::ai::sensing::segment_clear;
use crate::entity::mob::components::deliver::{
    GiveToNoteBlockGoal, StayNearNoteBlockGoal, VibrationListener,
};
use crate::entity::mob::state::Dead;
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;

/// How far a note is heard, in blocks.
const HEARING_RANGE: f64 = 16.0;
/// Of the notes in range, a mob that likes none yet tries this many, nearest
/// first. A bound on the search for wool, not a behaviour value.
const MOST_TRIED: usize = 4;

/// The note block the mob keeps to and the tick it last heard it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct HeardNoteBlock {
    pub block: IVec3,
    pub tick: u64,
}

/// The note blocks played since the listeners last heard.
#[derive(Resource, Debug, Default)]
pub struct PlayedNotes(BTreeSet<[i32; 3]>);

/// The note block at `block` played.
pub(crate) fn note_played(world: &mut World, block: IVec3) {
    world
        .get_resource_or_init::<PlayedNotes>()
        .0
        .insert(block.to_array());
}

/// The note block `mob` heard within the time it listens, while it is there.
pub(crate) fn liked_note_block(world: &World, mob: Entity) -> Option<IVec3> {
    let heard = world.get::<HeardNoteBlock>(mob)?;
    let give = world.get::<GiveToNoteBlockGoal>(mob);
    let stay = world.get::<StayNearNoteBlockGoal>(mob);
    let listens = give
        .map(|goal| goal.listen_ticks)
        .max(stay.map(|goal| goal.listen_ticks))?;
    let now = world.resource::<TickCounter>().current;
    let there = world
        .block_at(heard.block)
        .and_then(|state| world.registry().block_id(state))
        == Some(BlockId::NOTEBLOCK);
    (there && now < heard.tick + listens).then_some(heard.block)
}

/// Whether wool lies between `from` and `to`; an unloaded block hides the
/// sound too.
fn muffled(world: &World, from: DVec3, to: DVec3) -> bool {
    !segment_clear(from, to, |cell| {
        world
            .block_at(cell)
            .and_then(|state| world.registry().get_by_runtime_id(state))
            .is_none_or(|block| block.string_id.ends_with("_wool"))
    })
}

fn centre(block: [i32; 3]) -> DVec3 {
    IVec3::from_array(block).as_dvec3() + DVec3::splat(0.5)
}

/// System (exclusive, `EntityLogicSet`): the listeners hear the notes played
/// since the last tick.
#[allow(clippy::type_complexity)]
pub fn hear_note_blocks(
    world: &mut World,
    listeners: &mut QueryState<
        (Entity, &Position, &PhysicsBody),
        (With<VibrationListener>, Without<Dead>),
    >,
    mut heard: Local<Vec<(Entity, IVec3)>>,
) {
    let notes = match world.get_resource_mut::<PlayedNotes>() {
        Some(mut played) if !played.0.is_empty() => std::mem::take(&mut played.0),
        _ => return,
    };
    for (mob, position, body) in listeners.iter(world) {
        let ear = position.0 + DVec3::Y * (body.height * 0.5);
        let reaches = |note: &[i32; 3]| {
            let distance = centre(*note).distance_squared(ear);
            (distance <= HEARING_RANGE * HEARING_RANGE).then_some((distance, *note))
        };
        let mut near: Vec<(f64, [i32; 3])> = match liked_note_block(world, mob) {
            Some(liked) => notes
                .get(&liked.to_array())
                .and_then(reaches)
                .into_iter()
                .collect(),
            None => notes.iter().filter_map(reaches).collect(),
        };
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let note = near
            .into_iter()
            .take(MOST_TRIED)
            .find(|(_, note)| !muffled(world, centre(*note), ear));
        if let Some((_, note)) = note {
            heard.push((mob, IVec3::from_array(note)));
        }
    }
    let tick = world.resource::<TickCounter>().current;
    for (mob, block) in heard.drain(..) {
        world.entity_mut(mob).insert(HeardNoteBlock { block, tick });
    }
}
