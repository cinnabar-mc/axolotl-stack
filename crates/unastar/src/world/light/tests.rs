use std::collections::VecDeque;

use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

use super::*;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::{GameServer, ServerConfig};
use crate::storage::ChunkColumn;
use crate::world::chunk::blocks;
use crate::world::ecs::ChunkPosition;
use crate::world::ecs::manager::chunk_entity_components;
use crate::world::rules::WorldTime;

pub(super) type Chunks = HashMap<(i32, i32), ChunkData>;

const TORCH: u8 = 14;
pub(super) const FACES: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

pub(super) fn id(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(name)
        .expect(name)
}

/// `state` with `property` set to `value`.
fn with(state: u32, property: &str, value: StateValue) -> u32 {
    BlockRegistry::vanilla()
        .get_by_runtime_id(state)
        .and_then(|block| block.with_state_value(state, property, value))
        .expect(property)
}

/// Empty columns `-1..=1` on both axes.
pub(super) fn nine_columns() -> Chunks {
    (-1..=1)
        .flat_map(|x| (-1..=1).map(move |z| (x, z)))
        .map(|(x, z)| ((x, z), ChunkData::new(Chunk::new(x, z))))
        .collect()
}

pub(super) fn put(chunks: &mut Chunks, pos: IVec3, state: u32) {
    put_layers(chunks, pos, state, None);
}

fn put_layers(chunks: &mut Chunks, pos: IVec3, state: u32, under: Option<u32>) {
    chunks
        .get_mut(&(pos.x >> 4, pos.z >> 4))
        .expect("a loaded column")
        .inner
        .set_block_layers(
            (pos.x & 15) as u8,
            pos.y as i16,
            (pos.z & 15) as u8,
            state,
            under,
        )
        .expect("a position in the world");
}

/// The light at `pos` from torches at `torches` through open air.
fn through_air(pos: IVec3, torches: &[IVec3]) -> u8 {
    torches
        .iter()
        .map(|torch| TORCH.saturating_sub((pos - torch).abs().element_sum().min(15) as u8))
        .max()
        .unwrap_or(0)
}

/// Every cell up to 15 blocks from `middle` on each axis has the open-air
/// light of `torches`.
fn assert_through_air(
    field: &mut LightField,
    chunks: &Chunks,
    middle: IVec3,
    torches: &[IVec3],
    case: &str,
) {
    for x in (-15..=15).step_by(2) {
        for y in -15..=15 {
            for z in -15..=15 {
                let pos = middle + IVec3::new(x + (y + z) % 2, y, z);
                let expected = if chunks.contains_key(&(pos.x >> 4, pos.z >> 4)) {
                    through_air(pos, torches)
                } else {
                    0
                };
                assert_eq!(field.level(chunks, pos), expected, "{case}: {pos}");
            }
        }
    }
}

#[test]
fn a_torch_lights_the_air_around_it_until_it_goes() {
    let mut chunks = nine_columns();
    let mut field = LightField::default();
    let (first, second) = (IVec3::new(4, 64, 4), IVec3::new(10, 66, 6));
    let steps: [(IVec3, &str, &[IVec3]); 4] = [
        (first, "minecraft:torch", &[first]),
        (second, "minecraft:torch", &[first, second]),
        (first, "minecraft:air", &[second]),
        (second, "minecraft:air", &[]),
    ];
    for (pos, block, torches) in steps {
        put(&mut chunks, pos, id(block));
        assert_through_air(&mut field, &chunks, first, torches, block);
    }
}

