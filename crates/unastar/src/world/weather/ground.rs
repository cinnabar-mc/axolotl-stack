//! What the weather does to the ground: water freezes and snow settles in the
//! cold, rain and snow fill cauldrons, block light melts ice and snow, and
//! thunderstorms strike ([`super::lightning`]).
//!
//! Every tick a ticking chunk has one random column looked at with chance
//! 1 in [`COLUMN_ROLL`]: at the lowest open position of the column, the block
//! rain lands on may freeze or fill, and snow may settle on it. The cost is a
//! roll per ticking chunk and a column walk for a sixteenth of them.
//!
//! How deep snow gets is the biome's `snow_accumulation` and what it settles
//! on is measured (`minecraft:snow_layer/down` in `support_holders.json`).
//! The rates and light limits are provisional: Java Edition's.

use bevy_ecs::prelude::*;
use glam::IVec3;
use rand::Rng;

use super::cycle::WeatherRandom;
use super::lightning;
use super::sky::{self, Precipitation};
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockId, LiquidKind, StateValue};
use crate::server::game::block_update::support::{Face, holds};
use crate::server::game::blocks::set_block;
use crate::server::game::liquids::evaporate::melted_ice;
use crate::world::ecs::{ChunkPosition, ChunkStateFlags};
use crate::world::light::block_light;

/// A ticking chunk gets one column looked at in this many ticks on average.
const COLUMN_ROLL: u32 = 16;
/// In a thunderstorm a ticking chunk is struck once in this many ticks on
/// average.
const STRIKE_ROLL: u32 = 100_000;
/// Water freezes and snow settles in less block light than this.
const SETTLE_LIGHT: u8 = 10;
/// Ice and snow melt in more block light than this; ice counts the light it
/// takes itself.
const MELT_LIGHT: u8 = 11;
/// How often a look at a cauldron raises it, in rain and in snow.
const RAIN_FILLS: f64 = 0.05;
const SNOW_FILLS: f64 = 0.1;
/// A full cauldron's `fill_level`.
const FULL_CAULDRON: i32 = 6;
/// The most layers a snow layer block has.
const MOST_LAYERS: f32 = 8.0;
const HEIGHT: &str = "height";
const FILL_LEVEL: &str = "fill_level";
const CAULDRON_LIQUID: &str = "cauldron_liquid";

const SIDES: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];

/// System (exclusive: edits chunks): the weather's work on the ground, none
/// where there is no sky.
pub fn tick_ground(world: &mut World) {
    if !crate::dimension::rules(world).sky {
        return;
    }
    crate::world::ecs::by_itself(world, weather_the_ground);
}

fn weather_the_ground(world: &mut World) {
    let (levels, now) = super::levels(world);
    let storm = levels.lightning_strikes(now);
    world.init_resource::<WeatherRandom>();
    world.resource_scope(|world, mut random: Mut<WeatherRandom>| {
        let rng = &mut random.0;
        let (mut columns, mut strikes) = (Vec::new(), Vec::new());
        let mut chunks = world.query::<(&ChunkPosition, &ChunkStateFlags)>();
        for (position, flags) in chunks.iter(world) {
            if !flags.is_ticking() {
                continue;
            }
            let mut pick = |out: &mut Vec<(i32, i32)>, one_in: u32| {
                if rng.gen_ratio(1, one_in) {
                    out.push((
                        position.x * 16 + rng.gen_range(0..16),
                        position.z * 16 + rng.gen_range(0..16),
                    ));
                }
            };
            pick(&mut columns, COLUMN_ROLL);
            if storm {
                pick(&mut strikes, STRIKE_ROLL);
            }
        }
        crate::server::game::blocks::together::together(world, |world| {
            for (x, z) in columns {
                tick_column(world, x, z, rng);
            }
        });
        for (x, z) in strikes {
            lightning::strike_near(world, x, z, rng);
        }
    });
}

