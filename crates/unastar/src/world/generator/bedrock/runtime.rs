//! A Bedrock surface and decoration pass over Bedrock-ID terrain.

mod placement;
mod scatter;
mod tables;
#[cfg(test)]
mod tests;

use super::adapter::RegionWorld;
use super::rng::BedrockRandom;
use super::simplex::SimplexNoise;
use super::{BiomeSet, level_seed, mixed_level_seed};
use crate::world::generator::{
    DecorationRegion, Generator, JavaDimension, NativeBiome, ProtoChunk, SpawnPoint,
    WorldGenRegion, ahead,
};
use crate::world::{
    Chunk, ChunkPos, WorldBounds,
    chunk::{BlockStateSpace, MIN_Y},
    generator::{QuartBiomes, proto::DenseBlocks},
};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tables::Tables;
pub(in crate::world::generator) use tables::read_packs;
use unastar_bedrock_codegen::ir::{Biome, Materials, SurfaceBuilder};
use unastar_bedrock_codegen::model::Dimension;
use unastar_data::blocks::BlockId;

/// Classify every state a runtime pack can place on the terrain.
pub(in crate::world::generator) fn block_classes() -> &'static [u8] {
    &tables::CLASSES
}

#[cfg(not(feature = "bedrock-worldgen"))]
pub(super) mod bb {
    use unastar_data::blocks::BlockId;
    pub const AIR: u32 = BlockId::AIR.0;
    #[cfg(test)]
    pub const STONE: u32 = BlockId::STONE.0;
    #[cfg(test)]
    pub const WATER: u32 = BlockId::WATER.0;
}

#[cfg(not(feature = "bedrock-worldgen"))]
pub(super) mod props {
    /// Use the same registry that provided the template palette.
    pub fn is_solid(id: u32) -> bool {
        super::tables::solid(id)
    }

    /// Test the block material for template intersection constraints.
    pub fn blocks_motion(id: u32) -> bool {
        unastar_data::blocks::by_runtime_id(id).is_some_and(|b| b.blocks_motion)
    }
}

/// A process-local handle keeps the generator configuration copyable.
/// Only the path is serialized, never the handle or the resolved data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "PathBuf", into = "PathBuf")]
pub struct BdsSource(usize);

struct Install {
    path: PathBuf,
    tables: Option<Arc<Tables>>,
}

static INSTALLS: Mutex<Vec<Install>> = Mutex::new(Vec::new());

impl From<PathBuf> for BdsSource {
    fn from(path: PathBuf) -> Self {
        let mut installs = INSTALLS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = installs.iter().position(|i| i.path == path) {
            return Self(i);
        }
        let index = installs.len();
        installs.push(Install { path, tables: None });
        Self(index)
    }
}

impl From<BdsSource> for PathBuf {
    fn from(source: BdsSource) -> Self {
        INSTALLS.lock().unwrap_or_else(|e| e.into_inner())[source.0]
            .path
            .clone()
    }
}

impl BdsSource {
    /// The runtime environment is a default for installations without a TOML path.
    pub fn environment() -> Option<Self> {
        std::env::var_os("UNASTAR_BDS_DIR")
            .filter(|p| !p.is_empty())
            .map(|p| PathBuf::from(p).into())
    }

    /// Binding biome IDs must wait until the server has installed its base data.
    pub(crate) fn check_path(self) -> Result<(), String> {
        let path = PathBuf::from(self);
        if path.is_file()
            || path.join("definitions").is_dir()
            || path.join("behavior_packs").is_dir()
        {
            return Ok(());
        }
        Err(format!(
            "world.generator.bds_dir ({}): expected a BDS directory or ZIP",
            path.display()
        ))
    }

    /// Publish only a complete load. Failed installations can be repaired and retried.
    fn tables(self) -> Result<Arc<Tables>, String> {
        let mut installs = INSTALLS.lock().unwrap_or_else(|e| e.into_inner());
        let install = &mut installs[self.0];
        if let Some(tables) = &install.tables {
            return Ok(tables.clone());
        }
        let tables = ahead::packs(&install.path)
            .and_then(|packs| Tables::bind(packs).map_err(|e| e.to_string()))
            .map_err(|e| format!("world.generator.bds_dir ({}): {e}", install.path.display()))?;
        let tables = Arc::new(tables);
        install.tables = Some(tables.clone());
        Ok(tables)
    }

