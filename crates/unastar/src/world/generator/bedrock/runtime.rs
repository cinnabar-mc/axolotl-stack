//! A Bedrock surface and decoration pass over Bedrock-ID terrain.

mod placement;
mod scatter;
mod tables;
#[cfg(test)]
mod tests;

use super::adapter::RegionWorld;
use super::rng::BedrockRandom;
use super::simplex::SimplexNoise;
use super::{level_seed, mixed_level_seed};
use crate::world::generator::{
    DecorationRegion, Generator, JavaDimension, NativeBiome, ProtoChunk, SpawnPoint,
    WorldGenRegion, ahead,
};
use crate::world::{ChunkPos, WorldBounds};
use serde::{Deserialize, Serialize};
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
        unastar_data::blocks::by_runtime_id(id).is_some_and(|b| b.solid)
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
    fn substrate(&self, pos: ChunkPos) -> ProtoChunk {
        let dim = self.pack_dimension();
        let biome = self
            .tables
            .data
            .model
            .biomes_in(dim)
            .find(|b| b.id == crate::world::chunk::DEFAULT_BIOME_ID as u16)
            .or_else(|| self.tables.data.model.biomes_in(dim).next())
            .unwrap_or(&self.tables.data.model.biomes[0]);
        let mut proto = ProtoChunk::empty(pos, biome.id);
        let bounds = self.world_bounds();
        proto.chunk.set_block_bounds(bounds.clone());
        proto.biomes.set_block_bounds(bounds.clone());
        let foundation = match dim {
            Dimension::Overworld => BlockId::STONE,
            Dimension::Nether => BlockId::NETHERRACK,
            Dimension::End => BlockId::END_STONE,
        };
        proto.chunk.fill_layers(bounds.start..52, foundation.0);
        if dim != Dimension::End {
            proto
                .chunk
                .fill_layers(bounds.start..bounds.start + 1, BlockId::BEDROCK.0);
        }
        for x in 0..16u8 {
            for z in 0..16u8 {
                let wx = pos.x * 16 + i32::from(x);
                let wz = pos.z * 16 + i32::from(z);
                let n = self.noise.get_value_2d(wx as f32 / 96., wz as f32 / 96.);
                let height = 64 + (n * 12.) as i32;
                for y in 52..height {
                    proto.chunk.set_block(x, y as i16, z, foundation.0);
                }
            }
        }
        proto
    }

    /// Unaddressable biome IDs must not wrap into a supported biome.
    fn columns(&self, pos: ChunkPos) -> Option<[u16; 256]> {
        self.column_biomes(pos)
            .map(|ids| ids.map(|id| u16::try_from(id).unwrap_or(u16::MAX)))
    }

    /// Replace the exposed foundation using the surface biome of each column.
    fn surface(&self, proto: &mut ProtoChunk) {
        let columns = self.columns(proto.pos);
        let bounds = proto.chunk.block_bounds();
        for x in 0..16u8 {
            for z in 0..16u8 {
                let height = i32::from(proto.chunk.height_map().at(x, z));
                let Some(y) = (bounds.start..height.min(bounds.end)).rev().find(|&y| {
                    unastar_data::blocks::by_runtime_id(proto.chunk.get_block(x, y as i16, z))
                        .is_some_and(|block| block.solid)
                }) else {
                    continue;
                };
                let id = match &columns {
                    Some(ids) => ids[usize::from(z) * 16 + usize::from(x)],
                    None => proto.biomes.at_block(x, y, z),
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
                    if proto.chunk.get_block(x, fill as i16, z) == BlockId::AIR.0 {
                        proto.chunk.set_block(x, fill as i16, z, materials.sea);
                    }
                }
                let block = proto.chunk.get_block(x, y as i16, z);
                if block == BlockId::BEDROCK.0 || block != materials.foundation {
                    continue;
                }
                let submerged = y < sea - 1;
                let top = if submerged {
                    materials.sea_floor
                } else {
                    materials.top
                };
                proto.chunk.set_block(x, y as i16, z, top);
                let depth = if submerged {
                    materials.sea_floor_depth
                } else {
                    3
                };
                for dy in 1..=depth.min(y - bounds.start) {
                    let at = (y - dy) as i16;
                    if proto.chunk.get_block(x, at, z) != materials.foundation {
                        break;
                    }
                    proto.chunk.set_block(x, at, z, materials.mid);
                }
            }
        }
    }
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
        let mut proto = match &self.terrain {
            Some(base) => base.generate_proto(pos),
            None => self.substrate(pos),
        };
        self.surface(&mut proto);
        proto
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
        let mut world = RegionWorld::new(region);
        if let Some(ids) = self.columns(pos) {
            world = world.with_column_biomes(ids);
        }
        self.tables
            .decorate(&mut world, pos, self.pack_dimension(), self.seed, seed);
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