/// Freeze, snow on and fill the top of the column at `x`, `z`.
fn tick_column(world: &mut World, x: i32, z: i32, rng: &mut impl Rng) {
    let Some(y) = sky::rain_height(world, x, z) else {
        return;
    };
    let open = IVec3::new(x, y, z);
    let ground = open - IVec3::Y;
    freeze(world, ground);
    let Some(falling) = sky::falling_on(world, open) else {
        thin_snow(world, open);
        return;
    };
    if falling == Precipitation::Snow {
        lay_snow(world, open);
    }
    fill_cauldron(world, ground, falling, rng);
}

fn block_id(world: &World, pos: IVec3) -> Option<BlockId> {
    world.registry().block_id(world.block_at(pos)?)
}

fn is_water(world: &World, pos: IVec3, source: bool) -> Option<bool> {
    let liquid = world.registry().liquid_state(world.block_at(pos)?);
    Some(
        liquid.is_some_and(|liquid| {
            liquid.kind == LiquidKind::Water && (!source || liquid.depth == 0)
        }),
    )
}

/// A water source in the cold freezes from the shore: one of its sides is not
/// water.
fn freeze(world: &mut World, pos: IVec3) {
    if is_water(world, pos, true) != Some(true)
        || !SIDES
            .iter()
            .any(|side| is_water(world, pos + *side, false) == Some(false))
    {
        return;
    }
    let cold = sky::biome_at(world, pos)
        .and_then(|biome| biome.climate)
        .is_some_and(|climate| sky::is_cold(&climate, pos.y));
    if cold && block_light(world, pos) < SETTLE_LIGHT {
        set_block(world, pos, BlockId::ICE.0, false);
    }
}

/// The least and the most layers of snow the biome at `pos` has.
fn snow_depth(world: &World, pos: IVec3) -> (i32, i32) {
    let layers = |depth: f32| (depth * 8.0).round().min(MOST_LAYERS) as i32;
    sky::biome_at(world, pos)
        .and_then(|biome| biome.climate?.snow_accumulation)
        .map_or((0, 0), |(least, most)| (layers(least), layers(most)))
}

/// No snow falls on `pos`, in the cold: what a snowfall piled up thins by a layer,
/// down to the least the biome has, one at least. Provisional: the packs name that
/// depth, and nothing says how fast it is reached.
fn thin_snow(world: &mut World, pos: IVec3) {
    let climate = sky::biome_at(world, pos).and_then(|biome| biome.climate);
    if !climate.is_some_and(|climate| climate.rain && sky::is_cold(&climate, pos.y)) {
        return;
    }
    let Some(state) = world.block_at(pos) else {
        return;
    };
    if world.registry().block_id(state) != Some(BlockId::SNOW_LAYER) {
        return;
    }
    let Some(StateValue::Int(height)) = value(world, state, HEIGHT) else {
        return;
    };
    // `height` 0 is one layer.
    if height + 1 > snow_depth(world, pos).0.max(1)
        && let Some(next) = with(world, state, HEIGHT, StateValue::Int(height - 1))
    {
        set_block(world, pos, next, false);
    }
}

/// Snow falls on `pos`: a layer more, up to the biome's accumulation.
fn lay_snow(world: &mut World, pos: IVec3) {
    let (_, most) = snow_depth(world, pos);
    let (Some(state), Some(ground)) = (world.block_at(pos), world.block_at(pos - IVec3::Y)) else {
        return;
    };
    let refuses = |added: &unastar_data::added::Added| !added.facts(ground).rain.takes_snow();
    if block_light(world, pos) >= SETTLE_LIGHT
        || unastar_data::added::of(ground).is_some_and(refuses)
    {
        return;
    }
    let registry = world.registry();
    let layers = match registry.block_id(state) {
        Some(BlockId::AIR) if holds(world, ground, Face::Up, Some("minecraft:snow_layer/down")) => {
            0
        }
        Some(BlockId::SNOW_LAYER) => match value(world, state, HEIGHT) {
            Some(StateValue::Int(height)) => height + 1,
            _ => return,
        },
        _ => return,
    };
    if layers >= most {
        return;
    }
    let snow = BlockId::SNOW_LAYER.0;
    if let Some(next) = with(world, snow, HEIGHT, StateValue::Int(layers)) {
        set_block(world, pos, next, false);
    }
}

