//! Bedrock pipeline assembly on the shared noise core.
//!
//! **unmeasured: to confirm by BDS fixture**: Java climate/seeding is reused
//! unchanged until reference worlds establish the required Bedrock deviations.
//! This is not a claim of Bedrock terrain, biome or structure parity.

use super::BiomeSet;
use super::adapter::RegionWorld;
use super::biome_zoom::{self, BiomeZoom};
use super::decorate::Decorator;
use super::features::carver;
use super::generated::{self, bb, props};
use super::geology::{self, BaseRocks};
use super::overworld_carvers::{Carvers, Openings};
use super::rng::BedrockRandom;
use super::surface::{self, ColumnInput, SurfaceColumn, SurfaceNoises};
use crate::world::ChunkPos;
use crate::world::chunk::{Chunk, MIN_Y};
use crate::world::generator::biome_source;
use crate::world::generator::pipeline::ChunkCache;
use crate::world::generator::proto::{DenseBlocks, WORLD_HEIGHT};
use crate::world::generator::{
    DecorationRegion, Generator, JavaDimension, JavaGenerator, NativeBiome, ProtoChunk,
    QuartBiomes, SpawnPoint, WorldGenRegion,
};
use crate::world::java_states::as_bedrock;
use crate::world::known_structures::KnownStructure;
use std::ops::Range;
use unastar_noise::features::blocks::JavaState;
use unastar_noise::overworld_biome_source::find_bedrock;

mod known;
mod locate;

/// BDS-data-driven surfaces/carvers/features over the shared noise terrain.
pub struct BedrockGenerator {
    core: JavaGenerator,
    /// Since version 3.
    exact: Option<Exact>,
    surface_noises: SurfaceNoises,
    decorator: Decorator,
    // Height arrays, not full raw chunks: bounded memory while allowing distant
    // structure queries. Cache eviction affects work only, never generated output.
    noise_heights: ChunkCache<[i32; 256]>,
    surface_heights: ChunkCache<[i32; 256]>,
    /// The structures that start in a chunk (`known`): a start reaches into many.
    starts: ChunkCache<Vec<known::Start>>,
}

/// What makes a world the one BDS makes of its seed. Worlds that began before it go on with
/// biomes of 4 x 4 x 4 blocks and the first carvers (decision 0154).
struct Exact {
    zoom: BiomeZoom,
    carvers: Carvers,
    rocks: BaseRocks,
}

/// A chunk under its surfaces, before anything is carved.
struct Ground {
    blocks: DenseBlocks,
    biomes: QuartBiomes,
    /// The blocks carvers open, and what the aquifer makes of each.
    opened: Option<(Openings, Vec<Option<u32>>)>,
}

impl BedrockGenerator {
    pub fn new(seed: i64) -> Self {
        let level_seed = super::level_seed(seed);
        Self {
            exact: Some(Exact {
                zoom: BiomeZoom::new(level_seed),
                carvers: Carvers::new(level_seed, &generated::CAVE_CARVERS),
                rocks: BaseRocks::new(seed),
            }),
            ..Self::with_level_seed(seed, level_seed)
        }
    }

    /// The generator as `version` of it was (`world::made_by`).
    pub fn of_version(seed: i64, version: u32) -> Self {
        match version {
            1 => Self::with_level_seed(seed, super::mixed_level_seed(seed)),
            2 => Self::with_level_seed(seed, super::level_seed(seed)),
            _ => Self::new(seed),
        }
    }

    fn with_level_seed(seed: i64, level_seed: u32) -> Self {
        Self {
            core: JavaGenerator::for_bedrock_shared_terrain(seed),
            exact: None,
            surface_noises: SurfaceNoises::new(seed),
            decorator: Decorator::with_level_seed(seed, JavaDimension::Overworld, level_seed),
            noise_heights: ChunkCache::new(128),
            surface_heights: ChunkCache::new(128),
            starts: ChunkCache::new(512),
        }
    }

    /// The climate's biome, which `/locate biome` answers with.
    fn sample_biome(&self, x: i32, y: i32, z: i32) -> u16 {
        find_bedrock(&self.core.sample_climate(x, y, z))
    }

    /// The biome a block has, which structures start by.
    fn block_biome(&self, x: i32, y: i32, z: i32) -> u16 {
        let source = |exact: &Exact| exact.zoom.source(x, y, z);
        let [x, y, z] = self.exact.as_ref().map_or([x, y, z], source);
        self.sample_biome(x, y, z)
    }

    fn raw_height(&self, x: i32, z: i32) -> i32 {
        let pos = ChunkPos::new(x >> 4, z >> 4);
        self.noise_heights
            .get_or_compute(pos, || self.core.noise_heightmap(pos))
            [((z & 15) * 16 + (x & 15)) as usize]
    }

