//! The turtle helmet's Water Breathing: while its wearer's eyes are out of
//! the water it has the effect at its full [`DURATION_TICKS`], so a dive
//! starts with ten seconds of air before the supply drops.
//!
//! Unmeasured (Minecraft Wiki "Turtle Shell"). The effect is given again once
//! [`REFRESH_TICKS`] of it have run rather than every tick, so a wearer on
//! land costs its client one `MobEffect` a second; a dive can so start up to
//! that much short.

use bevy_ecs::prelude::*;

use crate::entity::components::{ActiveEffect, ArmourInventory, EffectType, Effects, Position};
use crate::entity::mob::events::under_water_at;

const TURTLE_HELMET: &str = "minecraft:turtle_helmet";
/// Ticks of Water Breathing the helmet gives.
pub const DURATION_TICKS: u32 = 200;
/// Ticks that run before it is given again.
pub const REFRESH_TICKS: u32 = 20;

/// Give `player` the helmet's effect if it wears one above water and has no
/// longer Water Breathing.
pub(super) fn refresh(world: &mut World, player: Entity) {
    let worn = world
        .get::<ArmourInventory>(player)
        .is_some_and(|armour| armour.helmet().item_id() == TURTLE_HELMET);
    if !worn {
        return;
    }
    let above_water = world
        .get::<Position>(player)
        .and_then(|eyes| under_water_at(world, eyes.0))
        .is_some_and(|under| !under);
    let lasts = world
        .get::<Effects>(player)
        .and_then(|effects| effects.get(EffectType::WATER_BREATHING))
        .is_some_and(|effect| {
            effect.infinite
                || effect.level > 0
                || effect.duration_ticks > DURATION_TICKS - REFRESH_TICKS
        });
    if above_water && !lasts {
        crate::entity::effects::give(
            world,
            player,
            EffectType::WATER_BREATHING,
            ActiveEffect::new(0, DURATION_TICKS),
        );
    }
}
