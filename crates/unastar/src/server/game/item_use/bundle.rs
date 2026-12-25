//! Emptying a held bundle: a use throws the stack that went in last.
//!
//! After public references, not a capture: that one use throws one stack, all of
//! it, and that holding the button throws no more (the client does not say
//! reliably when it lets go).

use bevy_ecs::prelude::*;
use glam::DVec3;

use crate::entity::components::Position;
use crate::entity::mob::net::sound::play_level_sound;
use crate::item::{ItemStack, bundle};
use crate::server::game::inventory::{can_throw, throw};
use crate::server::game::types::{BlockRegistryResource, ItemRegistryResource};

const SOUND: &str = "bundle.drop_contents";

/// `player` uses the bundle `stack` in its hotbar `slot`. One that is empty, or
/// has something unreadable in it, does nothing.
pub(super) fn empty(world: &mut World, player: Entity, slot: u8, stack: &ItemStack) {
    let items = world.resource::<ItemRegistryResource>().0.clone();
    let blocks = world.resource::<BlockRegistryResource>().0.clone();
    let Some(mut inside) = bundle::contents(stack, &items, &blocks) else {
        return;
    };
    let last = inside.iter().rposition(|held| !held.is_empty());
    let eyes = world.get::<Position>(player).map(|position| position.0);
    let (Some(last), Some(eyes), true) = (last, eyes, can_throw(world, player)) else {
        return;
    };
    let thrown = std::mem::take(&mut inside[last]).into_slot();
    let Some(left) = bundle::with_contents(stack, &inside) else {
        return;
    };
    super::set_slot(world, player, slot, left);
    throw(world, player, Some(eyes), vec![thrown]);
    play_level_sound(world, Some(player), eyes - DVec3::Y * 0.1, SOUND, -1);
}
