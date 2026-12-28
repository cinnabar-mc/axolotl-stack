//! `minecraft:ore_feature`: a chain of `count` overlapping spheres.
//! Bedrock's internal horizontal center is input + (8, 0, 8), as observed in
//! isolated native coal controls; `count` is not a resulting block budget.
//!
//! `replace` maps a target block to the replacement of the first matching
//! `replace_rules` entry; `discard_chance_on_air_exposure` skips a candidate
//! touching air with that probability.

use super::super::world::{BlockPos, BlockWorld, Ctx};
use std::f32::consts::PI;
use std::simd::{Select, prelude::*};

const NEIGHBOURS: [(i32, i32, i32); 6] = [
    (1, 0, 0),
    (-1, 0, 0),
    (0, 1, 0),
    (0, -1, 0),
    (0, 0, 1),
    (0, 0, -1),
];

/// Cells of a vein that stay as they are: no rule matches their block, and only
/// the vein itself writes meanwhile. The spheres overlap so much that most cells
/// they cover are settled. A cell outside the box is merely looked at again.
struct Settled {
    min: BlockPos,
    /// Rows along x.
    height: i32,
    /// Bit `z - min.z` of the cells of row `(x, y)`.
    rows: Vec<u64>,
}

impl Settled {
    /// Nothing settled yet in the box from `min` to `max`.
    fn new(min: BlockPos, max: BlockPos) -> Self {
        let (width, height) = (max.x - min.x + 1, max.y - min.y + 1);
        Self {
            min,
            height,
            rows: vec![0; width as usize * height as usize],
        }
    }

    fn row(&mut self, x: i32, y: i32) -> Option<&mut u64> {
        let (x, y) = (x - self.min.x, y - self.min.y);
        if x < 0 || !(0..self.height).contains(&y) {
            return None;
        }
        self.rows.get_mut((x * self.height + y) as usize)
    }
}

