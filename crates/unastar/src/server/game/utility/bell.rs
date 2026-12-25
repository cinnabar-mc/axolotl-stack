//! Bells ring when a player hits the right side or power reaches them.
//!
//! Captured on a standing bell: its two broad faces ring and its narrow ones
//! do not; `toggle_bit` flips, `block.bell.hit` plays at the block's corner,
//! and the viewers get the actor with `Ringing` 1 and the direction of the
//! face that was hit (0 south, 1 west, 2 north, 3 east). Power rings it in its
//! own direction; when is the circuit's (`redstone::Consumer::Bell`).
//!
//! Villagers that hear it hide (`mob::village::alarm`).
//!
//! A bell on a wall rings from its other two sides and a hanging one from all
//! four (public reference, minecraft.wiki "Bell").

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::{Click, actor, at, bit, int, set_state, sound};
use crate::registry::block::StateValue;
use crate::server::game::block_actors;
use crate::server::game::vibration::{GameEvent, at_block};
use crate::world::block_entity::BlockEntity;

const TEMPLATE: &str = "minecraft:bell";
const TOGGLE: &str = "toggle_bit";
const DIRECTION: &str = "direction";

/// The `Direction` a hit on `face` swings the bell in.
fn direction_of(face: u8) -> Option<i32> {
    Some(match face {
        2 => 2,
        3 => 0,
        4 => 1,
        5 => 3,
        _ => return None,
    })
}

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    const TOP: u8 = 1;
    let direction = click.int(DIRECTION);
    // A click on the top of a standing one rings it too.
    let hit = if click.face == TOP {
        direction
    } else {
        direction_of(click.face)?
    };
    let broad = (hit - direction) % 2 == 0;
    let rings = match click.block.state_value(click.state, "attachment") {
        Some(StateValue::Str("standing")) => broad,
        _ if click.face == TOP => false,
        Some(StateValue::Str("hanging")) => true,
        _ => !broad,
    };
    if !rings {
        return None;
    }
    let toggled = !bit(&click.block, click.state, TOGGLE);
    let toggled = StateValue::Byte(u8::from(toggled));
    set_state(world, click.pos, TOGGLE, toggled);
    ring(world, click.pos, hit);
    Some(false)
}

/// What a ring of the bell at `pos` shows and plays. The stored actor stays at
/// rest, so a player who loads the chunk later does not see it swing.
fn ring(world: &mut World, pos: IVec3, direction: i32) {
    crate::entity::mob::village::alarm::bell_rang(world, pos);
    sound(world, pos.as_dvec3(), "block.bell.hit", -1);
    at_block(world, pos, GameEvent::BlockChange, None);
    let Some(mut actor) = actor(world, pos, TEMPLATE) else {
        return;
    };
    for (key, value) in [
        ("Direction", block_actors::int(direction)),
        ("Ringing", block_actors::byte(1)),
        ("Ticks", block_actors::int(0)),
    ] {
        actor.0.insert(key.to_owned(), value);
    }
    if let Ok(ringing) = BlockEntity::from_bedrock_compound(actor) {
        block_actors::broadcast(world, pos, &block_actors::data_packet(pos, &ringing), None);
    }
}

/// Power, or a raid that begins, rings the bell at `pos`.
pub(crate) fn ring_powered(world: &mut World, pos: IVec3) {
    if let Some((block, state)) = at(world, pos) {
        ring(world, pos, int(&block, state, DIRECTION));
    }
}