    /// SHA-256 of the pack files, once they were loaded.
    pub(crate) fn digest(self) -> Option<[u8; 32]> {
        let installs = INSTALLS.lock().unwrap_or_else(|e| e.into_inner());
        Some(installs[self.0].tables.as_ref()?.data.digest)
    }

    /// Resolve the installation before settling or writing the world's generator record.
    pub(crate) fn validate(self) -> Result<(), String> {
        self.tables().map(drop)
    }
}

/// Other terrain providers can supply already packed chunks with actors and liquid layers.
trait Surface {
    fn bounds(&self) -> Range<i32>;
    fn height(&self, x: u8, z: u8) -> i32;
    fn read(&self, x: u8, y: i16, z: u8) -> u32;
    fn write(&mut self, x: u8, y: i16, z: u8, id: u32);
}

impl Surface for Chunk {
    fn bounds(&self) -> Range<i32> {
        self.block_bounds()
    }
    fn height(&self, x: u8, z: u8) -> i32 {
        self.height_map().at(x, z).into()
    }
    fn read(&self, x: u8, y: i16, z: u8) -> u32 {
        self.get_block(x, y, z)
    }
    fn write(&mut self, x: u8, y: i16, z: u8, id: u32) {
        self.set_block(x, y, z, id);
    }
}

struct DenseSurface {
    blocks: DenseBlocks,
    top: i32,
    palettes: [Option<Vec<u32>>; Chunk::SECTIONS],
}

impl DenseSurface {
    /// Bound the downward scans once, before any surface writes.
    fn new(blocks: DenseBlocks) -> Self {
        let top = (0..Chunk::SECTIONS)
            .rev()
            .find(|&i| blocks.section(i).iter().any(|&id| id != BlockId::AIR.0))
            .map_or(MIN_Y, |i| MIN_Y + (i as i32 + 1) * 16);
        Self {
            blocks,
            top,
            palettes: Default::default(),
        }
    }

    /// Standalone terrain starts with air in every palette, even for solid sections.
    fn fill_layers(&mut self, y: Range<i32>, id: u32) {
        if y.is_empty() {
            return;
        }
        self.top = self.top.max(y.end);
        for i in (y.start - MIN_Y) / 16..=(y.end - 1 - MIN_Y) / 16 {
            let palette = self.palettes[i as usize].get_or_insert_with(|| vec![BlockId::AIR.0]);
            if !palette.contains(&id) {
                palette.push(id);
            }
        }
        self.blocks.fill_box(0..16, y, 0..16, id);
    }
}

impl Surface for DenseSurface {
    fn bounds(&self) -> Range<i32> {
        self.blocks.block_bounds()
    }
    fn height(&self, _: u8, _: u8) -> i32 {
        self.top
    }
    fn read(&self, x: u8, y: i16, z: u8) -> u32 {
        self.blocks.get_block(x, y, z)
    }
    fn write(&mut self, x: u8, y: i16, z: u8, id: u32) {
        if self.read(x, y, z) == id {
            return;
        }
        let index = ((i32::from(y) - MIN_Y) / 16) as usize;
        // Capture the original YZX order once, then append edits in surface traversal order.
        let palette = self.palettes[index].get_or_insert_with(|| {
            let mut palette = Vec::new();
            for &block in self.blocks.section(index) {
                if !palette.contains(&block) {
                    palette.push(block);
                }
            }
            palette
        });
        if !palette.contains(&id) {
            palette.push(id);
        }
        self.top = self.top.max(i32::from(y) + 1);
        self.blocks.set_block(x, y, z, id);
    }
}

/// A world shares immutable BDS assets across its dimensions and generation workers.
pub struct RuntimeBedrock {
    tables: Arc<Tables>,
    terrain: Option<Arc<dyn Generator>>,
    seed: i64,
    dimension: JavaDimension,
    level: u32,
    multipliers: [u32; 2],
    noise: SimplexNoise,
}

impl RuntimeBedrock {
    /// Open an Overworld using the server's installed registries.
    pub fn load(seed: i64, path: &Path) -> Result<Self, String> {
        Self::new(
            path.to_owned().into(),
            seed,
            JavaDimension::Overworld,
            crate::world::made_by::BEDROCK_VERSION,
        )
    }

    /// The distribution version, with the build number when the source records it.
    pub fn version(&self) -> Option<unastar_bedrock_codegen::runtime::Version> {
        self.tables.data.version
    }

