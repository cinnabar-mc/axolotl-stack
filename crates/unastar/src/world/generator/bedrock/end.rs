//! The Bedrock-style End.
//!
//! BDS 1.26.51 shapes its End as Java does, but draws the noises from its own
//! random: the main island and the outer ones lie elsewhere than in a Java
//! world of the same seed. Terrain, pillars and the one biome are BDS's block
//! for block (`tests/fixtures/bds_1_26_51_seed_12345_end.json`).
//!
//! The packs have no rule for the End. Small islands and chorus plants come
//! straight from a chunk's population seed, and are BDS's block for block too
//! (`..._end_outer.json`), and so are the cities ([`placement`]), built from the
//! templates BDS ships. The gateways of the outer islands follow Java
//! ([`JavaView`]). The end crystals, the exit portal and the arrival platform
//! belong to the game, not to the terrain: BDS builds them when a player comes.
//!
//! **unmeasured: to confirm by BDS fixture**: the random behind the gateways.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::LazyLock;

use unastar_noise::end_settings::{WORLD_HEIGHT, WORLD_MIN_Y};
use unastar_noise::features::JavaState;
use unastar_noise::features::config::EndSpike;
use unastar_noise::features::decorate::BiomeSet as JavaBiomeSet;
use unastar_noise::features::generated::{DimensionFeatures, END_FEATURES};
use unastar_noise::features::java_blocks::states;
use unastar_noise::features::kinds::end::{SPIKE_COUNT, place_pillar};
use unastar_noise::java_biomes::JavaBiome;
use unastar_noise::java_blocks::BEDROCK_STATE_CLASSES;
use unastar_noise::profile::{self, Stage};
use unastar_noise::{BlendedNoise, SimplexNoise, end_islands::EndIslands};

use super::adapter::{OwnChunk, RegionWorld};
use super::cells::Cells;
use super::generated::{bb, props};
use super::java_view::{self, JavaView};
use super::placement;
use super::rng::BedrockRandom;
use super::world::{BlockPos, BlockWorld, Direction};
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::world::chunk::{BlockStateSpace, Chunk};
use crate::world::generator::biome_source::sample_end_biome;
use crate::world::generator::pipeline::ChunkCache;
use crate::world::generator::proto::DenseBlocks;
use crate::world::generator::spawn::java_spawn;
use crate::world::generator::structures::{JavaStructures, NativeStructureSource};
use crate::world::generator::{
    DecorationRegion, Generator, JavaDimension, NativeBiome, ProtoChunk, QuartBiomes, SpawnPoint,
    WorldGenRegion,
};
use crate::world::known_structures::KnownStructure;
use crate::world::{ChunkPos, WorldBounds};

const BOUNDS: Range<i32> = WORLD_MIN_Y..WORLD_MIN_Y + WORLD_HEIGHT;
const CELLS: Cells = Cells {
    width: 8,
    height: 4,
};
/// Samples of a column of cells: the terrain ends at y 128.
const LAYERS: usize = 33;

/// Java's End features without what [`BedrockEnd`] places as BDS does and the
/// platform, which is built for a player who arrives.
static FEATURES: LazyLock<DimensionFeatures> = LazyLock::new(|| {
    java_view::without(
        &END_FEATURES,
        &[
            "minecraft:chorus_plant",
            "minecraft:end_island_decorated",
            "minecraft:end_platform",
            "minecraft:end_spike",
        ],
    )
});

/// BDS's End.
pub struct BedrockEnd {
    seed: i64,
    terrain: BlendedNoise,
    islands: EndIslands,
    pillars: [EndSpike; SPIKE_COUNT],
    structures: JavaStructures,
    /// The four corners of cells in a chunk, by x and then z, and its Java biome. The
    /// terrain needs those of four chunks, and what grows in the highlands looks at
    /// the ground of up to 13.
    corners: ChunkCache<[[f64; LAYERS]; 4]>,
    biomes: ChunkCache<u8>,
}