#[test]
fn opaque_blocks_stop_light_and_others_dampen_it() {
    let torch = IVec3::new(8, 64, 8);
    let beside = torch + IVec3::X;
    let behind = torch + IVec3::X * 2;
    let mut chunks = nine_columns();
    let mut field = LightField::default();
    // A torch in a one-block shaft along x: light passes the cell beside it
    // or not at all.
    for face in FACES {
        for along in 0..=3 {
            let pos = torch + IVec3::X * along + face;
            put(&mut chunks, pos, *blocks::STONE);
        }
    }
    put(&mut chunks, torch, id("minecraft:torch"));
    for along in 1..=3 {
        put(&mut chunks, torch + IVec3::X * along, *blocks::AIR);
    }
    let mut check = |state: u32, under: Option<u32>, expected: [u8; 2], case: &str| {
        put_layers(&mut chunks, beside, state, under);
        let found = [beside, behind].map(|pos| field.level(&chunks, pos));
        assert_eq!(found, expected, "{case}");
        assert_eq!(field.level(&chunks, torch + IVec3::Y), 0, "in the wall");
    };
    check(*blocks::AIR, None, [13, 12], "air");
    check(*blocks::STONE, None, [0, 0], "stone");
    check(id("minecraft:glass"), None, [13, 12], "glass");
    check(id("minecraft:oak_leaves"), None, [13, 12], "leaves take 1");
    check(id("minecraft:ice"), None, [11, 10], "ice takes 3");
    check(
        *blocks::AIR,
        Some(id("minecraft:flowing_water")),
        [12, 11],
        "the liquid layer counts",
    );
    check(*blocks::AIR, None, [13, 12], "air again");
}

/// Blocks whose states differ in light: each change of state is followed.
#[test]
fn light_follows_the_state_of_a_block() {
    let mut chunks = nine_columns();
    let mut field = LightField::default();
    let pos = IVec3::new(8, 64, 8);
    let candle = |more: i32, lit: u8| {
        let candle = with(id("minecraft:candle"), "candles", StateValue::Int(more));
        with(candle, "lit", StateValue::Byte(lit))
    };
    for (state, emission) in [
        (candle(0, 0), 0),
        (candle(0, 1), 3),
        (candle(3, 1), 12),
        (candle(3, 0), 0),
        (id("minecraft:furnace"), 0),
        (id("minecraft:lit_furnace"), 13),
        (id("minecraft:lit_redstone_lamp"), 15),
        (id("minecraft:redstone_lamp"), 0),
    ] {
        put(&mut chunks, pos, state);
        assert_eq!(field.level(&chunks, pos), emission, "state {state}");
        assert_eq!(
            field.level(&chunks, pos + IVec3::Z),
            emission.saturating_sub(1),
            "beside state {state}"
        );
    }
}

#[test]
fn light_crosses_the_borders_of_chunks_that_come_and_go() {
    let mut chunks = nine_columns();
    let mut field = LightField::default();
    // In a corner of the middle column and of a sub-chunk.
    let torch = IVec3::new(15, 63, 15);
    put(&mut chunks, torch, id("minecraft:torch"));
    assert_through_air(&mut field, &chunks, torch, &[torch], "all loaded");

    // Light that only came round through a neighbour goes with it.
    let (east, south, corner) = ((1, 0), (0, 1), (1, 1));
    let into_corner = IVec3::new(16, 63, 16);
    let [east_chunk, south_chunk] = [east, south].map(|key| chunks.remove(&key).expect("loaded"));
    assert_eq!(field.level(&chunks, into_corner), 0, "no way round");
    chunks.insert(east, east_chunk);
    assert_eq!(
        field.level(&chunks, into_corner),
        TORCH - 2,
        "round the east"
    );
    chunks.insert(south, south_chunk);
    assert_through_air(&mut field, &chunks, torch, &[torch], "loaded again");

    // The column with the torch goes, and comes back without it.
    chunks.remove(&(0, 0));
    assert_through_air(&mut field, &chunks, torch, &[], "torch unloaded");
    chunks.insert((0, 0), ChunkData::new(Chunk::new(0, 0)));
    assert_through_air(&mut field, &chunks, torch, &[], "without the torch");

    // A column that is away while its neighbour changes, and is not read near
    // until it is back.
    let (far, near) = (IVec3::new(0, 63, 8), IVec3::new(17, 63, 8));
    let lamp = IVec3::new(10, 63, 8);
    put(&mut chunks, lamp, id("minecraft:torch"));
    assert_eq!(field.level(&chunks, near), TORCH - 7);
    let away = chunks.remove(&east).expect("loaded");
    put(&mut chunks, lamp, *blocks::AIR);
    assert_eq!(field.level(&chunks, far), 0);
    chunks.insert(east, away);
    assert_eq!(field.level(&chunks, near), 0, "the light it had is gone");

    // A column replaced between two reads.
    let other = IVec3::new(17, 63, 17);
    let mut replaced = Chunk::new(1, 1);
    replaced.set_block(1, 63, 1, id("minecraft:torch"));
    chunks.insert(corner, ChunkData::new(replaced));
    assert_through_air(&mut field, &chunks, other, &[other], "replaced");

    // Only what is loaded is kept.
    chunks.clear();
    field.forget_unloaded(&chunks);
    assert_eq!(field.stored_bytes(), 0);
}

