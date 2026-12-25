//! Bells ring when a player hits the right side or power reaches them.
//!
//! Captured on a standing bell: its two broad faces ring and its narrow ones
//! do not; `toggle_bit` flips, `block.bell.hit` plays at the block's corner,
//! and the viewers get the actor with `Ringing` 1 and the direction of the
//! face that was hit (0 south, 1 west, 2 north, 3 east). A lever rings a bell
//! four ticks after it flips, in the bell's own direction.
//!
//! A bell on a wall rings from its other two sides and a hanging one from all
//! four (public reference, minecraft.wiki "Bell").

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::{Click, Due, Kind, actor, at, bit, int, schedule, set_state, sound};
use crate::registry::block::StateValue;
use crate::server::game::block_actors;
use crate::world::block_entity::BlockEntity;

const TEMPLATE: &str = "minecraft:bell";
const TOGGLE: &str = "toggle_bit";
const DIRECTION: &str = "direction";
/// Ticks from the circuit update that powers a bell to its ring.
const POWER_TICKS: u64 = 2;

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
    let hit = direction_of(click.face)?;
    let broad = (hit - click.int(DIRECTION)) % 2 == 0;
    let rings = match click.block.state_value(click.state, "attachment") {
        Some(StateValue::Str("hanging")) => true,
        Some(StateValue::Str("standing")) => broad,
        _ => !broad,
    };
    rings.then(|| ring(world, click.pos, hit))?;
    Some(false)
}

/// Ring the bell at `pos`. The stored actor stays at rest, so a player who
/// loads the chunk later does not see it swing.
fn ring(world: &mut World, pos: IVec3, direction: i32) {
    let Some((block, state)) = at(world, pos) else {
        return;
    };
    let toggled = !bit(&block, state, TOGGLE);
    set_state(world, pos, TOGGLE, StateValue::Byte(u8::from(toggled)));
    sound(world, pos.as_dvec3(), "block.bell.hit", -1);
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

/// Power reached the bell at `pos`.
pub(crate) fn powered(world: &mut World, pos: IVec3) {
    schedule(world, pos, POWER_TICKS, Due::BellRings);
}

pub(super) fn ring_by_power(world: &mut World, pos: IVec3) {
    if let Some((block, state)) = at(world, pos)
        && Kind::of(&block) == Some(Kind::Bell)
    {
        let direction = int(&block, state, DIRECTION);
        ring(world, pos, direction);
    }
}
