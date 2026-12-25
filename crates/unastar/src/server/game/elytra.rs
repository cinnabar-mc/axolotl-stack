//! The elytra: who may glide, and what gliding costs it.
//!
//! The client simulates the glide's movement; the server decides whether
//! the player glides. Measured on BDS 1.26.51 (`tools/bds-sweep/scripts/
//! elytra-2.txt` and `elytra-3.txt`, replayed by `elytra/tests.rs`):
//! - A press of the jump key in the air opens an elytra in the chest slot and
//!   the next closes it; `StartGliding` and `StopGliding` do nothing. The
//!   server's copy of the player follows the key
//!   (`unastar_rules::movement`). Without an elytra with more than 1
//!   durability left there is no glide.
//! - Gliding wears the elytra by 1 every 20 ticks of the server, the one that opens
//!   it counted: glides of 10, 19, 21, 39, 41 and 100 ticks cost 0, 1, 1, 1, 2 and 5.
//! - The wear that leaves 1 durability ends the glide, before the input of its tick
//!   moves the player: elytra with 2, 3, 4 and 12 left glide for 19, 39, 59 and 219
//!   inputs (`worn_*` of `tools/movement-diff/corpus-glide.json`).
//! - Closing the elytra starts the 20 ticks anew: glides of 15 inputs with 2 or 3
//!   between them never wear it (`corpus-elytra.json`).
//! - No slot update is sent while gliding: `PlayerArmorDamage` has the new
//!   damage (Unbreaking sweep), and the chest slot shows it at the next
//!   inventory resync.
//! - Creative players do not wear it.

use bevy_ecs::prelude::*;

use crate::entity::components::{ArmourInventory, GameMode, PlayerState};
use crate::entity::player_life::authority::{Elytra, PlayerMotion};
use crate::item::ItemStack;
use crate::server::game::durability::{max_durability, send_armour_damage, wear};

/// The armour slot of the chest.
const CHEST: usize = 1;
const ELYTRA: &str = "minecraft:elytra";
/// Gliding ticks per point of wear.
pub const WEAR_INTERVAL: u32 = 20;

/// Ticks a player has been gliding, the one that opened its elytra counted.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct GlideTicks(pub u32);

/// Durability `stack` has left, if it is an elytra.
fn elytra_left(stack: &ItemStack) -> Option<i32> {
    if stack.item_id() != ELYTRA {
        return None;
    }
    let max = stack.item().map(max_durability)?;
    Some(max - crate::item::enchant::durability_damage(stack))
}

/// Whether `stack` lets its wearer glide.
pub fn can_glide_with(stack: &ItemStack) -> bool {
    elytra_left(stack).is_some_and(|left| left > 1)
}

/// The elytra in the chest slot of `armour`, as the movement simulation asks for it.
pub fn worn_elytra(armour: &ArmourInventory) -> Elytra {
    let chest = armour.chestplate();
    if can_glide_with(chest) {
        Elytra::Fit
    } else if chest.item_id() == ELYTRA {
        Elytra::WornOut
    } else {
        Elytra::None
    }
}

/// What [`tick_gliding`] reads of every player.
pub type Gliders = (
    Entity,
    &'static PlayerState,
    Option<&'static mut PlayerMotion>,
);

/// Exclusive system, before movement: gliding players without a usable
/// elytra stop, and every 20th gliding tick wears the elytra, which ends the glide
/// when that leaves 1 durability. A glide that ended, though the same tick's next input
/// began another, starts the count anew.
pub fn tick_gliding(world: &mut World, players: &mut QueryState<Gliders>) {
    let gliding: Vec<(Entity, bool, bool)> = players
        .iter_mut(world)
        .map(|(player, state, motion)| {
            let closed = motion.is_some_and(|mut motion| motion.take_closed());
            (player, state.gliding, closed)
        })
        .collect();
    for (player, is_gliding, closed) in gliding {
        if closed || !is_gliding {
            world.entity_mut(player).remove::<GlideTicks>();
        }
        if !is_gliding {
            continue;
        }
        let chest = world
            .get::<ArmourInventory>(player)
            .map(|armour| armour.chestplate().clone())
            .unwrap_or_else(ItemStack::empty);
        if !can_glide_with(&chest) {
            stop(world, player);
            continue;
        }
        // The tick before this one opened it if there is no count yet.
        let ticks = glide_ticks(world, player).max(1) + 1;
        world.entity_mut(player).insert(GlideTicks(ticks));
        if !ticks.is_multiple_of(WEAR_INTERVAL) {
            continue;
        }
        if world.get::<GameMode>(player) == Some(&GameMode::Creative) {
            continue;
        }
        let worn = wear(
            &chest,
            1,
            &mut world
                .get_resource_or_init::<crate::entity::EntityRandom>()
                .0,
        );
        if let Some(worn) = worn {
            let used_up = !can_glide_with(&worn);
            let damage = crate::item::enchant::durability_damage(&worn);
            if let Some(mut armour) = world.get_mut::<ArmourInventory>(player) {
                let _ = armour.set_chestplate(worn);
            }
            send_armour_damage(world, player, &[(CHEST, damage)]);
            if used_up {
                stop(world, player);
            }
        }
    }
}

fn glide_ticks(world: &World, player: Entity) -> u32 {
    world.get::<GlideTicks>(player).map_or(0, |ticks| ticks.0)
}

/// The player glides no more, and neither does the server's copy of it, which would
/// say otherwise at the next input.
fn stop(world: &mut World, player: Entity) {
    if let Some(mut motion) = world.get_mut::<PlayerMotion>(player) {
        motion.end_glide();
    }
    if let Some(mut state) = world.get_mut::<PlayerState>(player) {
        state.gliding = false;
    }
    world.entity_mut(player).remove::<GlideTicks>();
}

#[cfg(test)]
mod tests;