/// Rain or snow falls on the block at `pos`: an empty cauldron, or one that
/// holds the same, may gain a level.
fn fill_cauldron(world: &mut World, pos: IVec3, falling: Precipitation, rng: &mut impl Rng) {
    if block_id(world, pos) != Some(BlockId::CAULDRON) {
        return;
    }
    let Some(state) = world.block_at(pos) else {
        return;
    };
    let (chance, liquid) = match falling {
        Precipitation::Rain => (RAIN_FILLS, StateValue::Str("water")),
        Precipitation::Snow => (SNOW_FILLS, StateValue::Str("powder_snow")),
    };
    let Some(StateValue::Int(level)) = value(world, state, FILL_LEVEL) else {
        return;
    };
    let takes = level == 0 || value(world, state, CAULDRON_LIQUID) == Some(liquid);
    if !takes || level >= FULL_CAULDRON || !rng.gen_bool(chance) {
        return;
    }
    if level > 0 && crate::server::game::utility::is_mixed_cauldron(world, pos) {
        return;
    }
    let next = with(world, state, CAULDRON_LIQUID, liquid)
        .and_then(|state| with(world, state, FILL_LEVEL, StateValue::Int(level + 1)));
    if let Some(next) = next {
        set_block(world, pos, next, false);
    }
}

/// A random tick on ice or a snow layer: block light melts it, ice to water
/// where water lasts.
pub(crate) fn melt(world: &mut World, pos: IVec3, state: u32) {
    let light = block_light(world, pos);
    match world.registry().block_id(state) {
        Some(BlockId::SNOW_LAYER) if light > MELT_LIGHT => {
            set_block(world, pos, BlockId::AIR.0, false);
        }
        Some(BlockId::ICE)
            if light > MELT_LIGHT - unastar_data::light::of(state).dampening.min(MELT_LIGHT) =>
        {
            let left = melted_ice(world);
            set_block(world, pos, left.0, false);
        }
        _ => {}
    }
}

fn value(world: &World, state: u32, property: &str) -> Option<StateValue> {
    world
        .registry()
        .get_by_runtime_id(state)?
        .state_value(state, property)
}

fn with(world: &World, state: u32, property: &str, value: StateValue) -> Option<u32> {
    world
        .registry()
        .get_by_runtime_id(state)?
        .with_state_value(state, property, value)
}

#[cfg(test)]
mod tests {
    use super::super::sky::tests::raining;
    use super::*;
    use crate::command::exec::test_support::Harness;
    use crate::ecs::TickCounter;
    use crate::world::chunk::blocks::get_block_id;
    use crate::world::weather::{Weather, set_weather};
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    const COLD: &str = "minecraft:ice_plains";
    const OPEN: IVec3 = IVec3::new(0, 65, 0);

    /// `times` looks at the column of [`OPEN`].
    fn look(h: &mut Harness, times: usize) {
        let mut rng = StdRng::seed_from_u64(3);
        for _ in 0..times {
            tick_column(h.world(), OPEN.x, OPEN.z, &mut rng);
        }
    }

    fn name(h: &mut Harness, pos: IVec3) -> String {
        let world = h.world();
        let state = world.block_at(pos).unwrap();
        let entry = world.registry().get_by_runtime_id(state).unwrap();
        entry.string_id.clone()
    }

    fn int(h: &mut Harness, pos: IVec3, property: &str) -> i32 {
        let state = h.world().block_at(pos).unwrap();
        match value(h.world(), state, property) {
            Some(StateValue::Int(value)) => value,
            other => panic!("{property} is {other:?}"),
        }
    }