/// The band of heights the random test writes blocks in, and the wider one
/// their light can reach.
const WRITTEN: std::ops::Range<i32> = 40..88;
const REACHED: std::ops::Range<i32> = 24..104;
/// Columns of the random test on x and z.
const WIDE: i32 = 3;
const DEEP: i32 = 2;

/// The block light of every cell of the random test's world, worked out from
/// nothing but the blocks, with none of the field's code.
fn recompute(chunks: &Chunks) -> Recomputed {
    let size = IVec3::new(WIDE * 16, REACHED.len() as i32, DEEP * 16);
    let mut world = Recomputed {
        size,
        levels: vec![0; size.element_product() as usize],
    };
    let mut cells = vec![None; world.levels.len()];
    let mut queue = VecDeque::new();
    for (index, cell) in cells.iter_mut().enumerate() {
        let at = world.position(index);
        let Some(chunk) = chunks.get(&(at.x >> 4, at.z >> 4)) else {
            continue;
        };
        let (x, y, z) = ((at.x & 15) as u8, at.y as i16, (at.z & 15) as u8);
        let light = [0, 1]
            .map(|layer| unastar_data::light::of(chunk.inner.get_block_layer(x, y, z, layer)));
        let emission = light[0].emission.max(light[1].emission);
        *cell = Some(light[0].dampening.max(light[1].dampening).max(1));
        if emission > 0 {
            world.levels[index] = emission;
            queue.push_back(at);
        }
    }
    while let Some(at) = queue.pop_front() {
        let level = world.levels[world.index(at).expect("queued inside")];
        for face in FACES {
            let Some(next) = world.index(at + face) else {
                continue;
            };
            let Some(loss) = cells[next] else {
                continue;
            };
            let entering = level.saturating_sub(loss);
            if entering > world.levels[next] {
                world.levels[next] = entering;
                queue.push_back(at + face);
            }
        }
    }
    world
}

/// A flat array of light levels over the random test's world.
struct Recomputed {
    size: IVec3,
    levels: Vec<u8>,
}

impl Recomputed {
    fn position(&self, index: usize) -> IVec3 {
        let index = index as i32;
        let (x, rest) = (index % self.size.x, index / self.size.x);
        IVec3::new(x, rest / self.size.z + REACHED.start, rest % self.size.z)
    }

    fn index(&self, at: IVec3) -> Option<usize> {
        let at = at - IVec3::Y * REACHED.start;
        let inside = at.cmpge(IVec3::ZERO).all() && at.cmplt(self.size).all();
        inside.then(|| ((at.y * self.size.z + at.z) * self.size.x + at.x) as usize)
    }
}