impl BedrockEnd {
    pub fn new(seed: i64) -> Self {
        let mut rng = BedrockRandom::new(super::level_seed(seed));
        // One stream: the island noise comes right after the terrain's octaves.
        let terrain = BlendedNoise::new(&mut rng, 0.25, 0.25, 80.0, 160.0, 4.0);
        Self {
            seed,
            terrain,
            islands: EndIslands::from_noise(SimplexNoise::new(&mut rng)),
            pillars: pillars(seed),
            structures: JavaStructures::new(JavaDimension::End).placed_by(placement::structure),
            corners: ChunkCache::new(1024),
            biomes: ChunkCache::new(1024),
        }
    }

    pub(super) fn structures(&self) -> &JavaStructures {
        &self.structures
    }

    /// [`Self::sample_corner`], kept.
    fn corner(&self, x: i32, z: i32) -> [f64; LAYERS] {
        let chunk = ChunkPos::new(x >> 4, z >> 4);
        let of_chunk = self.corners.get_or_compute(chunk, || {
            std::array::from_fn(|i| {
                let (i, width) = (i as i32, CELLS.width as i32);
                self.sample_corner(chunk.x * 16 + i / 2 * width, chunk.z * 16 + i % 2 * width)
            })
        });
        let half = |at: i32| usize::from(at & 15 != 0);
        of_chunk[half(x) * 2 + half(z)]
    }

    /// The Java biome at a chunk's corner.
    fn chunk_biome(&self, chunk: ChunkPos) -> u8 {
        *(self.biomes).get_or_compute(chunk, || self.java_biome(chunk.x * 4, chunk.z * 4))
    }

    /// The samples above the block column (`x`, `z`), a corner of four cells.
    fn sample_corner(&self, x: i32, z: i32) -> [f64; LAYERS] {
        let islands = self.islands.sample(x, z);
        std::array::from_fn(|layer| {
            let y = (layer * CELLS.height) as f64;
            let noise = self.terrain.sample_java(f64::from(x), y, f64::from(z));
            let top = 1.0 - ((y - 56.0) / 256.0).clamp(0.0, 1.0);
            let bottom = ((y - 4.0) / 28.0).clamp(0.0, 1.0);
            let open = -23.4375 + top * (23.4375 + (islands + noise));
            -0.234375 + bottom * (0.234375 + open)
        })
    }

    /// The Java biome of a quart column, which decides what grows there.
    fn java_biome(&self, quart_x: i32, quart_z: i32) -> u8 {
        sample_end_biome(quart_x, quart_z, |x, z| self.islands.sample(x, z)) as u8
    }
}

impl BedrockEnd {
    /// The small island or the chorus plants of a chunk past the void.
    fn grow<W: BlockWorld>(&self, world: &mut W, chunk: ChunkPos) {
        let biome = JavaBiome::from_index(self.chunk_biome(chunk).into());
        match biome {
            Some(JavaBiome::SmallEndIslands) => {
                let mut rng = self.population(chunk);
                if rng.next_int(14) == 0 {
                    let x = chunk.x * 16 + 8 + rng.next_int(16);
                    let y = 55 + rng.next_int(16);
                    let top = BlockPos::new(x, y, chunk.z * 16 + 8 + rng.next_int(16));
                    place_island(world, &mut rng, top);
                }
            }
            Some(JavaBiome::EndHighlands) => {
                let chorus = self.chorus(chunk);
                for &(at, block) in &chorus.grown {
                    if world.get(at) == bb::AIR {
                        let block = if block == bb::CHORUS_PLANT {
                            chorus.joined(at, world.get(at.below()) == bb::END_STONE)
                        } else {
                            block
                        };
                        world.set(at, block);
                    }
                }
            }
            _ => {}
        }
    }