    /// Ice plains gather up to 1.0 = 8 layers, plains in the rain none.
    #[test]
    fn snow_piles_up_to_the_biomes_accumulation() {
        let mut h = raining(COLD, &[(64, "minecraft:stone")]);
        look(&mut h, 1);
        assert_eq!(name(&mut h, OPEN), "minecraft:snow_layer");
        assert_eq!(int(&mut h, OPEN, HEIGHT), 0);
        look(&mut h, 20);
        assert_eq!(int(&mut h, OPEN, HEIGHT), 7);

        // The cold taiga's mutation holds one layer (0.125).
        let mut h = raining("minecraft:cold_taiga_mutated", &[(64, "minecraft:stone")]);
        look(&mut h, 20);
        assert_eq!(int(&mut h, OPEN, HEIGHT), 0);

        let mut h = raining("minecraft:plains", &[(64, "minecraft:stone")]);
        look(&mut h, 20);
        assert_eq!(name(&mut h, OPEN), "minecraft:air");
    }

    /// After the snowfall the snow thins to the least its biome has: ice plains
    /// two layers (0.25), the cold taiga's mutation, with none, one.
    #[test]
    fn snow_thins_to_the_biomes_least_after_a_snowfall() {
        for (biome, piled, left) in [(COLD, 7, 1), ("minecraft:cold_taiga_mutated", 0, 0)] {
            let mut h = raining(biome, &[(64, "minecraft:stone")]);
            look(&mut h, 20);
            assert_eq!(int(&mut h, OPEN, HEIGHT), piled);
            set_weather(h.world(), Weather::default());
            h.world().resource_mut::<TickCounter>().current += 100;
            look(&mut h, 1);
            assert_eq!(int(&mut h, OPEN, HEIGHT), (piled - 1).max(left), "{biome}");
            look(&mut h, 20);
            assert_eq!(int(&mut h, OPEN, HEIGHT), left, "{biome}");
        }
    }

    #[test]
    fn water_freezes_from_the_shore_in_the_cold_and_melts_by_a_torch() {
        let water = &[(63, "minecraft:stone"), (64, "minecraft:water")];
        let pond = OPEN - IVec3::Y;
        let mut h = raining("minecraft:plains", water);
        look(&mut h, 1);
        assert_eq!(name(&mut h, pond), "minecraft:water");

        // Water on every loaded side: the middle of a lake stays open.
        let mut h = raining(COLD, water);
        for side in [IVec3::X, IVec3::Z] {
            set_block(h.world(), pond + side, BlockId::WATER.0, false);
        }
        look(&mut h, 1);
        assert_eq!(name(&mut h, pond), "minecraft:water");
        set_block(h.world(), pond + IVec3::X, BlockId::STONE.0, false);
        look(&mut h, 1);
        assert_eq!(name(&mut h, pond), "minecraft:ice");

        let ice = BlockId::ICE.0;
        melt(h.world(), pond, ice);
        assert_eq!(name(&mut h, pond), "minecraft:ice", "ice stays in the dark");
        // The torch's 14 is 13 over the ice and 10 in it (ice takes 3).
        set_block(
            h.world(),
            OPEN + IVec3::X,
            get_block_id("minecraft:torch"),
            false,
        );
        melt(h.world(), pond, ice);
        assert_eq!(name(&mut h, pond), "minecraft:water");
        // Nor does it freeze again beside the torch.
        look(&mut h, 5);
        assert_eq!(name(&mut h, pond), "minecraft:water");
    }

    #[test]
    fn a_torch_melts_the_snow_beside_it() {
        let mut h = raining(COLD, &[(64, "minecraft:stone")]);
        look(&mut h, 1);
        let snow = h.world().block_at(OPEN).unwrap();
        melt(h.world(), OPEN, snow);
        assert_eq!(name(&mut h, OPEN), "minecraft:snow_layer");
        set_block(h.world(), OPEN + IVec3::X, BlockId::GLOWSTONE.0, false);
        melt(h.world(), OPEN, snow);
        assert_eq!(name(&mut h, OPEN), "minecraft:air");
        look(&mut h, 5);
        assert_eq!(name(&mut h, OPEN), "minecraft:air", "too bright to settle");
    }