/// Place a vein with Bedrock's internal (+8, 0, +8) translation; return the input on success.
pub fn place<W: BlockWorld>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
    count: i32,
    discard_chance_on_air_exposure: f32,
    replace: impl Fn(u32) -> Option<u32>,
    is_air: fn(u32) -> bool,
) -> Option<BlockPos> {
    if count <= 0 {
        return None;
    }
    let size = count as f32;
    let angle = ctx.rng.next_float() * PI;
    let reach = size / 8.0;
    let (sin, cos) = angle.sin_cos();
    let origin_x = pos.x as f32 + 8.0;
    let origin_z = pos.z as f32 + 8.0;
    let (x0, x1) = (origin_x + sin * reach, origin_x - sin * reach);
    let (z0, z1) = (origin_z + cos * reach, origin_z - cos * reach);
    let y0 = (pos.y + ctx.rng.next_int(3) - 2) as f32;
    let y1 = (pos.y + ctx.rng.next_int(3) - 2) as f32;
    let (min_y, max_y) = (ctx.world.min_y(), ctx.world.max_y());
    let widest = size / 16.0 + 0.5;
    let low = |a: f32, b: f32| (a.min(b) - widest).floor() as i32;
    let high = |a: f32, b: f32| (a.max(b) + widest).floor() as i32;
    let min_z = low(z0, z1);
    let mut settled = Settled::new(
        BlockPos::new(low(x0, x1), low(y0, y1), min_z),
        BlockPos::new(high(x0, x1), high(y0, y1), high(z0, z1)),
    );
    let mut z_squares = Vec::new();
    let mut placed = false;
    for i in 0..count {
        let t = i as f32 / size;
        let cx = x0 + (x1 - x0) * t;
        let cy = y0 + (y1 - y0) * t;
        let cz = z0 + (z1 - z0) * t;
        let scale = ctx.rng.next_float() * size / 16.0;
        let radius = (((PI * t).sin() + 1.0) * scale + 1.0) / 2.0;
        if min_y >= max_y {
            continue;
        }
        let square = |at: i32, center: f32| {
            let d = (at as f32 + 0.5 - center) / radius;
            d * d
        };
        let (lo_x, hi_x) = ((cx - radius).floor() as i32, (cx + radius).floor() as i32);
        let (lo_y, hi_y) = ((cy - radius).floor() as i32, (cy + radius).floor() as i32);
        let (lo_z, hi_z) = ((cz - radius).floor() as i32, (cz + radius).floor() as i32);
        z_squares.clear();
        z_squares.extend((0..=(hi_z - lo_z) / 8).map(|group| {
            let z = i32x8::splat(lo_z + group * 8) + i32x8::from_array([0, 1, 2, 3, 4, 5, 6, 7]);
            let d = (z.cast() + f32x8::splat(0.5) - f32x8::splat(cz)) / f32x8::splat(radius);
            // Far out, rounding or wrapping could let a cell in where the rule never looks.
            let looked_at = z.simd_ge(i32x8::splat(lo_z)) & z.simd_le(i32x8::splat(hi_z));
            looked_at.select(d * d, f32x8::splat(f32::INFINITY))
        }));
        for x in lo_x..=hi_x {
            let x_square = square(x, cx);
            if x_square >= 1.0 {
                continue;
            }
            for y in lo_y.max(min_y)..=hi_y.min(max_y.saturating_sub(1)) {
                let xy_square = x_square + square(y, cy);
                if xy_square >= 1.0 {
                    continue;
                }
                let mut unused = 0;
                let row = settled.row(x, y).unwrap_or(&mut unused);
                for (group, z_squares) in z_squares.iter().enumerate() {
                    let first_z = lo_z + group as i32 * 8;
                    let inside = (f32x8::splat(xy_square) + z_squares).simd_lt(f32x8::splat(1.0));
                    let offset = first_z - min_z;
                    let mut cells =
                        inside.to_bitmask() & !row.checked_shr(offset as u32).unwrap_or(0);
                    while cells != 0 {
                        let bit = cells.trailing_zeros() as i32;
                        cells &= cells - 1;
                        let at = BlockPos::new(x, y, first_z + bit);
                        if let Some(ore) = replace(ctx.get(at)) {
                            if discard_chance_on_air_exposure > 0.0
                                && NEIGHBOURS
                                    .iter()
                                    .any(|&(nx, ny, nz)| is_air(ctx.get(at.offset(nx, ny, nz))))
                                && ctx.rng.probability(discard_chance_on_air_exposure)
                            {
                                continue;
                            }
                            if !ctx.set(at, ore) {
                                continue;
                            }
                            placed = true;
                            if replace(ore).is_some() {
                                continue;
                            }
                        }
                        *row |= 1u64.checked_shl((offset + bit) as u32).unwrap_or(0);
                    }
                }
            }
        }
    }
    placed.then_some(pos)
}

#[cfg(test)]
mod tests {
    use super::super::super::world::OUT_OF_BOUNDS;
    use super::*;
    use crate::registry::{BlockRegistry, block::BlockNetworkIds};
    use crate::world::ChunkPos;
    use crate::world::block_entity::BlockEntity;
    use crate::world::chunk::blocks;
    use crate::world::generator::bedrock::{
        adapter::RegionWorld, molang_noise::MolangNoise, rng::BedrockRandom,
    };
    use crate::world::generator::proto::ProtoChunk;
    use crate::world::generator::region::{
        DecorationRegion, HeightmapKind, SLOT_OFFSETS, WorldGenRegion, slot_of,
    };
    use std::cell::Cell;
    use std::collections::BTreeMap;
    use std::sync::LazyLock;

    static IDS: LazyLock<(u32, u32, u32)> = LazyLock::new(|| {
        let registry = BlockRegistry::vanilla();
        (
            registry
                .default_state_id_by_name("minecraft:stone")
                .unwrap(),
            registry
                .default_state_id_by_name("minecraft:coal_ore")
                .unwrap(),
            registry.default_state_id_by_name("minecraft:air").unwrap(),
        )
    });

    fn replace_stone(id: u32) -> Option<u32> {
        (id == IDS.0).then_some(IDS.1)
    }