    /// Supply a density and biome generator whose proto chunks already use Bedrock IDs.
    pub fn with_terrain(mut self, terrain: Arc<dyn Generator>) -> Self {
        self.terrain = Some(terrain);
        self
    }

    /// Each dimension gets its own PRNG streams and the same resolved pack stack.
    pub(crate) fn new(
        source: BdsSource,
        seed: i64,
        dimension: JavaDimension,
        version: u32,
    ) -> Result<Self, String> {
        let level = if version == 1 {
            mixed_level_seed(seed)
        } else {
            level_seed(seed)
        };
        let mut rng = BedrockRandom::new(level);
        let multipliers = std::array::from_fn(|_| rng.next_non_negative_int() as u32 | 1);
        let tables = source.tables()?;
        Ok(Self {
            tables,
            terrain: None,
            seed,
            dimension,
            level,
            multipliers,
            noise: SimplexNoise::new(&mut rng),
        })
    }

    /// The pack dimension controls biome filters independently of build height.
    fn pack_dimension(&self) -> Dimension {
        match self.dimension {
            JavaDimension::Overworld => Dimension::Overworld,
            JavaDimension::Nether => Dimension::Nether,
            JavaDimension::End => Dimension::End,
        }
    }

    /// The standalone substrate uses a seed field when no density provider was supplied.
    fn substrate(&self, pos: ChunkPos) -> (DenseSurface, QuartBiomes) {
        let dim = self.pack_dimension();
        let biome = self
            .tables
            .data
            .model
            .biomes_in(dim)
            .find(|b| b.id == crate::world::chunk::DEFAULT_BIOME_ID as u16)
            .or_else(|| self.tables.data.model.biomes_in(dim).next())
            .unwrap_or(&self.tables.data.model.biomes[0]);
        let bounds = self.world_bounds();
        let mut biomes = QuartBiomes::filled(biome.id);
        biomes.set_block_bounds(bounds.clone());
        let mut surface = DenseSurface::new(DenseBlocks::filled_with_bounds(
            BlockId::AIR.0,
            BlockStateSpace::Bedrock,
            bounds.clone(),
        ));
        let foundation = match dim {
            Dimension::Overworld => BlockId::STONE,
            Dimension::Nether => BlockId::NETHERRACK,
            Dimension::End => BlockId::END_STONE,
        };
        surface.fill_layers(bounds.start..52, foundation.0);
        if dim != Dimension::End {
            surface.fill_layers(bounds.start..bounds.start + 1, BlockId::BEDROCK.0);
        }
        for x in 0..16u8 {
            for z in 0..16u8 {
                let wx = pos.x * 16 + i32::from(x);
                let wz = pos.z * 16 + i32::from(z);
                let n = self.noise.get_value_2d(wx as f32 / 96., wz as f32 / 96.);
                let height = 64 + (n * 12.) as i32;
                for y in 52..height {
                    surface.write(x, y as i16, z, foundation.0);
                }
            }
        }
        (surface, biomes)
    }

    /// Unaddressable biome IDs must not wrap into a supported biome.
    fn columns(&self, pos: ChunkPos) -> Option<[u16; 256]> {
        self.column_biomes(pos)
            .map(|ids| ids.map(|id| u16::try_from(id).unwrap_or(u16::MAX)))
    }

    /// Replace the exposed foundation using the surface biome of each column.
    fn surface(&self, pos: ChunkPos, biomes: &QuartBiomes, surface: &mut impl Surface) {
        let columns = self.columns(pos);
        let bounds = surface.bounds();
        for x in 0..16u8 {
            for z in 0..16u8 {
                let height = surface.height(x, z);
                let Some(y) = (bounds.start..height.min(bounds.end))
                    .rev()
                    .find(|&y| tables::solid(surface.read(x, y as i16, z)))
                else {
                    continue;
                };
                let id = match &columns {
                    Some(ids) => ids[usize::from(z) * 16 + usize::from(x)],
                    None => biomes.at_block(x, y, z),
                };
                let Some(biome) = self.tables.biome(id) else {
                    continue;
                };
                let Some(materials) = materials(biome) else {
                    continue;
                };
                let sea = if self.dimension == JavaDimension::Nether {
                    32
                } else {
                    63
                };
                for fill in y + 1..sea.min(bounds.end) {
                    if surface.read(x, fill as i16, z) == BlockId::AIR.0 {
                        surface.write(x, fill as i16, z, materials.sea);
                    }
                }
                let block = surface.read(x, y as i16, z);
                if block == BlockId::BEDROCK.0 || block != materials.foundation {
                    continue;
                }
                let submerged = y < sea - 1;
                let top = if submerged {
                    materials.sea_floor
                } else {
                    materials.top
                };
                surface.write(x, y as i16, z, top);
                let depth = if submerged {
                    materials.sea_floor_depth
                } else {
                    3
                };
                for dy in 1..=depth.min(y - bounds.start) {
                    let at = (y - dy) as i16;
                    if surface.read(x, at, z) != materials.foundation {
                        break;
                    }
                    surface.write(x, at, z, materials.mid);
                }
            }
        }
    }
}