    fn surface_height(&self, x: i32, z: i32) -> i32 {
        let pos = ChunkPos::new(x >> 4, z >> 4);
        self.surface_heights.get_or_compute(pos, || {
            let ground = self.surface_blocks(pos, false);
            column_heights(&ground.blocks, |id| id != bb::AIR)
        })[((z & 15) * 16 + (x & 15)) as usize]
    }

    fn surface_blocks(&self, pos: ChunkPos, carve: bool) -> Ground {
        use unastar_noise::profile::{self, Stage};
        let exact = self.exact.as_ref();
        let openings = exact.filter(|_| carve).map(|exact| {
            let _carvers = profile::scope(Stage::Carvers);
            exact.carvers.openings(pos)
        });
        let (mut blocks, biomes, substances) = self.core.generate_noise_and_open(
            pos,
            |noises, pos, grid, columns| {
                let _biomes = profile::scope(Stage::Biomes);
                match exact {
                    Some(exact) => {
                        let corners = biome_source::overworld_columns_native(
                            noises,
                            pos,
                            grid,
                            columns,
                            biome_zoom::CELL,
                            find_bedrock,
                        );
                        exact.zoom.chunk(pos, &corners)
                    }
                    None => biome_source::fill_overworld_native_with(
                        noises,
                        pos,
                        grid,
                        columns,
                        find_bedrock,
                    ),
                }
            },
            openings.iter().flat_map(Openings::iter),
        );
        {
            let _noise = profile::scope(Stage::Noise);
            blocks.convert_to_bedrock();
        }
        let _surface = profile::scope(Stage::Surface);
        let heights = self
            .noise_heights
            .get_or_compute(pos, || column_heights(&blocks, props::blocks_motion));
        let population_seed = self.decorator.chunk_seed(pos.x, pos.z);
        match exact {
            Some(exact) => exact.rocks.apply(&mut blocks, pos),
            None => geology::first(
                &mut blocks,
                &mut BedrockRandom::new(population_seed ^ geology::SALT),
            ),
        }
        let mut rng = BedrockRandom::new(population_seed);
        for z in 0..16u8 {
            for x in 0..16u8 {
                let (wx, wz) = (pos.x * 16 + i32::from(x), pos.z * 16 + i32::from(z));
                let top = heights[z as usize * 16 + x as usize];
                let surface_id = biomes.at_block(x, top - 1, z);
                let biome = generated::biome(surface_id)
                    .expect("shared overworld biome has BDS surface data");
                let neighbor = |dx: i32, dz: i32| {
                    let (lx, lz) = (i32::from(x) + dx, i32::from(z) + dz);
                    if (0..16).contains(&lx) && (0..16).contains(&lz) {
                        heights[(lz * 16 + lx) as usize] - 1
                    } else {
                        self.raw_height(wx + dx, wz + dz) - 1
                    }
                };
                // Only steep-slope builders need neighboring terrain. Do not
                // generate adjacent heightmaps for ordinary surface columns.
                let steep = biome.mountain.is_some_and(|m| m.steep_material.is_some());
                let neighbor_heights = if steep {
                    [
                        neighbor(0, -1),
                        neighbor(0, 1),
                        neighbor(-1, 0),
                        neighbor(1, 0),
                    ]
                } else {
                    [top - 1; 4]
                };
                let input = ColumnInput {
                    x: wx,
                    z: wz,
                    biome,
                    sea_level: JavaGenerator::SEA_LEVEL,
                    dry_hollows: exact.is_some(),
                    neighbour_heights: neighbor_heights,
                };
                let mut col = Column::new(&mut blocks, x, z, MIN_Y..MIN_Y + WORLD_HEIGHT);
                surface::build_column(&mut col, &input, &self.surface_noises, &mut rng);
                // Cave biome subsurface builders operate on their own height
                // ranges; a surface biome must not erase 3D cave identity.
                let mut y = MIN_Y;
                while y < top - 1 {
                    let id = biomes.at_block(x, y, z);
                    let start = y;
                    y += 1;
                    while y < top - 1 && biomes.at_block(x, y, z) == id {
                        y += 1;
                    }
                    if id != surface_id {
                        let cave =
                            generated::biome(id).expect("shared cave biome has BDS surface data");
                        let cave_input = ColumnInput {
                            biome: cave,
                            ..input
                        };
                        surface::build_range(
                            &mut col,
                            &cave_input,
                            &self.surface_noises,
                            &mut rng,
                            start,
                            y,
                        );
                    }
                }
            }
        }
        Ground {
            blocks,
            biomes,
            opened: openings.map(|openings| (openings, substances)),
        }
    }
}