/// Thousands of random writes, unloads, loads and replacements over six
/// columns, read at random moments: the field followed step by step equals
/// the light worked out from scratch.
#[test]
fn following_changes_equals_recomputing() {
    const CHANGES: usize = 4000;
    const CHECK_EVERY: usize = 250;
    let palette: Vec<u32> = [
        "air",
        "air",
        "air",
        "air",
        "stone",
        "stone",
        "stone",
        "oak_leaves",
        "ice",
        "water",
        "flowing_water",
        "torch",
        "redstone_torch",
        "glowstone",
        "lava",
        "magma",
        "glow_lichen",
        "brown_mushroom",
        "cauldron",
        "beacon",
    ]
    .into_iter()
    .map(|name| id(&format!("minecraft:{name}")))
    .collect();
    let water = id("minecraft:water");
    let mut random = StdRng::seed_from_u64(76);
    let columns: Vec<(i32, i32)> = (0..WIDE)
        .flat_map(|x| (0..DEEP).map(move |z| (x, z)))
        .collect();
    let anywhere = |random: &mut StdRng, heights: std::ops::Range<i32>| {
        IVec3::new(
            random.gen_range(0..WIDE * 16),
            random.gen_range(heights),
            random.gen_range(0..DEEP * 16),
        )
    };
    let mut chunks: Chunks = columns
        .iter()
        .map(|&(x, z)| ((x, z), ChunkData::new(Chunk::new(x, z))))
        .collect();
    // Walls to go around, so that light has more than one way.
    for _ in 0..columns.len() * 1200 {
        let pos = anywhere(&mut random, WRITTEN);
        put(&mut chunks, pos, *blocks::STONE);
    }
    let mut unloaded: Vec<((i32, i32), Chunk)> = Vec::new();
    let mut field = LightField::default();
    let mut compared = 0u32;
    for change in 1..=CHANGES {
        match random.gen_range(0..200) {
            0 => {
                let key = columns[random.gen_range(0..columns.len())];
                if let Some(data) = chunks.remove(&key) {
                    unloaded.push((key, data.inner));
                }
            }
            1..=3 => {
                if let Some((key, chunk)) = unloaded.pop() {
                    chunks.insert(key, ChunkData::new(chunk));
                }
            }
            4 => {
                let key = columns[random.gen_range(0..columns.len())];
                unloaded.retain(|(other, _)| *other != key);
                chunks.insert(key, ChunkData::new(Chunk::new(key.0, key.1)));
            }
            5 => field.forget_unloaded(&chunks),
            _ => {
                let pos = anywhere(&mut random, WRITTEN);
                let state = palette[random.gen_range(0..palette.len())];
                let under = random.gen_bool(0.1).then_some(water);
                if chunks.contains_key(&(pos.x >> 4, pos.z >> 4)) {
                    put_layers(&mut chunks, pos, state, under);
                }
            }
        }
        // Sometimes one change is followed alone, sometimes many at once.
        if random.gen_bool(0.3) {
            let pos = anywhere(&mut random, REACHED);
            field.level(&chunks, pos);
        }
        if change % CHECK_EVERY == 0 {
            let expected = recompute(&chunks);
            // Every cell at the end, one in seven before.
            let (first, step) = if change == CHANGES {
                (0, 1)
            } else {
                (random.gen_range(0..7), 7)
            };
            for index in (first..expected.levels.len()).step_by(step) {
                let at = expected.position(index);
                assert_eq!(
                    field.level(&chunks, at),
                    expected.levels[index],
                    "{at} after {change} changes"
                );
                compared += u32::from(expected.levels[index] > 0);
            }
        }
    }
    assert!(compared > 50_000, "only {compared} lit cells compared");
}

/// The cells one change visits, counted: a torch in open air lights the
/// 3303 cells up to 13 blocks away and spreads from the 2625 up to 12.
#[test]
fn a_change_visits_only_the_cells_it_reaches() {
    let mut chunks = nine_columns();
    let mut field = LightField::default();
    let pos = IVec3::new(8, 64, 8);
    field.level(&chunks, pos);
    let mut visits = |state: Option<u32>, expected: u8| {
        let before = field.cells_visited();
        if let Some(state) = state {
            put(&mut chunks, pos, state);
            assert_eq!(field.cells_visited(), before, "a write visits nothing");
        }
        assert_eq!(field.level(&chunks, pos), expected);
        field.cells_visited() - before
    };
    let torch = id("minecraft:torch");
    assert_eq!(visits(Some(torch), TORCH), 1 + 2625, "torch placed");
    assert_eq!(visits(None, TORCH), 0, "nothing changed");
    assert_eq!(visits(Some(*blocks::AIR), 0), 3303 + 1, "torch removed");
    assert_eq!(visits(Some(*blocks::STONE), 0), 1, "stone in the dark");
    assert_eq!(
        visits(Some(id("minecraft:cobblestone")), 0),
        0,
        "the same to light as stone"
    );
}