    /// The chunk's population random, whose first draw nothing uses.
    fn population(&self, chunk: ChunkPos) -> BedrockRandom {
        let mut rng = BedrockRandom::new(super::decorate::population_seed(self.seed, chunk));
        rng.skip(1);
        rng
    }

    /// The chorus plants of `chunk`.
    ///
    /// A plant gives way to those of the chunks before it, by x and then by z:
    /// in that order all 2,402 blocks of 64 BDS chunks are alike, in the other
    /// 81 are not. So those chunks' plants grow here first, two chunks deep; what
    /// lies further off only counts through a chain of touching plants.
    fn chorus(&self, chunk: ChunkPos) -> Chorus {
        let mut chorus = Chorus::default();
        if self.population(chunk).next_int(5) == 0 {
            return chorus;
        }
        let before = (-2..=0).flat_map(|dx| (-2..=2).map(move |dz| (dx, dz)));
        for (dx, dz) in before.filter(|&offset| offset <= (0, 0)) {
            let from = ChunkPos::new(chunk.x + dx, chunk.z + dz);
            if self.chunk_biome(from) != JavaBiome::EndHighlands as u8 {
                continue;
            }
            chorus.grown.clear();
            let mut rng = self.population(from);
            for _ in 0..rng.next_int(5) {
                let x = from.x * 16 + 8 + rng.next_int(16);
                let z = from.z * 16 + 8 + rng.next_int(16);
                let density = CELLS.column(x, z, |x, z| self.corner(x, z));
                let Some(ground) = density.iter().rposition(|&density| density > 0.0) else {
                    continue;
                };
                let at = BlockPos::new(x, ground as i32 + 1, z);
                if chorus.is_free(at) {
                    chorus.put(at, bb::CHORUS_PLANT);
                    chorus.grow(&mut rng, at, at, 0);
                }
            }
        }
        chorus
    }
}

/// Discs of end stone that shrink downwards.
fn place_island<W: BlockWorld>(world: &mut W, rng: &mut BedrockRandom, top: BlockPos) {
    let mut size = rng.next_int(3) as f32 + 4.0;
    let mut y = 0;
    while size > 0.5 {
        let reach = (size + 1.0) * (size + 1.0);
        for dx in (-size).floor() as i32..=size.ceil() as i32 {
            for dz in (-size).floor() as i32..=size.ceil() as i32 {
                if (dx * dx + dz * dz) as f32 <= reach {
                    world.set(top.offset(dx, y, dz), bb::END_STONE);
                }
            }
        }
        size -= rng.next_int(2) as f32 + 0.5;
        y -= 1;
    }
}

/// Chorus plants that see each other, but not the ground.
#[derive(Default)]
struct Chorus {
    taken: HashSet<BlockPos>,
    /// What the last chunk added.
    grown: Vec<(BlockPos, u32)>,
}

impl Chorus {
    fn is_free(&self, at: BlockPos) -> bool {
        !self.taken.contains(&at)
    }

    fn put(&mut self, at: BlockPos, block: u32) {
        self.taken.insert(at);
        self.grown.push((at, block));
    }

    /// The plant at `at` as it is joined to the chorus around it, and to end stone below
    /// (`block_update/arms.rs`, which does it for what is placed).
    fn joined(&self, at: BlockPos, on_end_stone: bool) -> u32 {
        const SIDES: [((i32, i32, i32), &str); 6] = [
            ((0, 0, -1), "minecraft:connection_north"),
            ((0, 0, 1), "minecraft:connection_south"),
            ((-1, 0, 0), "minecraft:connection_west"),
            ((1, 0, 0), "minecraft:connection_east"),
            ((0, 1, 0), "minecraft:connection_up"),
            ((0, -1, 0), "minecraft:connection_down"),
        ];
        /// By a bit for each of the sides.
        static STATES: LazyLock<[u32; 64]> = LazyLock::new(|| {
            let plant = BlockRegistry::vanilla().get_by_runtime_id(bb::CHORUS_PLANT);
            let plant = plant.expect("chorus is a block");
            std::array::from_fn(|joins| {
                let sides = SIDES.iter().enumerate();
                sides.fold(bb::CHORUS_PLANT, |state, (bit, (_, name))| {
                    let joined = StateValue::Byte((joins >> bit & 1) as u8);
                    let state = plant.with_state_value(state, name, joined);
                    state.expect("chorus has six connections")
                })
            })
        });
        let joins = SIDES.iter().enumerate().map(|(bit, &((x, y, z), _))| {
            let ground = on_end_stone && y < 0;
            usize::from(ground || !self.is_free(at.offset(x, y, z))) << bit
        });
        STATES[joins.sum::<usize>()]
    }