    fn is_air(id: u32) -> bool {
        id == IDS.2
    }

    /// The rule as written: every sphere looks at every cell it covers.
    fn place_reference<W: BlockWorld>(
        ctx: &mut Ctx<'_, W>,
        pos: BlockPos,
        count: i32,
        discard: f32,
        replace: impl Fn(u32) -> Option<u32>,
        is_air: fn(u32) -> bool,
    ) -> Option<BlockPos> {
        let size = count as f32;
        let (sin, cos) = (ctx.rng.next_float() * PI).sin_cos();
        let reach = size / 8.0;
        let (x, z) = (pos.x as f32 + 8.0, pos.z as f32 + 8.0);
        let (x0, x1) = (x + sin * reach, x - sin * reach);
        let (z0, z1) = (z + cos * reach, z - cos * reach);
        let y0 = (pos.y + ctx.rng.next_int(3) - 2) as f32;
        let y1 = (pos.y + ctx.rng.next_int(3) - 2) as f32;
        let mut placed = false;
        for i in 0..count {
            let t = i as f32 / size;
            let center = [x0 + (x1 - x0) * t, y0 + (y1 - y0) * t, z0 + (z1 - z0) * t];
            let scale = ctx.rng.next_float() * size / 16.0;
            let radius = (((PI * t).sin() + 1.0) * scale + 1.0) / 2.0;
            let [xs, ys, zs] =
                center.map(|c| (c - radius).floor() as i32..=(c + radius).floor() as i32);
            for x in xs {
                for y in ys.clone() {
                    for z in zs.clone() {
                        let dx = (x as f32 + 0.5 - center[0]) / radius;
                        let dy = (y as f32 + 0.5 - center[1]) / radius;
                        let dz = (z as f32 + 0.5 - center[2]) / radius;
                        if dx * dx + dy * dy + dz * dz >= 1.0 || !ctx.in_height(y) {
                            continue;
                        }
                        let at = BlockPos::new(x, y, z);
                        let Some(ore) = replace(ctx.get(at)) else {
                            continue;
                        };
                        let bare = |(x, y, z)| is_air(ctx.get(at.offset(x, y, z)));
                        if discard > 0.0
                            && NEIGHBOURS.into_iter().any(bare)
                            && ctx.rng.probability(discard)
                        {
                            continue;
                        }
                        placed |= ctx.set(at, ore);
                    }
                }
            }
        }
        placed.then_some(pos)
    }

    /// Hilly stone over deepslate with caves, a chest every few blocks, water up to
    /// y 62 in the hollows, dirt on top and some waterlogged rock.
    fn hills(pos: ChunkPos) -> ProtoChunk {
        let mut proto = ProtoChunk::empty(pos, 1);
        for (x, z) in (0..16u8).flat_map(|x| (0..16u8).map(move |z| (x, z))) {
            let (wx, wz) = (pos.x * 16 + i32::from(x), pos.z * 16 + i32::from(z));
            let top = 58 + (wx.rem_euclid(24) - 12).abs() / 2 + (wz.rem_euclid(20) - 10).abs() / 2;
            for y in -64..=top.max(62) {
                let id = if y > top {
                    *blocks::WATER
                } else if (wx * 7 + wz * 13 + y * 5).rem_euclid(19) < 3 {
                    *blocks::AIR
                } else if (wx + wz * 5 + y * 3).rem_euclid(41) == 0 {
                    *CHEST
                } else if y == top {
                    *blocks::DIRT
                } else if y < 0 {
                    *blocks::DEEPSLATE
                } else {
                    *blocks::STONE
                };
                let under =
                    (id == *blocks::STONE && (wx ^ wz ^ y) & 15 == 0).then_some(*blocks::WATER);
                proto.chunk.set_block_layers(x, y as i16, z, id, under);
                if id == *CHEST {
                    let actor = BlockEntity::generated([wx, y, wz], "Chest", &[], None, None);
                    assert!(proto.chunk.set_block_entity(actor));
                }
            }
        }
        proto
    }

