//! `minecraft:block_sensor`: a player breaking a listed block within
//! `sensor_radius` of a mob fires that entry's event on it, with the player
//! as `other`; the piglin guards gold and chests this way. Mobs are looked
//! up when a block breaks, not every tick.
//!
//! Only players' own breaks are sensed. Whether BDS also counts explosions,
//! pistons and commands, and where on the mob it measures from (its feet
//! here), is not measured.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use crate::entity::components::Position;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::{BlockSensorConfig, SelfEvent};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::state::Dead;

/// `player` broke the block `broken` at `pos`.
pub fn broken_by_player(world: &mut World, player: Entity, pos: IVec3, broken: u32) {
    let centre = pos.as_dvec3() + DVec3::splat(0.5);
    let mut sensors = world
        .query_filtered::<(Entity, &Position, &BlockSensorConfig), (With<MobKind>, Without<Dead>)>(
        );
    let sensed: Vec<(Entity, SelfEvent)> = sensors
        .iter(world)
        .filter(|(_, feet, config)| {
            feet.0.distance_squared(centre) <= config.radius * config.radius
        })
        .flat_map(|(mob, _, config)| {
            config
                .on_break
                .iter()
                .filter(move |entry| {
                    entry
                        .blocks
                        .iter()
                        .any(|&(min, max)| (min..=max).contains(&broken))
                })
                .map(move |entry| (mob, entry.event.clone()))
        })
        .collect();
    for (mob, event) in sensed {
        fire_named(world, mob, &event, Some(player), "block_sensor");
    }
}