    /// Java's growth of a whole plant, on BDS's random.
    fn grow(&mut self, rng: &mut BedrockRandom, from: BlockPos, root: BlockPos, depth: i32) {
        const SIDES: [Direction; 4] = [
            Direction::North,
            Direction::East,
            Direction::South,
            Direction::West,
        ];
        let open = |chorus: &Self, at: BlockPos, but: Option<Direction>| {
            (SIDES.iter()).all(|&side| Some(side) == but || chorus.is_free(at.side(side)))
        };
        let height = rng.next_int(4) + 1 + i32::from(depth == 0);
        for dy in 1..=height {
            let at = from.offset(0, dy, 0);
            if !open(self, at, None) {
                return;
            }
            self.put(at, bb::CHORUS_PLANT);
        }
        let top = from.offset(0, height, 0);
        let mut branched = false;
        if depth < 4 {
            for _ in 0..rng.next_int(4) + i32::from(depth == 0) {
                let side = SIDES[rng.next_int(4) as usize];
                let at = top.side(side);
                if (at.x - root.x).abs() < 8
                    && (at.z - root.z).abs() < 8
                    && self.is_free(at)
                    && self.is_free(at.below())
                    && open(self, at, Some(side.opposite()))
                {
                    branched = true;
                    self.put(at, bb::CHORUS_PLANT);
                    self.grow(rng, at, root, depth + 1);
                }
            }
        }
        if !branched {
            self.grown.pop();
            self.put(top, bb::CHORUS_FLOWER_GROWN);
        }
    }
}

/// The obsidian pillars around the exit portal. Which one is how high is a
/// shuffle by BDS's random, measured with four seeds (`docs/research/
/// dimensions-bds-1.26.51.md`, Q22).
fn pillars(seed: i64) -> [EndSpike; SPIKE_COUNT] {
    // Only the seed's low half counts here.
    let mut rng = BedrockRandom::new(seed as u32);
    let mut sizes: [i32; SPIKE_COUNT] = std::array::from_fn(|i| i as i32);
    for i in 1..SPIKE_COUNT {
        sizes.swap(i, rng.next_int(i as i32 + 1) as usize);
    }
    std::array::from_fn(|i| {
        let angle = (i as f64 * 36.0).to_radians();
        let size = sizes[i];
        EndSpike {
            // Cut towards zero.
            center_x: (42.0 * angle.cos()) as i32,
            center_z: (42.0 * angle.sin()) as i32,
            radius: 2 + size / 3,
            height: 76 + size * 3,
            guarded: size == 1 || size == 2,
        }
    })
}

impl NativeStructureSource for BedrockEnd {
    fn noise_biome(&self, quart_x: i32, _quart_y: i32, quart_z: i32) -> u8 {
        self.java_biome(quart_x, quart_z)
    }

    fn base_column(&self, x: i32, z: i32, out: &mut [JavaState]) {
        out.fill(states::AIR);
        let column = CELLS.column(x, z, |x, z| self.corner(x, z));
        for (state, density) in out.iter_mut().zip(column) {
            if density > 0.0 {
                *state = states::END_STONE;
            }
        }
    }
}

