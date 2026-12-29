//! What falls on a position: the one answer for everything that asks whether
//! it is rained on (mobs, players, fire, farmland, cauldrons, lightning).
//!
//! Rain falls on a position while the rain level is high enough
//! ([`WeatherLevels::rain_falls`](super::WeatherLevels::rain_falls)), no
//! block at or above it stops rain ([`unastar_data::fire::stops_rain`], the
//! native `blocksPrecipitation`), and its biome has rain (the native `rain`).
//! In the cold it is snow. Measured on BDS 1.26.51 only in the open on plains; the rest
//! is provisional (`world.weather` in `docs/parity`).

use bevy_ecs::prelude::World;
use glam::IVec3;
use unastar_data::biomes::{BiomeClimate, BiomeData};

use crate::entity::systems::physics::chunk_layer;
use crate::world::chunk::MIN_Y;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};

/// Water freezes and snow falls below this temperature, in the world
/// generator too.
pub const FREEZE_TEMPERATURE: f32 = 0.15;
/// The temperature drops with every block above this height.
pub const COOLING_START_Y: i32 = 80;
/// How much it drops per block.
pub const COOLING_PER_BLOCK: f32 = 0.05 / 40.0;

/// What falls from the sky.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Precipitation {
    Rain,
    Snow,
}

fn chunk(world: &World, pos: IVec3) -> Option<&ChunkData> {
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    world.get::<ChunkData>(
        world
            .get_resource::<ChunkManager>()?
            .get_by_coords(cx, cz)?,
    )
}

/// The biome at `pos`; `None` where nothing is loaded.
pub fn biome_at(world: &World, pos: IVec3) -> Option<&'static BiomeData> {
    let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
    let id = chunk(world, pos)?.inner.biome_at(x, y, z)?;
    unastar_data::biomes::vanilla()
        .iter()
        .find(|row| row.id == id)
}

/// The temperature at height `y` of a biome. BDS 1.26.71 melts snow golems in a
/// savanna up to 238 or 246 and lets them lay snow in a jungle from 194 up, where
/// this says 239 and 193 (`mob/testdata/bds-1.26.71-golems.json`): the rest is a
/// noise this leaves out. In its flat worlds it cools from about 20 up.
pub fn temperature(climate: &BiomeClimate, y: i32) -> f32 {
    let above = (y - COOLING_START_Y).max(0) as f32;
    climate.temperature - above * COOLING_PER_BLOCK
}

/// Whether it is cold enough at height `y` of a biome for snow and ice.
pub fn is_cold(climate: &BiomeClimate, y: i32) -> bool {
    temperature(climate, y) < FREEZE_TEMPERATURE
}

/// The lowest position of the column at `x`, `z` with nothing above it that
/// stops rain: right above what the rain lands on. `None` where nothing is
/// loaded.
pub fn rain_height(world: &World, x: i32, z: i32) -> Option<i32> {
    let chunk = chunk(world, IVec3::new(x, 0, z))?;
    let (lx, _, lz) = world_to_local_coords(x, 0, z);
    let top = i32::from(chunk.inner.height_map().at(lx, lz));
    let cover = (MIN_Y..top)
        .rev()
        .find(|y| unastar_data::fire::stops_rain(chunk_layer(chunk, IVec3::new(x, *y, z), 0)));
    Some(cover.map_or(MIN_Y, |y| y + 1))
}

/// Whether nothing at or above `pos` stops rain. Never where there is no sky.
pub fn open_to_sky(world: &World, pos: IVec3) -> bool {
    crate::dimension::rules(world).sky
        && rain_height(world, pos.x, pos.z).is_some_and(|height| height <= pos.y)
}

/// What falls at `pos` when it rains, whatever is above it: nothing where
/// there is no sky.
pub fn climate_at(world: &World, pos: IVec3) -> Option<Precipitation> {
    if !crate::dimension::rules(world).sky {
        return None;
    }
    let climate = biome_at(world, pos)?.climate?;
    climate.rain.then(|| {
        if is_cold(&climate, pos.y) {
            Precipitation::Snow
        } else {
            Precipitation::Rain
        }
    })
}