    static CHEST: LazyLock<u32> = LazyLock::new(|| blocks::get_block_id("minecraft:chest"));

    /// Rules by what they do to a cell a later sphere covers again.
    const RULES: [fn(u32) -> Option<u32>; 4] = [
        // Nothing: ore is no host.
        |id| match id {
            _ if id == *blocks::STONE => Some(*blocks::COAL_ORE),
            _ if id == *blocks::DEEPSLATE => Some(*blocks::DEEPSLATE_COAL_ORE),
            _ => None,
        },
        // Replace it a second time.
        |id| match id {
            _ if id == *blocks::STONE || id == *blocks::DEEPSLATE => Some(*blocks::GRANITE),
            _ if id == *blocks::GRANITE => Some(*blocks::ANDESITE),
            _ => None,
        },
        // Replace anything, chests, air, water and what is outside of the region too.
        |_| Some(*blocks::TUFF),
        // Lower the surface and drain water.
        |id| (id != OUT_OF_BOUNDS && id != *blocks::STONE).then_some(*blocks::AIR),
    ];

    /// Writes in their order, the random after them, heights and every byte of the
    /// nine chunks are those of the rule as written.
    #[test]
    fn veins_match_the_rule_as_written() {
        const VEINS: [(i32, i32); 9] = [
            (1, 30),
            (4, -60),
            (9, -64),
            (17, 2),
            (33, 61),
            (64, 58),
            (64, 0),
            (256, 20),
            (8, 319),
        ];
        let classes = crate::world::generator::bedrock::runtime::block_classes();
        let is_air: fn(u32) -> bool = |id| id == *blocks::AIR;
        let square = |side: i32, step| {
            let along = move || (0..side).step_by(step);
            along().flat_map(move |x| along().map(move |z| (x, z)))
        };
        let mut reached = [0; RULES.len()];
        // The last is so far out that single precision steps over every other block.
        let worlds = [
            (1, 0, 0),
            (-7, -1, -1),
            (4242, -19, 7),
            (99, 31, -23),
            (5, 1_800_000, -1_500_000),
        ];
        for (world_index, (seed, x, z)) in worlds.into_iter().enumerate() {
            let origin = ChunkPos::new(x, z);
            let corner = ((x - 1) * 16, (z - 1) * 16);
            let protos = SLOT_OFFSETS.map(|(dx, dz)| hills(ChunkPos::new(x + dx, z + dz)));
            for (rule, replace) in RULES.into_iter().enumerate() {
                // Every rule meets every chance in one of the worlds.
                let discard = [0.0, 0.5, 1.0][(world_index + rule) % 3];
                let maps_known = world_index % 2 == 0;
                let run = |as_written: bool| {
                    let mut region =
                        DecorationRegion::new(seed, origin, protos.each_ref(), classes);
                    let mut heights = Vec::new();
                    let maps =
                        |region: &DecorationRegion<'_>, heights: &mut Vec<i32>| {
                            for kind in [HeightmapKind::WorldSurface, HeightmapKind::OceanFloor] {
                                heights.extend(square(48, 1).map(|(x, z)| {
                                    region.heightmap(kind, corner.0 + x, corner.1 + z)
                                }));
                            }
                        };
                    if maps_known {
                        maps(&region, &mut heights);
                    }
                    let mut world = RegionWorld::new(&mut region);
                    let mut rng = BedrockRandom::new(seed as u32 ^ rule as u32);
                    let mut results = Vec::new();
                    for (vein, (count, y)) in VEINS.into_iter().enumerate() {
                        // From the middle of the origin to beyond the region.
                        let (dx, dz) = [(0, 0), (12, -9), (-24, 23)][vein % 3];
                        let mut ctx = Ctx {
                            world: &mut world,
                            rng: &mut rng,
                            noise: &MolangNoise,
                            seed,
                        };
                        let at = BlockPos::new(x * 16 + dx, y, z * 16 + dz);
                        let placed = if as_written {
                            place_reference(&mut ctx, at, count, discard, replace, is_air)
                        } else {
                            place(&mut ctx, at, count, discard, replace, is_air)
                        };
                        results.push((placed, rng.next_u32()));
                        for (x, z) in square(48, 5) {
                            let (x, z) = (corner.0 + x, corner.1 + z);
                            heights.push(world.heightmap(x, z));
                            heights.push(world.above_top_solid(x, z));
                        }
                    }
                    if maps_known {
                        maps(&region, &mut heights);
                    }
                    (results, heights, region.into_writes())
                };
                let expected = run(true);
                let actual = run(false);
                let case = format!("seed {seed}, rule {rule}, discard {discard}");
                assert_eq!(actual.0, expected.0, "results and random: {case}");
                assert!(actual.1 == expected.1, "heights: {case}");
                for ((dx, dz), proto) in SLOT_OFFSETS.into_iter().zip(&protos) {
                    let writes = expected.2.for_offset(dx, dz);
                    assert!(actual.2.for_offset(dx, dz) == writes, "writes: {case}");
                    reached[rule] |= usize::from(!writes.is_empty()) << slot_of(dx, dz);
                    let [a, b] = [&actual.2, &expected.2].map(|writes| {
                        let mut chunk = proto.chunk.clone();
                        writes.apply_merged(dx, dz, &mut chunk, &proto.chunk, classes);
                        chunk
                    });
                    assert_eq!(a.block_entities(), b.block_entities(), "actors: {case}");
                    for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
                        assert_eq!(a.height_map().at(x, z), b.height_map().at(x, z), "{case}");
                    }
                    for y in a.section_y_indices().map(i32::from) {
                        let ids = BlockNetworkIds::Sequential;
                        assert!(
                            a.encode_subchunk(y, ids) == b.encode_subchunk(y, ids)
                                && a.encode_subchunk_disk(y) == b.encode_subchunk_disk(y),
                            "bytes of section {y}: {case}"
                        );
                    }
                }
            }
        }
        assert_eq!(reached, [0b1_1111_1111; 4], "veins reach all nine chunks");
    }

    /// Where a coordinate reaches the last block there is, nothing wraps around.
    #[test]
    fn veins_at_the_last_block_match_the_rule_as_written() {
        let classes = crate::world::generator::bedrock::runtime::block_classes();
        let last = [2_147_483_616, -2_147_483_632];
        let places = last.into_iter().flat_map(|at| [(at, 0), (0, at), (at, at)]);
        for (x, z) in places {
            let origin = ChunkPos::new(x >> 4, z >> 4);
            let protos = SLOT_OFFSETS.map(|(dx, dz)| {
                let mut proto = ProtoChunk::empty(ChunkPos::new(origin.x + dx, origin.z + dz), 1);
                proto.chunk.fill_layers(-64..64, IDS.0);
                proto
            });
            let run = |as_written: bool| {
                let mut region = DecorationRegion::new(1, origin, protos.each_ref(), classes);
                let mut rng = BedrockRandom::new(5489);
                let mut ctx = Ctx {
                    world: &mut RegionWorld::new(&mut region),
                    rng: &mut rng,
                    noise: &MolangNoise,
                    seed: 1,
                };
                let at = BlockPos::new(x, 20, z);
                let placed = if as_written {
                    place_reference(&mut ctx, at, 64, 0.0, replace_stone, is_air)
                } else {
                    place(&mut ctx, at, 64, 0.0, replace_stone, is_air)
                };
                (placed, rng.next_u32(), region.into_writes())
            };
            let (expected, actual) = (run(true), run(false));
            assert!(!expected.2.is_empty(), "the vein at {x}, {z} exists");
            assert_eq!((actual.0, actual.1), (expected.0, expected.1), "{x}, {z}");
            for (dx, dz) in SLOT_OFFSETS {
                let writes = expected.2.for_offset(dx, dz);
                assert!(actual.2.for_offset(dx, dz) == writes, "writes at {x}, {z}");
            }
        }
    }

    /// The work of a vein is its volume, not that of its spheres: 64 of them cover
    /// their cells many times over.
    #[test]
    fn a_vein_looks_at_each_cell_once() {
        /// Stone everywhere, counting the reads.
        struct Counting(BTreeMap<(i32, i32, i32), u32>, Cell<usize>);
        impl BlockWorld for Counting {
            fn min_y(&self) -> i32 {
                -64
            }
            fn max_y(&self) -> i32 {
                320
            }
            fn get(&self, p: BlockPos) -> u32 {
                self.1.set(self.1.get() + 1);
                *self.0.get(&(p.x, p.y, p.z)).unwrap_or(&IDS.0)
            }
            fn get_layer(&self, p: BlockPos, _: u8) -> u32 {
                self.get(p)
            }
            fn set(&mut self, p: BlockPos, id: u32) -> bool {
                self.0.insert((p.x, p.y, p.z), id);
                true
            }
            fn set_layers(&mut self, p: BlockPos, id: u32, _: Option<u32>) -> bool {
                self.set(p, id)
            }
            fn set_block_entity(&mut self, _: BlockEntity) -> bool {
                false
            }
            fn biome(&self, _: BlockPos) -> u16 {
                0
            }
            fn heightmap(&mut self, _: i32, _: i32) -> i32 {
                0
            }
            fn above_top_solid(&mut self, _: i32, _: i32) -> i32 {
                0
            }
        }
        for seed in 0..16 {
            for count in [4, 17, 64] {
                let mut world = Counting(BTreeMap::new(), Cell::new(0));
                let mut ctx = Ctx {
                    world: &mut world,
                    rng: &mut BedrockRandom::new(seed),
                    noise: &MolangNoise,
                    seed: 0,
                };
                let at = BlockPos::new(-40, 20, 75);
                place(&mut ctx, at, count, 0.0, replace_stone, is_air);
                assert_eq!(world.1.get(), world.0.len(), "count {count}, seed {seed}");
                assert!(count < 64 || world.0.len() > 100, "seed {seed}");
            }
        }
    }

    #[test]
    fn count_17_ore_uses_the_observed_positive_horizontal_offset_at_signed_origins() {
        // BDS 1.26.51: 32 full stone-box controls, then three controls each at
        // input X=-128,0,128. All count-17 coal cells have X/Z offsets 5..10;
        // voxel-center means are approximately +8/+8, not the input position.
        // Feature RNG seeds are unmeasured: test the coordinate convention,
        // not a fabricated exact replay of one of those native voxel sets.
        let noise = MolangNoise;
        for chunk_coordinate in [-1, 0] {
            for seed in 0..16 {
                let mut proto =
                    ProtoChunk::empty(ChunkPos::new(chunk_coordinate, chunk_coordinate), 0);
                proto.chunk.fill_subchunk_solid(16, IDS.0); // Y=192..207.
                let input =
                    BlockPos::new(chunk_coordinate * 16 + 4, 204, chunk_coordinate * 16 + 4);
                let mut rng = BedrockRandom::new(seed);
                assert_eq!(
                    place(
                        &mut Ctx {
                            world: &mut proto,
                            rng: &mut rng,
                            noise: &noise,
                            seed: 12345
                        },
                        input,
                        17,
                        0.0,
                        replace_stone,
                        is_air,
                    ),
                    Some(input)
                );
                let mut ore_cells = 0;
                for x in 0..16 {
                    for z in 0..16 {
                        for y in 192..208 {
                            if proto.chunk.get_block(x, y, z) != IDS.1 {
                                continue;
                            }
                            let dx = chunk_coordinate * 16 + i32::from(x) - input.x;
                            let dz = chunk_coordinate * 16 + i32::from(z) - input.z;
                            assert!((5..=10).contains(&dx), "ore x offset {dx}, seed {seed}");
                            assert!((5..=10).contains(&dz), "ore z offset {dz}, seed {seed}");
                            ore_cells += 1;
                        }
                    }
                }
                assert!(ore_cells > 0, "full stone target must produce a vein");
            }
        }
    }
}