impl Generator for BedrockEnd {
    fn seed(&self) -> i64 {
        self.seed
    }

    fn world_bounds(&self) -> Range<i32> {
        BOUNDS
    }

    fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
        let _noise = profile::scope(Stage::Noise);
        let mut blocks = DenseBlocks::filled_with_bounds(bb::AIR, BlockStateSpace::Bedrock, BOUNDS);
        CELLS.chunk(
            pos,
            |x, z| self.corner(x, z),
            |x, y, z, density| {
                if density > 0.0 {
                    blocks.set_block(x, y, z, bb::END_STONE);
                }
            },
        );
        let biome = JavaBiome::TheEnd.data().bedrock_id;
        ProtoChunk {
            pos,
            chunk: blocks.to_chunk(pos),
            biomes: QuartBiomes::filled(biome.try_into().expect("Bedrock biome ids fit 16 bits")),
        }
    }

    fn decorates(&self) -> bool {
        true
    }

    fn finder(&self) -> Option<&dyn crate::world::generator::Finder> {
        Some(self)
    }

    fn structures_in(&self, pos: ChunkPos) -> Vec<KnownStructure> {
        self.structures.known_in(self.seed, self, pos)
    }

    fn decorate(&self, region: &mut DecorationRegion<'_>) {
        let origin = region.origin();
        let mut around = JavaBiomeSet::default();
        for dz in -1..=1 {
            for dx in -1..=1 {
                around.insert(self.chunk_biome(ChunkPos::new(origin.x + dx, origin.z + dz)));
            }
        }
        let mut world = RegionWorld::new(region);
        self.grow(&mut world, origin);
        let biome = |_: u16, x: i32, z: i32| self.java_biome(x >> 2, z >> 2);
        {
            // A city's ladders and stairs look at the blocks beside them, also
            // across the border of the chunk.
            let mut own = OwnChunk::new(&mut world, origin);
            let mut view = JavaView::new(&mut own, JavaDimension::End, self.seed, origin, &biome);
            java_view::place_structures(&mut view, &self.structures, self, origin, 1);
        }
        let mut world = JavaView::new(&mut world, JavaDimension::End, self.seed, origin, &biome);
        for pillar in &self.pillars {
            if (pillar.center_x >> 4, pillar.center_z >> 4) == (origin.x, origin.z) {
                place_pillar(&mut world, pillar);
            }
        }
        java_view::decorate(&mut world, &FEATURES, origin, around);
    }

    fn block_classes(&self) -> &'static [u8] {
        &props::STATE_CLASSES
    }

    fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
        u32::from(biome)
    }

    /// Nobody spawns in the End first; the search is only bounded.
    fn find_spawn(&self, chunk_at: &dyn Fn(ChunkPos) -> Chunk, bounds: WorldBounds) -> SpawnPoint {
        java_spawn((0, 0), bounds, chunk_at, &BEDROCK_STATE_CLASSES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grown_plant_is_joined_to_its_chorus_and_the_ground() {
        let mut chorus = Chorus::default();
        let root = BlockPos::new(8, 60, 8);
        chorus.put(root, bb::CHORUS_PLANT);
        chorus.put(root.offset(0, 1, 0), bb::CHORUS_PLANT);
        chorus.put(root.offset(1, 1, 0), bb::CHORUS_FLOWER_GROWN);
        let joins = |at, on_end_stone| -> Vec<&str> {
            let state = chorus.joined(at, on_end_stone);
            let plant = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
            let names = plant.data.properties.iter().map(|property| property.name);
            let set =
                names.filter(|name| plant.state_value(state, name) == Some(StateValue::Byte(1)));
            set.map(|name| name.trim_start_matches("minecraft:connection_"))
                .collect()
        };
        assert_eq!(joins(root, true), ["down", "up"]);
        assert_eq!(joins(root, false), ["up"]);
        assert_eq!(joins(root.offset(0, 1, 0), false), ["down", "east"]);
    }
}