/// Match the region adapter: finer columns replace only the origin's quarts.
fn present_biomes(region: &DecorationRegion<'_>, columns: Option<&[u16; 256]>) -> BiomeSet {
    let mut present = BiomeSet::default();
    for (dx, dz) in crate::world::generator::region::SLOT_OFFSETS {
        let ids = match (dx, dz, columns) {
            (0, 0, Some(ids)) => &ids[..],
            _ => region.biome_quarts(dx, dz),
        };
        let mut previous = u16::MAX;
        for &id in ids {
            if id != previous && id < 256 {
                present.insert(id);
            }
            previous = id;
        }
    }
    present
}

/// The overworld-family builders share a common material stack.
fn materials(biome: &Biome) -> Option<Materials> {
    match biome.surface.as_ref()? {
        SurfaceBuilder::Overworld(m)
        | SurfaceBuilder::FrozenOcean(m)
        | SurfaceBuilder::Swamp { materials: m, .. }
        | SurfaceBuilder::Mesa { materials: m, .. } => Some(*m),
        _ => None,
    }
}

impl Generator for RuntimeBedrock {
    fn seed(&self) -> i64 {
        self.seed
    }
    fn world_bounds(&self) -> std::ops::Range<i32> {
        self.terrain
            .as_ref()
            .map_or_else(|| self.dimension.block_bounds(), |base| base.world_bounds())
    }
    fn column_biomes(&self, pos: ChunkPos) -> Option<[u32; 256]> {
        self.terrain.as_ref()?.column_biomes(pos)
    }
    fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
        let (mut surface, biomes) = match &self.terrain {
            Some(base) => match base.dense_terrain(pos) {
                Some((blocks, biomes)) => (DenseSurface::new(blocks), biomes),
                None => {
                    let mut proto = base.generate_proto(pos);
                    self.surface(pos, &proto.biomes, &mut proto.chunk);
                    return proto;
                }
            },
            None => self.substrate(pos),
        };
        self.surface(pos, &biomes, &mut surface);
        ProtoChunk {
            pos,
            chunk: surface.blocks.pack_edited(pos, surface.palettes),
            biomes,
        }
    }
    fn decorates(&self) -> bool {
        !self.tables.rules.is_empty()
    }
    fn decorate(&self, region: &mut DecorationRegion<'_>) {
        let pos = region.origin();
        let seed = (pos.x as u32)
            .wrapping_mul(self.multipliers[0])
            .wrapping_add((pos.z as u32).wrapping_mul(self.multipliers[1]))
            ^ self.level;
        let columns = self.columns(pos);
        let present = present_biomes(region, columns.as_ref());
        let mut world = RegionWorld::new(region);
        if let Some(ids) = columns {
            world = world.with_column_biomes(ids);
        }
        self.tables.decorate(
            &mut world,
            pos,
            self.pack_dimension(),
            self.seed,
            seed,
            present,
        );
    }
    fn block_classes(&self) -> &'static [u8] {
        &tables::CLASSES
    }
    fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
        u32::from(biome)
    }
    fn find_spawn(
        &self,
        chunk_at: &dyn Fn(ChunkPos) -> crate::world::Chunk,
        bounds: WorldBounds,
    ) -> SpawnPoint {
        if let Some(terrain) = &self.terrain {
            return terrain.find_spawn(chunk_at, bounds);
        }
        let pos = bounds.clamp(ChunkPos::new(0, 0));
        let chunk = chunk_at(pos);
        let y = self
            .world_bounds()
            .rev()
            .find(|&y| chunk.get_block(0, y as i16, 0) != BlockId::AIR.0)
            .map_or(64, |y| y + 1);
        SpawnPoint {
            x: pos.x * 16,
            y,
            z: pos.z * 16,
        }
    }
}