    /// The running random tick system hands ice, fire and farmland what the
    /// weather and the light do to them.
    #[test]
    fn random_ticks_reach_ice_fire_and_farmland() {
        use crate::server::game::chunk_work::tick_chunks;
        use crate::server::game::random_ticks::RandomTickRandom;
        let mut h = raining("minecraft:plains", &[(64, "minecraft:farmland")]);
        let op = h.player("Op", true);
        h.run(op, "/gamerule randomtickspeed 2048");
        let world = h.world();
        world.insert_resource(RandomTickRandom(StdRng::seed_from_u64(4)));
        // The ice is too far off for its water to wet the farmland.
        let (ice, fire) = (OPEN + IVec3::X * 8, OPEN + IVec3::Z * 6);
        set_block(world, ice, BlockId::ICE.0, false);
        set_block(world, ice + IVec3::X, BlockId::GLOWSTONE.0, false);
        // The rain falls on the farmland, not on this fire.
        set_block(world, fire + IVec3::Y * 9, BlockId::STONE.0, false);
        // Fire has turns in these ticks too: here it does not go out.
        set_block(world, fire - IVec3::Y, BlockId::NETHERRACK.0, false);
        set_block(world, fire, BlockId::FIRE.0, false);
        world.insert_resource(crate::server::game::fire::FireTicks::default());
        let chunk = world
            .resource::<crate::world::ecs::ChunkManager>()
            .get_by_coords(0, 0)
            .unwrap();
        let mut flags = ChunkStateFlags::default();
        flags.set_ticking(true);
        // The harness's chunk has no position of its own; random ticks go by it.
        let position = crate::world::ecs::ChunkPosition::new(0, 0);
        world.entity_mut(chunk).insert((position, flags));
        for _ in 0..20 {
            tick_chunks(world);
        }
        assert!(
            world
                .resource::<crate::server::game::fire::FireTicks>()
                .is_waiting(fire)
        );
        assert_eq!(name(&mut h, ice), "minecraft:water");
        assert_eq!(int(&mut h, OPEN - IVec3::Y, "moisturized_amount"), 7);
    }

    #[test]
    fn rain_and_snow_fill_a_cauldron_with_their_own() {
        let cauldron = OPEN - IVec3::Y;
        for (biome, liquid) in [("minecraft:plains", "water"), (COLD, "powder_snow")] {
            let mut h = raining(biome, &[(64, "minecraft:cauldron")]);
            look(&mut h, 2000);
            assert_eq!(int(&mut h, cauldron, FILL_LEVEL), FULL_CAULDRON, "{biome}");
            let state = h.world().block_at(cauldron).unwrap();
            assert_eq!(
                value(h.world(), state, CAULDRON_LIQUID),
                Some(StateValue::Str(liquid)),
                "{biome}"
            );
        }
        // Under glass it stays empty, and lava takes no rain.
        let covered = &[(64, "minecraft:cauldron"), (70, "minecraft:glass")];
        let mut h = raining("minecraft:plains", covered);
        look(&mut h, 2000);
        assert_eq!(int(&mut h, cauldron, FILL_LEVEL), 0);
        let mut h = raining("minecraft:plains", &[(64, "minecraft:cauldron")]);
        let state = h.world().block_at(cauldron).unwrap();
        let lava = with(h.world(), state, CAULDRON_LIQUID, StateValue::Str("lava"))
            .and_then(|state| with(h.world(), state, FILL_LEVEL, StateValue::Int(3)))
            .unwrap();
        set_block(h.world(), cauldron, lava, false);
        look(&mut h, 2000);
        assert_eq!(h.world().block_at(cauldron), Some(lava));
    }
}