/// What falls on `pos` now.
pub fn falling_on(world: &World, pos: IVec3) -> Option<Precipitation> {
    let (levels, now) = super::levels(world);
    if !levels.rain_falls(now) || !open_to_sky(world, pos) {
        return None;
    }
    climate_at(world, pos)
}

/// Whether a thunderstorm is over `pos`, whatever covers it: it thunders, and
/// the biome there is one it rains or snows in.
pub fn storm_over(world: &World, pos: IVec3) -> bool {
    let (levels, now) = super::levels(world);
    levels.lightning_strikes(now) && climate_at(world, pos).is_some()
}

/// Whether rain falls on `pos` now.
pub fn rains_on(world: &World, pos: IVec3) -> bool {
    falling_on(world, pos) == Some(Precipitation::Rain)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::command::exec::test_support::Harness;
    use crate::ecs::TickCounter;
    use crate::world::weather::{Weather, WeatherState, set_weather};

    /// The harness chunk raining in `biome`, with `blocks` over the origin.
    pub(crate) fn raining(biome: &str, blocks: &[(i32, &str)]) -> Harness {
        let mut h = Harness::new();
        let world = h.world();
        let chunk = world
            .resource::<ChunkManager>()
            .get_by_coords(0, 0)
            .expect("the harness chunk");
        let mut data = world.get_mut::<ChunkData>(chunk).unwrap();
        data.inner
            .set_biome(unastar_data::biomes::get(biome).expect(biome).id);
        for (y, name) in blocks {
            let state = crate::world::chunk::blocks::get_block_id(name);
            data.inner.set_block(0, *y as i16, 0, state);
        }
        set_weather(world, Weather::lasting(WeatherState::Rain, 12_000));
        world.resource_mut::<TickCounter>().current += 100;
        h
    }

    #[test]
    fn rain_needs_open_sky_and_a_biome_with_rain() {
        const PLAINS: &str = "minecraft:plains";
        let at = |y| IVec3::new(0, y, 0);
        let falling = |biome: &str, blocks: &[(i32, &str)], y| {
            falling_on(raining(biome, blocks).world(), at(y))
        };
        let rain = Some(Precipitation::Rain);
        assert_eq!(falling(PLAINS, &[(64, "minecraft:stone")], 65), rain);
        for cover in ["minecraft:glass", "minecraft:oak_leaves"] {
            assert_eq!(falling(PLAINS, &[(70, cover)], 65), None, "{cover}");
        }
        // A plant or a carpet overhead keeps nothing dry.
        for open in ["minecraft:short_grass", "minecraft:white_carpet"] {
            assert_eq!(falling(PLAINS, &[(70, open)], 65), rain, "{open}");
        }
        assert_eq!(falling("minecraft:desert", &[], 65), None);
        assert_eq!(
            falling("minecraft:ice_plains", &[], 65),
            Some(Precipitation::Snow)
        );
        // Extreme hills (0.2) cool down to snow 40 blocks above y 80.
        assert_eq!(falling("minecraft:extreme_hills", &[], 119), rain);
        assert_eq!(
            falling("minecraft:extreme_hills", &[], 121),
            Some(Precipitation::Snow)
        );
    }

    #[test]
    fn nothing_falls_in_clear_weather_or_where_nothing_is_loaded() {
        let mut h = raining("minecraft:plains", &[]);
        assert!(rains_on(h.world(), IVec3::new(0, 65, 0)));
        assert!(!rains_on(h.world(), IVec3::new(1000, 65, 0)));
        set_weather(h.world(), Weather::default());
        h.world().resource_mut::<TickCounter>().current += 100;
        assert!(!rains_on(h.world(), IVec3::new(0, 65, 0)));
    }
}