/// A fill far beyond what a chunk logs: writing it visits nothing, and one
/// read afterwards visits each cell of the 27 sub-chunks around it a few
/// times at most.
#[test]
fn a_large_fill_is_paid_by_the_read_and_bounded() {
    let mut chunks = nine_columns();
    let mut field = LightField::default();
    let middle = IVec3::new(0, 64, 0);
    field.level(&chunks, middle);
    let mut fill = |state: u32, field: &mut LightField| {
        let before = field.cells_visited();
        for x in -16..16 {
            for y in 48..80 {
                for z in -16..16 {
                    put(&mut chunks, IVec3::new(x, y, z), state);
                }
            }
        }
        assert_eq!(field.cells_visited(), before, "a write visits nothing");
        let found = [middle, middle - IVec3::Y * 18].map(|pos| field.level(&chunks, pos));
        let visited = field.cells_visited() - before;
        assert!(visited < 27 * 4096 * 4, "{visited} cells visited");
        found
    };
    // Two blocks under the fill's lowest layer: 15 - 2.
    let glowstone = id("minecraft:glowstone");
    assert_eq!(fill(glowstone, &mut field), [15, 13]);
    assert_eq!(fill(*blocks::AIR, &mut field), [0, 0]);
}

/// A server with one loaded column around `(8, 64, 8)` holding `blocks`.
fn server(blocks: &[(IVec3, u32)]) -> GameServer {
    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(0),
        ..ServerConfig::default()
    });
    let mut chunk = Chunk::new(0, 0);
    for &(pos, state) in blocks {
        chunk.set_block(pos.x as u8, pos.y as i16, pos.z as u8, state);
    }
    let position = ChunkPosition::new(0, 0);
    let (components, _) = chunk_entity_components(position, ChunkColumn::new(chunk), true);
    let world = server.ecs.world_mut();
    let entity = world.spawn(components).id();
    world
        .resource_mut::<ChunkManager>()
        .insert(position, entity);
    server
}

#[test]
fn brightness_is_the_brighter_of_the_darkened_sky_and_block_light() {
    let torch = IVec3::new(8, 64, 8);
    let roof = (0..256).map(|i| (IVec3::new(i & 15, 70, i >> 4), *blocks::STONE));
    let blocks: Vec<_> = roof.chain([(torch, id("minecraft:torch"))]).collect();
    let server = server(&blocks);
    let world = server.ecs.world();
    let (beside, corner, sky) = (torch + IVec3::X * 3, IVec3::ZERO, IVec3::new(8, 71, 8));
    // Midnight darkens the sky by 11, and only the sky.
    for (darken, open) in [(0, 15), (11, 4)] {
        assert_eq!(brightness_with_darken(world, beside, darken), TORCH - 3);
        assert_eq!(brightness_with_darken(world, corner, darken), 0);
        assert_eq!(brightness_with_darken(world, sky, darken), open);
    }
    assert_eq!(block_light(world, beside), TORCH - 3);
    assert_eq!(block_light(world, IVec3::new(8, 320, 8)), 0);
    assert_eq!(block_light(world, IVec3::new(8, -65, 8)), 0);
    assert_eq!(block_light(world, IVec3::new(100, 64, 8)), 0, "not loaded");
}

/// Loaded chunks cost nothing until somebody reads their light, and nothing
/// again while they do not change.
#[test]
fn an_idle_tick_visits_no_cells() {
    let torch = IVec3::new(8, 64, 8);
    let mut server = server(&[(torch, id("minecraft:torch"))]);
    server.ecs.world_mut().resource_mut::<WorldTime>().ticks = 18_000;
    let mut tick = |read: bool| {
        // Longer than the wait between two `forget_unloaded_columns` runs.
        for _ in 0..FORGET_INTERVAL_TICKS + 1 {
            server.tick();
        }
        let world = server.ecs.world();
        if read {
            assert_eq!(brightness(world, torch), TORCH);
        }
        world.resource::<WorldLight>().cells_visited()
    };
    assert_eq!(tick(false), 0, "nobody asked");
    let lit = tick(true);
    assert!(lit > 0);
    assert_eq!(tick(true), lit, "nothing changed");
}
