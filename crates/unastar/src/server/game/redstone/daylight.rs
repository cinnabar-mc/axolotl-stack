//! Daylight detectors: once a second one stores the light the sky gives it, by
//! the height of the sun, or, inverted, what is missing of it.
//!
//! A detector waits for its next look with a scheduled block tick; one whose
//! wait a restart forgot goes on at a random tick or a change beside it.
//!
//! Not measured on BDS 1.26.51: the formula is Java Edition's, whose table the
//! Minecraft Wiki gives for Bedrock with borders that differ by a tick.

use bevy_ecs::prelude::World;
use glam::IVec3;

use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::blocks::write_block;
use crate::server::game::scheduled::{is_scheduled, schedule};
use crate::world::clock::{sky_darken, time_of_day};
use crate::world::rules::WorldTime;

/// Ticks between two looks.
const EVERY: u64 = 20;
const SIGNAL: &str = "redstone_signal";

/// What a detector in sky light `light` (darkened by hour and weather) stores
/// at `time`.
fn reading(inverted: bool, light: u8, time: WorldTime) -> u8 {
    if inverted {
        return 15 - light.min(15);
    }
    if light == 0 {
        return 0;
    }
    let angle = time_of_day(time, 0.0) * std::f32::consts::TAU;
    let noon = if angle < std::f32::consts::PI {
        0.0
    } else {
        std::f32::consts::TAU
    };
    let angle = angle + (noon - angle) * 0.2;
    (f32::from(light) * angle.cos()).round().clamp(0.0, 15.0) as u8
}

pub(crate) fn is_detector(entry: &BlockEntry) -> bool {
    matches!(
        entry.block_id(),
        BlockId::DAYLIGHT_DETECTOR | BlockId::DAYLIGHT_DETECTOR_INVERTED
    )
}

/// `state` of `entry` at `pos` with the light it has now.
fn read(world: &World, pos: IVec3, entry: &BlockEntry, state: u32) -> u32 {
    let light = crate::world::light::sky_light(world, pos).saturating_sub(sky_darken(world));
    let time = world
        .get_resource::<WorldTime>()
        .copied()
        .unwrap_or(WorldTime::at(0));
    let inverted = entry.block_id() == BlockId::DAYLIGHT_DETECTOR_INVERTED;
    let signal = i32::from(reading(inverted, light, time));
    entry
        .with_state_value(state, SIGNAL, StateValue::Int(signal))
        .unwrap_or(state)
}

/// A detector at `pos` looks in the next tick, whatever look it waits for: one
/// that a block was set over reads that within four (BDS 1.26.51).
pub(crate) fn wake(world: &mut World, pos: IVec3) {
    let there = world.block_at(pos).is_some_and(|state| {
        world
            .registry()
            .get_by_runtime_id(state)
            .is_some_and(is_detector)
    });
    if there {
        schedule(world, pos, 1);
    }
}

/// The look due at `pos`, where `state` of `entry` stands. Whether it is a
/// detector.
pub(crate) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    if !is_detector(entry) {
        return false;
    }
    // One look goes on, however many asked for it.
    if !is_scheduled(world, pos) {
        schedule(world, pos, EVERY);
    }
    let next = read(world, pos, entry, state);
    if next != state {
        write_block(world, pos, next, false);
        crate::server::game::block_update::world_changed(world, pos, false);
    }
    true
}

/// A click turns a detector into its other kind, which looks at once. Whether
/// `entry` at `pos` is one.
pub(crate) fn turned(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    let other = match entry.block_id() {
        BlockId::DAYLIGHT_DETECTOR => BlockId::DAYLIGHT_DETECTOR_INVERTED,
        BlockId::DAYLIGHT_DETECTOR_INVERTED => BlockId::DAYLIGHT_DETECTOR,
        _ => return false,
    };
    let Some(other) = world.registry().get(other.0).cloned() else {
        return false;
    };
    let next = read(world, pos, &other, other.state_like(entry, state));
    crate::server::game::blocks::set_block(world, pos, next, false);
    crate::server::game::vibration::at_block(
        world,
        pos,
        crate::server::game::vibration::GameEvent::BlockChange,
        None,
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Minecraft Wiki's table for a clear sky: 15 around noon from tick
    /// 4295 to 7705, nothing at midnight.
    #[test]
    fn detectors_follow_the_sun() {
        let reading =
            |inverted, light, ticks| super::reading(inverted, light, WorldTime::at(ticks));
        for time in [4_400, 6_000, 7_600] {
            assert_eq!(reading(false, 15, time), 15, "{time}");
        }
        for time in [4_100, 7_900] {
            assert_eq!(reading(false, 15, time), 14, "{time}");
        }
        assert_eq!(reading(false, 4, 18_000), 0);
        assert_eq!(reading(true, 4, 18_000), 11);
        assert_eq!(reading(true, 15, 6_000), 0);
        assert_eq!(reading(false, 0, 6_000), 0);
    }
}
