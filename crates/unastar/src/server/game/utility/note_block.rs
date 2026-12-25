//! Note blocks: a click tunes one up a semitone and plays it, power plays it.
//!
//! Captured: the note goes out as a `BlockEvent` (type instrument, value
//! note) and the level sound `note` at the block's corner with the note in the
//! low byte of its data; no actor data is sent. The note is kept in the
//! block's `Music` actor. The instrument comes from the block below
//! (`unastar_data::utility_blocks::instrument`), and under another block a
//! note block is silent (public reference, minecraft.wiki "Note Block").

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::{BlockEventPacket, McpePacket};
use zuri_nbt::{NBTTag, tag};

use super::{Click, at, sound};
use crate::entity::systems::BlockSource;
use crate::server::game::block_actors;
use crate::server::game::vibration::{GameEvent, Vibration, emit};
use crate::world::chunk::blocks;

const ACTOR: &str = "Music";
/// Notes a note block has.
const NOTES: u8 = 25;

fn note(world: &World, pos: IVec3) -> u8 {
    match block_actors::read(world, pos)
        .as_ref()
        .map(|a| a.0.get("note"))
    {
        Some(Some(NBTTag::Byte(note))) => note.0 % NOTES,
        _ => 0,
    }
}

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    let next = (note(world, click.pos) + 1) % NOTES;
    let mut actor = block_actors::read(world, click.pos)
        .unwrap_or_else(|| tag::Compound(block_actors::header(ACTOR, click.pos)));
    actor.0.insert("note".to_owned(), block_actors::byte(next));
    block_actors::write(world, click.pos, actor);
    play(world, click.pos);
    Some(false)
}

/// Play the note of the note block at `pos`, to players and to the mobs that
/// listen.
pub(crate) fn play(world: &mut World, pos: IVec3) {
    if world.block_at(pos + IVec3::Y) != Some(*blocks::AIR) {
        return;
    }
    let instrument = at(world, pos - IVec3::Y).map_or(0, |(below, _)| {
        unastar_data::utility_blocks::instrument(&below.string_id, below.data.material, |tag| {
            below.has_tag(tag)
        })
    });
    let note = note(world, pos);
    let event = McpePacket::from(BlockEventPacket {
        block_position: block_actors::block_pos(pos),
        event_type: i32::from(instrument),
        event_value: i32::from(note),
    });
    block_actors::broadcast(world, pos, &event, None);
    let data = (i32::from(instrument) << 8) | i32::from(note);
    sound(world, pos.as_dvec3(), "note", data);
    let heard = Vibration {
        event: GameEvent::NoteBlockPlay,
        at: super::centre(pos),
        source: None,
    };
    emit(world, heard, None);
}