/// Opens the blocks carvers reach, where there is rock.
fn open(blocks: &mut DenseBlocks, openings: &Openings, substances: &[Option<u32>]) {
    for ((x, y, z), substance) in openings.iter().zip(substances) {
        let Some(substance) = *substance else {
            continue;
        };
        let id = blocks.get_block(x, y as i16, z);
        if !carver::overworld_carvable(id) {
            continue;
        }
        let fluid = as_bedrock(JavaState(substance as u16));
        blocks.set_block(x, y as i16, z, fluid);
        // Dirt under grass that is gone becomes grass.
        if bb::carver_surface_top(id)
            && fluid == bb::AIR
            && let Some(below) = (MIN_Y..y)
                .rev()
                .find(|&below| blocks.get_block(x, below as i16, z) != bb::AIR)
            && blocks.get_block(x, below as i16, z) == bb::DIRT
        {
            blocks.set_block(x, below as i16, z, id);
        }
    }
}

fn column_heights(blocks: &DenseBlocks, counts: impl Fn(u32) -> bool) -> [i32; 256] {
    std::array::from_fn(|i| {
        let (x, z) = ((i % 16) as u8, (i / 16) as u8);
        (MIN_Y..MIN_Y + WORLD_HEIGHT)
            .rev()
            .find(|&y| counts(blocks.get_block(x, y as i16, z)))
            .map_or(MIN_Y, |y| y + 1)
    })
}

/// One column of a chunk between the bounds of its dimension.
pub(super) struct Column<'a> {
    blocks: &'a mut DenseBlocks,
    x: u8,
    z: u8,
    bounds: Range<i32>,
}
impl<'a> Column<'a> {
    pub(super) fn new(blocks: &'a mut DenseBlocks, x: u8, z: u8, bounds: Range<i32>) -> Self {
        Self {
            blocks,
            x,
            z,
            bounds,
        }
    }
}
impl SurfaceColumn for Column<'_> {
    fn min_y(&self) -> i32 {
        self.bounds.start
    }
    fn max_y(&self) -> i32 {
        self.bounds.end
    }
    fn get(&self, y: i32) -> u32 {
        self.blocks.get_block(self.x, y as i16, self.z)
    }
    fn set(&mut self, y: i32, id: u32) {
        self.blocks.set_block(self.x, y as i16, self.z, id);
    }
}

impl Generator for BedrockGenerator {
    fn seed(&self) -> i64 {
        self.core.seed
    }

    fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
        let Ground {
            mut blocks,
            biomes,
            opened,
        } = self.surface_blocks(pos, true);
        self.surface_heights
            .get_or_compute(pos, || column_heights(&blocks, |id| id != bb::AIR));
        if let Some((openings, substances)) = &opened {
            let _carvers = unastar_noise::profile::scope(unastar_noise::profile::Stage::Carvers);
            open(&mut blocks, openings, substances);
        }
        let chunk = {
            let _packing = unastar_noise::profile::scope(unastar_noise::profile::Stage::Packing);
            blocks.to_chunk(pos)
        };
        let mut proto = ProtoChunk { pos, chunk, biomes };
        if self.exact.is_none() {
            let mut set = BiomeSet::default();
            for &id in proto.biomes.as_slice() {
                set.insert(id);
            }
            self.decorator.carve(&mut proto, pos.x, pos.z, &set);
        }
        proto
    }

    fn decorates(&self) -> bool {
        true
    }

    fn decorate(&self, region: &mut DecorationRegion<'_>) {
        let origin = region.origin();
        let mut set = BiomeSet::default();
        for id in region.origin_biomes().present() {
            set.insert(id);
        }
        let mut world = RegionWorld::new(region);
        self.decorator.structures(
            &mut world,
            origin.x,
            origin.z,
            &|x, z| self.surface_height(x, z),
            &|x, y, z| self.block_biome(x, y, z),
        );
        self.decorator
            .decorate(&mut world, origin.x, origin.z, &set);
    }

    fn block_classes(&self) -> &'static [u8] {
        &props::STATE_CLASSES
    }
    fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
        u32::from(biome)
    }

    fn find_spawn(
        &self,
        chunk_at: &dyn Fn(ChunkPos) -> Chunk,
        bounds: crate::world::WorldBounds,
    ) -> SpawnPoint {
        // Shared safe-spawn search examines finished Bedrock chunks.
        // BDS spawn-center selection is unmeasured: to confirm by BDS fixture.
        self.core.find_spawn(chunk_at, bounds)
    }

    fn finder(&self) -> Option<&dyn crate::world::generator::Finder> {
        Some(self)
    }

    fn structures_in(&self, pos: ChunkPos) -> Vec<KnownStructure> {
        self.known_structures(pos)
    }
}
