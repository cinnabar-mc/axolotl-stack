//! What the mobs with `minecraft:vibration_listener` hear
//! (`server::game::vibration` brings it to them): the allay its note block,
//! the warden everybody.
//!
//! A mob that should hear something says so in [`wants`] and does what it does
//! about it in [`hears`]; how far it hears, wool on the way and the time a
//! vibration takes are the same for all.
//!
//! An allay keeps to the first note block it hears: while it still listens to
//! one, only that one's notes count, and each starts its `listen_time` again
//! (the Minecraft Wiki's description of the allay on both editions; no capture
//! shows one hearing). It brings its items there and stays near
//! (`mob::ai::deliver`). What it heard is not saved.

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::suspicion;
use crate::ecs::resources::TickCounter;
use crate::entity::mob::components::deliver::{GiveToNoteBlockGoal, StayNearNoteBlockGoal};
use crate::entity::mob::state::Dead;
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::server::game::vibration::{GameEvent, Heard, Vibration};

/// The note block the mob keeps to and the tick it last heard it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct HeardNoteBlock {
    pub block: IVec3,
    pub tick: u64,
}

/// How long `mob` listens to a note block, in ticks; `None` when it does not
/// care for them.
fn listens_for(world: &World, mob: Entity) -> Option<u64> {
    let give = world.get::<GiveToNoteBlockGoal>(mob);
    let stay = world.get::<StayNearNoteBlockGoal>(mob);
    give.map(|goal| goal.listen_ticks)
        .max(stay.map(|goal| goal.listen_ticks))
}

/// The note block `mob` heard within the time it listens, while it is there.
pub(crate) fn liked_note_block(world: &World, mob: Entity) -> Option<IVec3> {
    let heard = world.get::<HeardNoteBlock>(mob)?;
    let listens = listens_for(world, mob)?;
    let now = world.resource::<TickCounter>().current;
    let there = world
        .block_at(heard.block)
        .and_then(|state| world.registry().block_id(state))
        == Some(BlockId::NOTEBLOCK);
    (there && now < heard.tick + listens).then_some(heard.block)
}

/// Whether `mob` takes `vibration` when it is free to.
pub(crate) fn wants(world: &World, mob: Entity, vibration: &Vibration) -> bool {
    if vibration.event == GameEvent::NoteBlockPlay && listens_for(world, mob).is_some() {
        let block = vibration.at.floor().as_ivec3();
        return liked_note_block(world, mob).is_none_or(|liked| liked == block);
    }
    // A warden does not hear wings, nor amethyst (Java Edition).
    !matches!(vibration.event, GameEvent::Flap | GameEvent::Resonate(_))
        && suspicion::listens(world, mob, vibration.source)
}

/// What `mob` took has reached it.
pub(crate) fn hears(world: &mut World, mob: Entity, heard: Heard) {
    if world.get_entity(mob).is_err() || world.get::<Dead>(mob).is_some() {
        return;
    }
    if listens_for(world, mob).is_some() {
        let block = heard.vibration.at.floor().as_ivec3();
        let tick = world.resource::<TickCounter>().current;
        world.entity_mut(mob).insert(HeardNoteBlock { block, tick });
    } else {
        suspicion::heard(world, mob, heard);
    }
}
