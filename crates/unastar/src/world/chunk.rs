//! Chunk data structures and encoding - Bedrock protocol format.
//!
//! Uses protocol 2168's request mode (`subchunks_count = 0` with an optional
//! sub-chunk limit) to let clients request sub-chunks on demand.

use bytes::{BufMut, BytesMut};
use std::ops::Range;

pub mod pending_ticks;
mod persistent;

use self::pending_ticks::PendingTicks;
use crate::registry::BlockRegistry;
use crate::registry::block::Unshaped;
use crate::world::block_entity::BlockEntity;
use crate::world::generator::{NativeBiome, QuartBiomes};
use crate::world::inhabitants::Inhabitant;
use crate::world::known_structures::{Known, KnownStructure};
use crate::world::light::LightLog;
use unastar_data::light::BlockLight;

/// Legacy sub-chunk request-mode sentinels retained for callers targeting
/// older Valentine protocol versions. Protocol 2168 no longer encodes these
/// negative values in `LevelChunkPacket`; its request mode is represented by
/// `subchunks_count = 0` and `client_request_sub_chunk_limit`.
pub mod request_mode {
    /// Client requests sub-chunks on demand via `SubChunkRequest`.
    pub const LIMITED: i32 = -2;

    /// Legacy mode: all sub-chunks sent inline.
    pub const LEGACY: i32 = -1;
}

/// Sub-chunks a chunk stores ([`Chunk::SECTIONS`] outside this module).
pub(in crate::world) const SUBCHUNK_COUNT: u16 = 24;

/// The lowest block a chunk stores. Where a dimension's blocks begin is for
/// [`build_range`](crate::dimension::build_range) to say, not for this.
pub(in crate::world) const MIN_Y: i32 = -64;

/// The most layers a chunk stores.
const MAX_LAYERS: u32 = SUBCHUNK_COUNT as u32 * 16;

/// Blocks per subchunk dimension.
pub const SUBCHUNK_SIZE: usize = 16;

/// Total blocks per subchunk.
pub const BLOCKS_PER_SUBCHUNK: usize = SUBCHUNK_SIZE * SUBCHUNK_SIZE * SUBCHUNK_SIZE;

/// Sub-chunk version for network encoding.
const SUBCHUNK_VERSION: u8 = 9;

/// Biome of a new chunk before a generator sets one: Bedrock `plains`.
pub const DEFAULT_BIOME_ID: u32 = 1;

/// Bytes of the height map at the start of a Data3D value (256 x i16); every
/// Bedrock Data3D value is at least this long.
pub const DATA3D_HEIGHTMAP_LEN: usize = 512;

/// Data3D biome section header meaning "same biomes as the section below".
const DATA3D_COPY_PREVIOUS: u8 = 0xFF;

/// Block runtime IDs fetched from the shared vanilla block registry.
/// Uses default runtime state IDs from normalized generated block data.
pub mod blocks {
    use crate::registry::BlockRegistry;
    use std::collections::HashMap;
    use std::sync::LazyLock;

    /// Lookup a block's default state ID by string ID.
    fn lookup(name: &str) -> u32 {
        let registry = BlockRegistry::vanilla();
        registry
            .default_state_id_by_name(name)
            .or_else(|| registry.default_state_id_by_name("minecraft:air"))
            .unwrap_or(0)
    }

    /// Pre-built block name -> ID lookup map for surface rules.
    /// This provides O(1) lookup for generated surface rules.
    static BLOCK_LOOKUP: LazyLock<HashMap<String, u32>> = LazyLock::new(|| {
        let mut map = HashMap::new();
        for block in BlockRegistry::vanilla().iter() {
            map.insert(block.string_id.clone(), block.default_state_id);
        }
        map
    });

    /// Get block ID by name. Returns AIR if not found.
    ///
    /// This is the primary lookup function for surface rules.
    /// It uses a pre-built HashMap for O(1) lookup.
    #[inline]
    pub fn get_block_id(name: &str) -> u32 {
        BLOCK_LOOKUP.get(name).copied().unwrap_or(*AIR)
    }

    // Core blocks
    pub static AIR: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:air"));
    pub static STONE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:stone"));
    pub static DIRT: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:dirt"));
    pub static GRASS_BLOCK: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:grass_block"));
    pub static BEDROCK: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:bedrock"));

    // Water and sand
    pub static WATER: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:water"));
    /// The water a plant brings itself (`server::game::liquids::stored`).
    pub static FLOWING_WATER: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:flowing_water"));
    pub static LAVA: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:lava"));
    pub static SAND: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:sand"));
    pub static GRAVEL: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:gravel"));

    // Trees - Oak
    pub static OAK_LOG: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:oak_log"));
    pub static OAK_LEAVES: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:oak_leaves"));

    // Trees - Birch
    pub static BIRCH_LOG: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:birch_log"));
    pub static BIRCH_LEAVES: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:birch_leaves"));

    // Trees - Spruce
    pub static SPRUCE_LOG: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:spruce_log"));
    pub static SPRUCE_LEAVES: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:spruce_leaves"));
    pub static SPRUCE_PLANKS: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:spruce_planks"));

    // Mountain blocks
    pub static SNOW_BLOCK: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:snow"));
    pub static PACKED_ICE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:packed_ice"));
    pub static COBBLESTONE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:cobblestone"));

    // Desert/Mesa
    pub static SANDSTONE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:sandstone"));
    pub static RED_SAND: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:red_sand"));
    pub static TERRACOTTA: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:terracotta"));

    // Flowers and plants
    pub static GRASS: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:short_grass"));
    pub static TALL_GRASS: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:tall_grass"));
    pub static DANDELION: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:dandelion"));
    pub static POPPY: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:poppy"));
    pub static CORNFLOWER: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:cornflower"));
    pub static OXEYE_DAISY: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:oxeye_daisy"));
    pub static AZURE_BLUET: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:azure_bluet"));
    pub static LILY_OF_THE_VALLEY: LazyLock<u32> =
        LazyLock::new(|| lookup("minecraft:lily_of_the_valley"));

    // Clay for rivers
    pub static CLAY: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:clay"));

    // Trees - Jungle
    pub static JUNGLE_LOG: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:jungle_log"));
    pub static JUNGLE_LEAVES: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:jungle_leaves"));

    // Trees - Dark Oak
    pub static DARK_OAK_LOG: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:dark_oak_log"));
    pub static DARK_OAK_LEAVES: LazyLock<u32> =
        LazyLock::new(|| lookup("minecraft:dark_oak_leaves"));

    // Trees - Acacia
    pub static ACACIA_LOG: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:acacia_log"));
    pub static ACACIA_LEAVES: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:acacia_leaves"));

    // Swamp
    pub static VINE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:vine"));
    pub static LILY_PAD: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:waterlily"));

    // Mushrooms
    pub static RED_MUSHROOM: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:red_mushroom"));
    pub static BROWN_MUSHROOM: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:brown_mushroom"));

    // Coarse dirt for savanna
    pub static COARSE_DIRT: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:coarse_dirt"));

    // Stone variants (underground variety)
    pub static GRANITE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:granite"));
    pub static DIORITE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:diorite"));
    pub static ANDESITE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:andesite"));
    pub static DEEPSLATE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:deepslate"));
    pub static TUFF: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:tuff"));

    // Ores
    pub static COAL_ORE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:coal_ore"));
    pub static IRON_ORE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:iron_ore"));
    pub static COPPER_ORE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:copper_ore"));
    pub static GOLD_ORE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:gold_ore"));
    pub static REDSTONE_ORE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:redstone_ore"));
    pub static LAPIS_ORE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:lapis_ore"));
    pub static DIAMOND_ORE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:diamond_ore"));
    pub static EMERALD_ORE: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:emerald_ore"));

    // Deepslate ores
    pub static DEEPSLATE_COAL_ORE: LazyLock<u32> =
        LazyLock::new(|| lookup("minecraft:deepslate_coal_ore"));
    pub static DEEPSLATE_IRON_ORE: LazyLock<u32> =
        LazyLock::new(|| lookup("minecraft:deepslate_iron_ore"));
    pub static DEEPSLATE_COPPER_ORE: LazyLock<u32> =
        LazyLock::new(|| lookup("minecraft:deepslate_copper_ore"));
    pub static DEEPSLATE_GOLD_ORE: LazyLock<u32> =
        LazyLock::new(|| lookup("minecraft:deepslate_gold_ore"));
    pub static DEEPSLATE_REDSTONE_ORE: LazyLock<u32> =
        LazyLock::new(|| lookup("minecraft:deepslate_redstone_ore"));
    pub static DEEPSLATE_LAPIS_ORE: LazyLock<u32> =
        LazyLock::new(|| lookup("minecraft:deepslate_lapis_ore"));
    pub static DEEPSLATE_DIAMOND_ORE: LazyLock<u32> =
        LazyLock::new(|| lookup("minecraft:deepslate_diamond_ore"));
    pub static DEEPSLATE_EMERALD_ORE: LazyLock<u32> =
        LazyLock::new(|| lookup("minecraft:deepslate_emerald_ore"));

    // Raw ore blocks (for large ore veins)
    pub static RAW_COPPER_BLOCK: LazyLock<u32> =
        LazyLock::new(|| lookup("minecraft:raw_copper_block"));
    pub static RAW_IRON_BLOCK: LazyLock<u32> = LazyLock::new(|| lookup("minecraft:raw_iron_block"));
}

/// Height map for a chunk - tracks highest light-blocking block per column.
///
/// This is critical for sub-chunk rendering - the client uses heightmap data
/// to determine lighting and which surfaces to render.
#[derive(Debug, Clone)]
pub struct HeightMap {
    /// Highest light-blocking Y coordinate for each (x, z) column.
    /// Index = (z << 4) | x (256 values total)
    /// Value is the absolute Y coordinate of the first air block above the highest light blocker
    /// (e.g., 16 for a solid column up to Y=15).
    data: [i16; 256],
}

impl HeightMap {
    /// Create a new height map initialized to minimum world Y.
    pub fn new() -> Self {
        Self {
            data: [MIN_Y as i16; 256],
        }
    }

    /// Get the height at a specific column.
    #[inline]
    pub fn at(&self, x: u8, z: u8) -> i16 {
        self.data[((z as usize) << 4) | (x as usize)]
    }

    /// Set the height at a specific column.
    #[inline]
    pub fn set(&mut self, x: u8, z: u8, y: i16) {
        self.data[((z as usize) << 4) | (x as usize)] = y;
    }

    /// Sections outside these heights have the same clamped samples in both maps.
    pub(crate) fn changed_sections(&self, previous: &Self) -> Range<i32> {
        let (mut low, mut high) = (i16::MAX, i16::MIN);
        for (&now, &was) in self.data.iter().zip(&previous.data) {
            if now != was {
                low = low.min(now).min(was);
                high = high.max(now).max(was);
            }
        }
        (i32::from(low) >> 4)..((i32::from(high) >> 4) + 1)
    }

    /// Calculate heightmap data for a specific sub-chunk index.
    ///
    /// Returns (type, data) where:
    /// - TooHigh: all columns have their surface above this subchunk
    /// - TooLow: all columns have their surface below this subchunk
    /// - HasData: mixed heights, returns 256 i8 values (cast to u8 for wire format)
    ///
    /// Values in the data array:
    /// - -1 (0xFF as u8): surface is below this subchunk
    /// - 0-15: relative Y within this subchunk
    /// - 16: surface is above this subchunk
    pub fn for_subchunk(&self, sub_y_index: i32) -> (HeightMapType, Option<[u8; 256]>) {
        let subchunk_min_y = sub_y_index * 16;
        let subchunk_max_y = subchunk_min_y + 15;

        let mut all_above = true;
        let mut all_below = true;

        for z in 0u8..16 {
            for x in 0u8..16 {
                let height = self.at(x, z) as i32;

                if height > subchunk_max_y {
                    // Heightmap is above this subchunk.
                    all_below = false;
                } else if height < subchunk_min_y {
                    // Heightmap is below this subchunk.
                    all_above = false;
                } else {
                    // Heightmap is within this subchunk.
                    all_above = false;
                    all_below = false;
                }
            }
        }

        if all_above {
            // All columns have surface above this subchunk
            (HeightMapType::TooHigh, None)
        } else if all_below {
            // All columns have surface below this subchunk
            (HeightMapType::TooLow, None)
        } else {
            // Mixed - surface is somewhere in this subchunk for some columns
            // Now using proper FixedArray encoding
            let mut data = [0u8; 256];
            for z in 0u8..16 {
                for x in 0u8..16 {
                    let idx = ((z as usize) << 4) | (x as usize);
                    let height = self.at(x, z) as i32;

                    let relative = if height < subchunk_min_y {
                        -1i8
                    } else if height > subchunk_max_y {
                        16i8
                    } else {
                        (height - subchunk_min_y) as i8
                    };
                    data[idx] = relative as u8;
                }
            }
            (HeightMapType::HasData, Some(data))
        }
    }
}

impl Default for HeightMap {
    fn default() -> Self {
        Self::new()
    }
}

/// Height map type for sub-chunk responses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeightMapType {
    /// All columns have surface above this subchunk
    TooHigh,
    /// All columns have surface below this subchunk
    TooLow,
    /// Mixed - includes 256 bytes of height data
    HasData,
}

/// Identity domain of a chunk's single paletted block storage.
///
/// Java generation keeps canonical Java states through every stage. Conversion is
/// deliberately one-way, at the Bedrock storage/network boundary.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BlockStateSpace {
    #[default]
    Bedrock,
    #[cfg(feature = "java-data")]
    Java,
}

impl BlockStateSpace {
    /// Only source-native chunks need conversion before storage.
    pub(crate) fn is_java(self) -> bool {
        self != Self::Bedrock
    }

    pub fn air(self) -> u32 {
        match self {
            Self::Bedrock => *blocks::AIR,
            #[cfg(feature = "java-data")]
            Self::Java => u32::from(unastar_noise::features::java_blocks::states::AIR.0),
        }
    }

    fn default_biome(self) -> u32 {
        match self {
            Self::Bedrock => DEFAULT_BIOME_ID,
            #[cfg(feature = "java-data")]
            Self::Java => u32::from(unastar_noise::java_biomes::JavaBiome::Plains as u16),
        }
    }

    #[inline]
    pub fn is_air(self, state: u32) -> bool {
        match self {
            Self::Bedrock => state == *blocks::AIR,
            #[cfg(feature = "java-data")]
            Self::Java => {
                unastar_noise::java_blocks::JAVA_STATE_CLASSES[state as usize]
                    & unastar_noise::block_class::AIR
                    != 0
            }
        }
    }

    #[inline]
    pub fn to_bedrock(self, state: u32) -> u32 {
        match self {
            Self::Bedrock => state,
            #[cfg(feature = "java-data")]
            Self::Java => unastar_noise::java_blocks::JAVA_TO_BEDROCK[state as usize],
        }
    }

    pub(crate) fn same_block(self, old: u32, new: u32) -> bool {
        match self {
            Self::Bedrock => same_bedrock_block(old, new),
            #[cfg(feature = "java-data")]
            Self::Java => {
                use unastar_noise::features::JavaState;
                JavaState(u16::try_from(old).expect("Java state id overflow")).block()
                    == JavaState(u16::try_from(new).expect("Java state id overflow")).block()
            }
        }
    }
}

/// Identifies one state of a chunk's contents for caches of derived data (the
/// network encoding). Every mutation of the chunk changes it, and two chunks
/// never share one: each chunk (and each clone) gets its own id, so a clone
/// edited apart from its original cannot collide with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkRevision {
    id: u64,
    edits: u64,
}

impl ChunkRevision {
    fn fresh() -> Self {
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            edits: 0,
        }
    }
}

/// The revision a chunk carries; cloning it starts a new identity.
#[derive(Debug)]
struct RevisionCounter {
    current: ChunkRevision,
    pending: parking_lot::Mutex<NetworkEdits>,
}

/// One consumer can use the mask. A different base always gets a full snapshot.
#[derive(Debug)]
struct NetworkEdits {
    base: ChunkRevision,
    dirty_subchunks: u32,
}

impl RevisionCounter {
    fn new() -> Self {
        let current = ChunkRevision::fresh();
        Self {
            current,
            pending: parking_lot::Mutex::new(NetworkEdits {
                base: current,
                dirty_subchunks: 0,
            }),
        }
    }

    /// Bulk edits may also replace biomes, bounds or the block id space.
    fn touch(&mut self) {
        self.mark(u32::MAX);
    }

    /// The mask is relative to physical storage, including in shorter dimensions.
    fn section(&mut self, y: i32) {
        if Chunk::STORAGE.contains(&y) {
            self.mark(1 << ((y - MIN_Y) >> 4));
        }
    }

    fn mark(&mut self, mask: u32) {
        self.current.edits = self.current.edits.wrapping_add(1);
        self.pending.get_mut().dirty_subchunks |= mask;
    }
}

impl Clone for RevisionCounter {
    fn clone(&self) -> Self {
        Self::new()
    }
}

/// A chunk with fixed physical storage and explicit logical dimension build bounds.
#[derive(Debug, Clone)]
pub struct Chunk {
    pub x: i32,
    pub z: i32,
    state_space: BlockStateSpace,
    bounds: Range<i32>,
    /// Sub-chunks (index 0 = Y=-64 to Y=-48, etc.)
    sub_chunks: Vec<SubChunk>,
    /// Source-edition biome ids per sub-chunk, using Bedrock's 16x16x16 layout.
    biomes: Vec<PalettedStorage>,
    /// Sparse actors; an empty chunk allocates no actor storage.
    block_entities: Vec<BlockEntity>,
    /// Height map tracking highest light-blocking block per column
    height_map: HeightMap,
    /// Whether height map needs recalculation (reserved for future lazy recalculation)
    #[allow(dead_code)]
    recalculate_height_map: bool,
    /// Changes on every mutation; see [`ChunkRevision`].
    revision: RevisionCounter,
    /// Cells whose light changed, for `world::light`; off until the chunk is
    /// loaded into the world.
    light_log: LightLog,
    /// What its stored record has outside `bounds` ([`Self::confine_stored`]).
    outside: Option<Box<Outside>>,
    /// The generated structures that reach into it; `None` when nobody said.
    structures: Option<Known>,
    /// Who the generator made with its structures, until they are in the world
    /// (`world::inhabitants`). Never saved.
    inhabitants: Vec<Inhabitant>,
    /// Which of its blocks are from a game that did not save how they meet their
    /// neighbours, until that is worked out (`server::game::upgraded`). Saved beside it.
    unshaped: Unshaped,
    /// It is worked out but for the blocks at the border, whose neighbours were not there.
    only_border: bool,
    /// See [`Self::set_populated`]. Never saved.
    populated: bool,
    /// What its blocks wait for, on the way from storage or to it
    /// (`server::game::waits`); a chunk of the world keeps none here.
    pending: PendingTicks,
}

/// What a column was stored with outside the heights its dimension has blocks
/// at: from a world that once ran that dimension alone, with the Overworld's
/// heights. No client can be shown it, so nothing in the game sees it, but it is
/// saved again as it was.
#[derive(Debug, Clone)]
struct Outside {
    /// The records of the sections, by y index.
    sections: Vec<(i8, Vec<u8>)>,
    block_entities: Vec<BlockEntity>,
}

/// A section's liquid storage (Bedrock's second block layer).
///
/// Once a section has one it keeps it, also after its last liquid cell is
/// gone, as BDS does: BDS keeps saving the second storage of such a section
/// (all air, its palette `[air, water]` or compacted to `[air]`), so a record it
/// saved that way is written back byte for byte.
#[derive(Debug, Clone)]
struct SecondaryStorage {
    storage: PalettedStorage,
    /// Cells that are not air.
    non_air: u16,
}

impl SecondaryStorage {
    fn decoded(storage: PalettedStorage) -> Result<Box<Self>, String> {
        let non_air = if storage.size == PaletteSize::Bits0 {
            if storage.palette[0] == *blocks::AIR {
                0
            } else {
                BLOCKS_PER_SUBCHUNK as u16
            }
        } else {
            let mut count = 0u16;
            for x in 0..16 {
                for z in 0..16 {
                    for y in 0..16 {
                        let index = storage.get_palette_index(x, y, z) as usize;
                        let block = storage
                            .palette
                            .get(index)
                            .ok_or("secondary storage index is outside its palette")?;
                        count += u16::from(*block != *blocks::AIR);
                    }
                }
            }
            count
        };
        Ok(Box::new(Self { storage, non_air }))
    }
}

/// What [`Chunk::changes_since`] found.
#[derive(Debug, Default)]
pub struct SectionChanges<'a> {
    /// World position, layer (1: the liquid) and state.
    pub blocks: Vec<([i32; 3], u8, u32)>,
    pub actors: Vec<&'a BlockEntity>,
}

/// A single 16x16x16 sub-chunk.
///
/// Like Java's `LevelChunkSection`, it counts primary cells that are not air in
/// the owning chunk's identity domain. A section with no such cell reads as plain
/// air everywhere and ignores plain-air writes, so carved `cave_air` stored in an
/// all-air section stays in storage but is observed as `air` until a non-air block
/// enters the section. Bedrock sections only ever store `AIR` when the count is
/// zero, so the same reads and writes are no-ops there.
#[derive(Debug, Clone)]
pub struct SubChunk {
    /// Primary block storage in this chunk's declared identity domain.
    storage: PalettedStorage,
    /// Bedrock underlying liquid; absent sections allocate no secondary storage.
    secondary: Option<Box<SecondaryStorage>>,
    /// Primary cells whose state is not air in the owning chunk's domain.
    non_air: u16,
    /// Whether a cell of either layer changed since the section was decoded
    /// or created. A changed section is saved with compacted palettes, as BDS
    /// saves the sections it changed when a chunk unloads; an unchanged one is
    /// saved exactly as it was read (see [`SubChunk::encode_disk`]).
    changed: bool,
}

/// Valid bit widths for block storage (matches Bedrock protocol).
/// Note: 7 is skipped because 32/7 = 4.57 wastes too much padding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PaletteSize {
    Bits0 = 0,   // Single value, no indices
    Bits1 = 1,   // 2 palette entries max
    Bits2 = 2,   // 4 palette entries max
    Bits3 = 3,   // 8 palette entries max
    Bits4 = 4,   // 16 palette entries max
    Bits5 = 5,   // 32 palette entries max
    Bits6 = 6,   // 64 palette entries max
    Bits8 = 8,   // 256 palette entries max
    Bits16 = 16, // 65536 palette entries max
}

// Dispatch once per section so the word loops have constant shifts and strides.
macro_rules! with_index_width {
    ($size:expr, $function:ident($($arg:expr),+)) => {
        match $size {
            PaletteSize::Bits0 => unreachable!("uniform storage has no indices"),
            PaletteSize::Bits1 => $function::<1>($($arg),+),
            PaletteSize::Bits2 => $function::<2>($($arg),+),
            PaletteSize::Bits3 => $function::<3>($($arg),+),
            PaletteSize::Bits4 => $function::<4>($($arg),+),
            PaletteSize::Bits5 => $function::<5>($($arg),+),
            PaletteSize::Bits6 => $function::<6>($($arg),+),
            PaletteSize::Bits8 => $function::<8>($($arg),+),
            PaletteSize::Bits16 => $function::<16>($($arg),+),
        }
    };
}

impl PaletteSize {
    /// Number of u32 words needed for 4096 block indices.
    pub const fn word_count(self) -> usize {
        match self {
            Self::Bits0 => 0,
            Self::Bits1 => 128,   // 4096 / 32
            Self::Bits2 => 256,   // 4096 / 16
            Self::Bits3 => 410,   // ceil(4096 / 10) - 10 indices per word
            Self::Bits4 => 512,   // 4096 / 8
            Self::Bits5 => 683,   // ceil(4096 / 6) - 6 indices per word
            Self::Bits6 => 820,   // ceil(4096 / 5) - 5 indices per word
            Self::Bits8 => 1024,  // 4096 / 4
            Self::Bits16 => 2048, // 4096 / 2
        }
    }

    /// Indices that fit per u32 word.
    pub const fn indices_per_word(self) -> usize {
        match self {
            Self::Bits0 => 0,
            Self::Bits1 => 32,
            Self::Bits2 => 16,
            Self::Bits3 => 10,
            Self::Bits4 => 8,
            Self::Bits5 => 6,
            Self::Bits6 => 5,
            Self::Bits8 => 4,
            Self::Bits16 => 2,
        }
    }

    /// The rounded-up reciprocal is exact over all 4096 XZY indices.
    #[inline]
    fn location(self, index: usize) -> (usize, usize) {
        const LAYOUT: [(u64, usize); 17] = {
            let mut table = [(0, 0); 17];
            let mut bits = 1;
            while bits <= 16 {
                let slots = 32 / bits;
                table[bits] = ((1u64 << 32).div_ceil(slots as u64), slots);
                bits += 1;
            }
            table
        };
        let (reciprocal, slots) = LAYOUT[self as usize];
        let word = ((index as u64 * reciprocal) >> 32) as usize;
        (word, (index - word * slots) * self as usize)
    }

    /// Start each word on a fresh index and zero its unused high bits.
    fn pack(self, indices: &[u16; BLOCKS_PER_SUBCHUNK]) -> Vec<u32> {
        fn words<const BITS: usize>(indices: &[u16]) -> Vec<u32> {
            indices
                .chunks(32 / BITS)
                .map(|group| {
                    let mut word = 0;
                    for (i, &index) in group.iter().enumerate() {
                        word |= u32::from(index) << (i * BITS);
                    }
                    word
                })
                .collect()
        }
        if self == Self::Bits0 {
            return Vec::new();
        }
        with_index_width!(self, words(indices))
    }

    /// Minimum size needed for a palette length.
    pub fn from_palette_len(len: usize) -> Self {
        match len {
            0..=1 => Self::Bits0,
            2 => Self::Bits1,
            3..=4 => Self::Bits2,
            5..=8 => Self::Bits3,
            9..=16 => Self::Bits4,
            17..=32 => Self::Bits5,
            33..=64 => Self::Bits6,
            65..=256 => Self::Bits8,
            _ => Self::Bits16,
        }
    }

    /// Parse from wire format bits value.
    pub fn from_bits(bits: u8) -> Option<Self> {
        match bits {
            0 => Some(Self::Bits0),
            1 => Some(Self::Bits1),
            2 => Some(Self::Bits2),
            3 => Some(Self::Bits3),
            4 => Some(Self::Bits4),
            5 => Some(Self::Bits5),
            6 => Some(Self::Bits6),
            8 => Some(Self::Bits8),
            16 => Some(Self::Bits16),
            _ => None,
        }
    }
}

/// Bit-packed block storage using variable-width indices.
///
/// Memory usage (indices only):
/// - 0 bits: 0 bytes (single block type)
/// - 4 bits: 2,048 bytes (typical terrain)
/// - 8 bits: 4,096 bytes (complex areas)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PalettedStorage {
    /// Palette of unique runtime block IDs.
    palette: Vec<u32>,
    /// Current bit width (determines storage format).
    size: PaletteSize,
    /// Bit-packed indices into palette. Empty when size == Bits0.
    indices: Vec<u32>,
}

impl Chunk {
    /// Heap payload of generated terrain, before storage and live-world state.
    pub(super) fn terrain_heap_bytes(&self) -> usize {
        let palette = |storage: &PalettedStorage| {
            (storage.palette.capacity() + storage.indices.capacity()) * size_of::<u32>()
        };
        let mut bytes = self.sub_chunks.capacity() * size_of::<SubChunk>()
            + self.biomes.capacity() * size_of::<PalettedStorage>()
            + self.biomes.iter().map(palette).sum::<usize>()
            + self.inhabitants.capacity() * size_of::<Inhabitant>()
            + self.block_entities.capacity() * size_of::<BlockEntity>();
        for section in &self.sub_chunks {
            bytes += palette(&section.storage);
            if let Some(layer) = &section.secondary {
                bytes += size_of::<SecondaryStorage>() + palette(&layer.storage);
            }
        }
        for actor in &self.block_entities {
            bytes += actor.bedrock_bytes().map_or(0, <[u8]>::len);
        }
        bytes
    }

    /// The heights a chunk has memory for, whatever its dimension. Which
    /// heights blocks can be at is the dimension's to say
    /// ([`DimensionRules::build`](crate::dimension::DimensionRules)).
    pub const STORAGE: Range<i32> = MIN_Y..MIN_Y + SUBCHUNK_COUNT as i32 * 16;

    /// The sections a chunk has memory for.
    pub const SECTIONS: usize = SUBCHUNK_COUNT as usize;

    /// Start the next edit interval as the worker takes its snapshot.
    pub(crate) fn take_network_edits(&self, base: Option<ChunkRevision>) -> Option<u32> {
        const { assert!(Chunk::SECTIONS < u32::BITS as usize) };
        let mut edits = self.revision.pending.lock();
        let mask = std::mem::take(&mut edits.dirty_subchunks);
        let previous = std::mem::replace(&mut edits.base, self.revision());
        (base == Some(previous) && mask != u32::MAX).then_some(mask)
    }

    /// Copy only the section storage and actors a background encoding needs.
    pub(crate) fn network_section(&self, index: usize) -> NetworkSection {
        let y = (MIN_Y >> 4) + index as i32;
        let actors: Vec<_> = self
            .block_entities
            .iter()
            .filter(|actor| actor.position()[1] >> 4 == y)
            .cloned()
            .collect();
        let blocks = (!actors.is_empty() || !self.is_subchunk_empty(y))
            .then(|| self.sub_chunks[index].clone());
        NetworkSection { y, blocks, actors }
    }

    /// Create a new empty chunk at the given coordinates.
    pub fn new(x: i32, z: i32) -> Self {
        Self::new_in_space(x, z, BlockStateSpace::Bedrock)
    }

    /// Create an empty chunk in an explicit source-native block-state domain.
    pub fn new_in_space(x: i32, z: i32, state_space: BlockStateSpace) -> Self {
        Self::new_with_bounds(
            x,
            z,
            state_space,
            MIN_Y..MIN_Y + i32::from(SUBCHUNK_COUNT) * 16,
        )
    }

    /// Empty native chunk with legal build bounds inside the shared physical storage.
    pub fn new_with_bounds(
        x: i32,
        z: i32,
        state_space: BlockStateSpace,
        bounds: Range<i32>,
    ) -> Self {
        Self::assert_bounds(&bounds);
        let sub_chunks = (0..SUBCHUNK_COUNT)
            .map(|_| {
                SubChunk::with_storage(
                    PalettedStorage::single_block(state_space.air()),
                    None,
                    state_space,
                )
            })
            .collect();

        let biomes = (0..SUBCHUNK_COUNT)
            .map(|_| PalettedStorage::single_block(state_space.default_biome()))
            .collect();

        Self {
            x,
            z,
            state_space,
            height_map: HeightMap {
                data: [bounds.start as i16; 256],
            },
            bounds,
            sub_chunks,
            biomes,
            block_entities: Vec::new(),
            recalculate_height_map: false,
            revision: RevisionCounter::new(),
            light_log: LightLog::default(),
            outside: None,
            structures: None,
            inhabitants: Vec::new(),
            unshaped: Unshaped::default(),
            only_border: false,
            populated: false,
            pending: PendingTicks::default(),
        }
    }

    /// Build a chunk from a flat block array indexed `((y - MIN_Y) * 16 + z) * 16 + x`
    /// (`SUBCHUNK_COUNT * 4096` entries), in the explicitly supplied identity domain.
    pub fn from_dense(x: i32, z: i32, blocks: &[u32], state_space: BlockStateSpace) -> Self {
        Self::from_dense_with_bounds(
            x,
            z,
            blocks,
            state_space,
            MIN_Y..MIN_Y + i32::from(SUBCHUNK_COUNT) * 16,
        )
    }

    /// Pack fixed-size dense storage, retaining only the actual dimension's sections.
    pub fn from_dense_with_bounds(
        x: i32,
        z: i32,
        blocks: &[u32],
        state_space: BlockStateSpace,
        bounds: Range<i32>,
    ) -> Self {
        Self::pack_dense(x, z, blocks, state_space, bounds, Default::default())
    }

    /// Edited sections retain their original palette followed by first writes.
    pub(super) fn pack_dense(
        x: i32,
        z: i32,
        blocks: &[u32],
        state_space: BlockStateSpace,
        bounds: Range<i32>,
        palettes: [Option<Vec<u32>>; Self::SECTIONS],
    ) -> Self {
        Self::assert_bounds(&bounds);
        assert_eq!(
            blocks.len(),
            SUBCHUNK_COUNT as usize * BLOCKS_PER_SUBCHUNK,
            "dense chunk has the wrong size"
        );
        let sub_chunks: Vec<_> = blocks
            .chunks_exact(BLOCKS_PER_SUBCHUNK)
            .zip(palettes)
            .enumerate()
            .map(|(index, (section, palette))| {
                let changed = palette.is_some();
                let storage = if bounds.contains(&(MIN_Y + index as i32 * 16)) {
                    PalettedStorage::pack_yzx(section, palette.unwrap_or_default())
                } else {
                    PalettedStorage::single_block(state_space.air())
                };
                let non_air = if storage.size == PaletteSize::Bits0 {
                    u16::from(!state_space.is_air(storage.palette[0])) * BLOCKS_PER_SUBCHUNK as u16
                } else {
                    section
                        .iter()
                        .filter(|&&id| !state_space.is_air(id))
                        .count() as u16
                };
                SubChunk {
                    storage,
                    secondary: None,
                    non_air,
                    changed,
                }
            })
            .collect();
        let mut height_map = HeightMap {
            data: [bounds.start as i16; 256],
        };
        let end = sub_chunks
            .iter()
            .rposition(|sub| sub.non_air != 0)
            .map_or(0, |i| (i + 1) * 16);
        for lz in 0..16usize {
            for lx in 0..16usize {
                let top = ((bounds.start - MIN_Y) as usize..end)
                    .rev()
                    .find(|&y| !state_space.is_air(blocks[(y * 16 + lz) * 16 + lx]));
                if let Some(y) = top {
                    height_map.set(lx as u8, lz as u8, (y as i32 + MIN_Y + 1) as i16);
                }
            }
        }
        let biomes = (0..SUBCHUNK_COUNT)
            .map(|_| PalettedStorage::single_block(state_space.default_biome()))
            .collect();
        Self {
            x,
            z,
            state_space,
            bounds,
            sub_chunks,
            biomes,
            block_entities: Vec::new(),
            height_map,
            recalculate_height_map: false,
            revision: RevisionCounter::new(),
            light_log: LightLog::default(),
            outside: None,
            structures: None,
            inhabitants: Vec::new(),
            unshaped: Unshaped::default(),
            only_border: false,
            populated: false,
            pending: PendingTicks::default(),
        }
    }

    /// Keep the native palette order and empty secondary layers across eviction.
    pub(in crate::world) fn native_layers(&self) -> Vec<u8> {
        let mut out = BytesMut::new();
        for height in self.height_map.data {
            out.put_i16_le(height);
        }
        for section in &self.sub_chunks {
            out.put_u8(u8::from(section.changed));
            out.put_u8(u8::from(section.secondary.is_some()));
            section.storage.encode(&mut out, std::convert::identity);
            if let Some(layer) = &section.secondary {
                layer.storage.encode(&mut out, std::convert::identity);
            }
        }
        out.to_vec()
    }

    /// Read source ids directly, without a conversion through Bedrock states.
    pub(in crate::world) fn restore_native_layers(
        &mut self,
        mut data: &[u8],
    ) -> std::io::Result<()> {
        use std::io::{Error, Read};
        for height in &mut self.height_map.data {
            let mut pair = [0; 2];
            data.read_exact(&mut pair)?;
            *height = i16::from_le_bytes(pair);
        }
        for section in &mut self.sub_chunks {
            let mut flags = [0; 2];
            data.read_exact(&mut flags)?;
            let (storage, n) = PalettedStorage::decode_runtime(data).map_err(Error::other)?;
            data = &data[n..];
            let secondary = if flags[1] != 0 {
                let (storage, n) = PalettedStorage::decode_runtime(data).map_err(Error::other)?;
                data = &data[n..];
                Some(SecondaryStorage::decoded(storage).map_err(Error::other)?)
            } else {
                None
            };
            *section = SubChunk::with_storage(storage, secondary, self.state_space);
            section.changed = flags[0] != 0;
        }
        if !data.is_empty() {
            return Err(Error::other("trailing native layers"));
        }
        Ok(())
    }

    /// Structure inhabitants still waiting for their chunk to load.
    pub(in crate::world) fn inhabitants(&self) -> &[Inhabitant] {
        &self.inhabitants
    }

    /// These came with a structure in this chunk.
    pub fn add_inhabitants(&mut self, inhabitants: &[Inhabitant]) {
        self.inhabitants.extend_from_slice(inhabitants);
    }

    /// Which blocks of it do not say yet how they meet their neighbours.
    pub(crate) fn unshaped(&self) -> Unshaped {
        self.unshaped
    }

    /// Where those blocks are.
    pub(crate) fn unshaped_cells(&self) -> Vec<glam::IVec3> {
        let blocks = BlockRegistry::vanilla();
        let wanted = |state| {
            let entry = blocks.get_by_runtime_id(state);
            entry.is_some_and(|entry| self.unshaped.includes(entry))
        };
        let mut cells = Vec::new();
        self.for_each_block(wanted, |cell, _| cells.push(cell));
        if self.only_border {
            let at_border = |at: i32| matches!(at & 15, 0 | 15);
            cells.retain(|cell| at_border(cell.x) || at_border(cell.z));
        }
        cells
    }

    /// They say it now, all or all but those at the border.
    pub(crate) fn note_shaped(&mut self, all: bool) {
        self.only_border = !all;
        if all {
            self.unshaped = Unshaped::default();
        }
    }

    /// What is saved beside the chunk of all this; `None` for nothing.
    pub(crate) fn unshaped_mark(&self) -> Option<u8> {
        let Unshaped { arms, walls } = self.unshaped;
        let bit = |is: bool, bit: u8| u8::from(is) << bit;
        let mark = bit(arms, 0) | bit(walls, 1) | bit(self.only_border, 2);
        self.unshaped.any().then_some(mark)
    }

    /// The chunk was saved with `mark`.
    pub(crate) fn read_unshaped_mark(&mut self, mark: u8) {
        let bit = |bit: u8| mark >> bit & 1 != 0;
        self.unshaped.add(Unshaped {
            arms: bit(0),
            walls: bit(1),
        });
        self.only_border = bit(2);
    }

    /// Puts a block in the place of one that is the same but for its state or name: the
    /// water it stands in and its actor stay. ([`Self::set_block`] takes both away.)
    pub(crate) fn rename_block(&mut self, x: u8, y: i16, z: u8, state: u32) -> Option<u32> {
        let water = self.get_block_layer(x, y, z, 1);
        let at = [
            self.x * 16 + i32::from(x),
            i32::from(y),
            self.z * 16 + i32::from(z),
        ];
        let mut actors = self.block_entities.iter();
        let actor = actors.find(|actor| actor.position() == at).cloned();
        let old = self.set_block_layers(x, y, z, state, (water != *blocks::AIR).then_some(water));
        if let Some(actor) = actor {
            self.set_block_entity(actor);
        }
        old
    }

    /// Gives the heads of an older game their names. Until 1.21.40 every head was a
    /// `skull`, of the kind its block actor says; its name of today is that of a skeleton's
    /// skull, and BDS looks at the actor too. (The actor of a head of today says no kind.)
    pub(crate) fn name_old_skulls(&mut self) {
        const SKULL: &str = "minecraft:skeleton_skull";
        const FACING: &str = "facing_direction";
        let blocks = BlockRegistry::vanilla();
        let Some(skull) = blocks.get_by_name(SKULL) else {
            return;
        };
        let mut skulls = Vec::new();
        let states = skull.min_state_id..=skull.max_state_id;
        self.for_each_block(
            |state| states.contains(&state),
            |at, state| skulls.push((at, state)),
        );
        for (at, state) in skulls {
            let mut actors = self.block_entities.iter();
            let actor = actors.find(|actor| actor.position() == at.to_array());
            let Some(Ok(fields)) = actor.and_then(BlockEntity::bedrock_compound) else {
                continue;
            };
            let Some(zuri_nbt::NBTTag::Byte(kind)) = fields.0.get("SkullType") else {
                continue;
            };
            // By the same numbers as the data values of the item.
            let kind = i32::from(kind.0);
            let (name, _) = unastar_data::block_upgrade::item("minecraft:skull", kind);
            let Some(head) = blocks
                .get_by_name(&name)
                .filter(|head| head.string_id != SKULL)
            else {
                continue;
            };
            let facing = skull.state_value(state, FACING);
            let named = facing
                .and_then(|facing| head.with_state_value(head.default_state_id, FACING, facing));
            let Some(named) = named else {
                continue;
            };
            let (x, z) = ((at.x & 15) as u8, (at.z & 15) as u8);
            self.rename_block(x, at.y as i16, z, named);
        }
    }

    /// The animals and inhabitants this generated chunk would get have been in the world
    /// before: it gets no others.
    pub(crate) fn set_populated(&mut self) {
        self.inhabitants.clear();
        self.populated = true;
    }

    pub(crate) fn is_populated(&self) -> bool {
        self.populated
    }

    /// Who came with its structures; nobody the next time.
    pub fn take_inhabitants(&mut self) -> Vec<Inhabitant> {
        std::mem::take(&mut self.inhabitants)
    }

    /// What its blocks waited for when it was stored, or will be stored with.
    pub fn pending_ticks(&self) -> &PendingTicks {
        &self.pending
    }

    /// They are no change of the chunk.
    pub fn set_pending_ticks(&mut self, pending: PendingTicks) {
        self.pending = pending;
    }

    /// What its blocks waited for when it was stored; nothing the next time.
    pub fn take_pending_ticks(&mut self) -> PendingTicks {
        std::mem::take(&mut self.pending)
    }

    /// The identity domain of every block id returned by this chunk.
    pub fn state_space(&self) -> BlockStateSpace {
        self.state_space
    }

    /// The generated structures that reach into this chunk; `None` when neither
    /// its generator nor its record said.
    pub fn known_structures(&self) -> Option<&[KnownStructure]> {
        self.structures.as_deref()
    }

    /// Says which structures reach into it. They are no change of the chunk: it
    /// need not be saved for them.
    pub fn set_known_structures(&mut self, structures: Known) {
        self.structures = Some(structures);
    }

    /// The structure a piece of which holds the block at `pos`.
    pub fn structure_at(&self, pos: glam::IVec3) -> Option<&KnownStructure> {
        let mut known = self.known_structures()?.iter();
        known.find(|structure| structure.has_piece_at(pos))
    }

    /// The current contents' revision (changes on every mutation).
    pub fn revision(&self) -> ChunkRevision {
        self.revision.current
    }

    /// Record which cells change what they do to light, from now on.
    pub(crate) fn start_light_log(&mut self) {
        self.light_log.start();
    }

    /// The cells that changed what they do to light since the chunk loaded.
    pub(crate) fn light_log(&self) -> &LightLog {
        &self.light_log
    }

    /// Actual legal build/storage blocks; physical padding is not world content.
    pub fn block_bounds(&self) -> Range<i32> {
        self.bounds.clone()
    }

    /// Y indices of the subchunks inside [`Self::block_bounds`]: the sections
    /// a provider stores for this chunk's dimension.
    pub fn section_y_indices(&self) -> impl Iterator<Item = i8> + use<> {
        ((self.bounds.start >> 4)..(self.bounds.end >> 4))
            .map(|y| i8::try_from(y).expect("bounds are asserted inside physical storage"))
    }

    fn assert_bounds(bounds: &Range<i32>) {
        assert!(
            bounds.start >= MIN_Y
                && bounds.end <= MIN_Y + i32::from(SUBCHUNK_COUNT) * 16
                && bounds.start < bounds.end
                && bounds.start % 16 == 0
                && bounds.end % 16 == 0,
            "logical chunk bounds {bounds:?} exceed physical storage"
        );
    }

    /// Leaves only the heights `build` of the dimension the chunk is in, as
    /// it is generated: blocks and block entities outside go.
    pub fn confine(&mut self, build: &Range<i32>) {
        if self.bounds != *build {
            self.set_block_bounds(build.clone());
        }
    }

    /// [`Self::confine`] for a chunk that was stored: what goes is kept aside,
    /// for its next save ([`Self::stored_sections`],
    /// [`Self::stored_block_entities`]). Whether there was anything.
    pub fn confine_stored(&mut self, build: &Range<i32>) -> bool {
        let sections: Vec<_> = self
            .section_y_indices()
            .filter(|y| !build.contains(&(i32::from(*y) * 16)))
            .filter_map(|y| Some((y, self.encode_subchunk_disk(i32::from(y))?)))
            .collect();
        let block_entities: Vec<_> = self
            .block_entities
            .iter()
            .filter(|entity| !build.contains(&entity.position()[1]))
            .cloned()
            .collect();
        self.confine(build);
        if sections.is_empty() && block_entities.is_empty() {
            return false;
        }
        self.outside = Some(Box::new(Outside {
            sections,
            block_entities,
        }));
        true
    }

    /// Undoes [`Self::confine_stored`]: the chunk as storage has it, all heights
    /// again. Nothing changes when nothing was kept aside.
    pub fn restore_stored(&mut self) -> Result<(), String> {
        let Some(outside) = self.outside.take() else {
            return Ok(());
        };
        self.set_block_bounds(MIN_Y..MIN_Y + i32::from(SUBCHUNK_COUNT) * 16);
        for (y, record) in &outside.sections {
            self.decode_subchunk(i32::from(*y), record)?;
        }
        for entity in outside.block_entities {
            self.insert_block_entity(entity);
        }
        Ok(())
    }

    /// The record of each section this chunk is saved with, `None` for one
    /// of air, which has none.
    pub fn stored_sections(&self) -> impl Iterator<Item = (i8, Option<Vec<u8>>)> + '_ {
        let outside = self.outside.iter().flat_map(|outside| &outside.sections);
        self.section_y_indices()
            .map(|y| (y, self.encode_subchunk_disk(i32::from(y))))
            .chain(outside.map(|(y, record)| (*y, Some(record.clone()))))
    }

    /// The block entities this chunk is saved with.
    pub fn stored_block_entities(&self) -> impl Iterator<Item = &BlockEntity> {
        let outside = self.outside.iter();
        self.block_entities
            .iter()
            .chain(outside.flat_map(|outside| &outside.block_entities))
    }

    /// Adopt a generator's build bounds without reallocating or copying blocks.
    /// Used at the pipeline boundary for generators that return shared-size storage.
    pub fn set_block_bounds(&mut self, bounds: Range<i32>) {
        self.revision.touch();
        Self::assert_bounds(&bounds);
        if self.bounds == bounds {
            return;
        }
        self.bounds = bounds;
        self.light_log.restart();
        for (index, section) in self.sub_chunks.iter_mut().enumerate() {
            if !self.bounds.contains(&(MIN_Y + index as i32 * 16)) {
                section.fill_solid(self.state_space.air(), self.state_space);
            }
        }
        self.block_entities
            .retain(|entity| self.bounds.contains(&entity.position()[1]));
        self.rebuild_heightmap();
    }

    fn rebuild_heightmap(&mut self) {
        self.height_map = HeightMap {
            data: [self.bounds.start as i16; 256],
        };
        for z in 0..16 {
            for x in 0..16 {
                let top = (self.bounds.start as i16..self.bounds.end as i16)
                    .rev()
                    .find(|&y| self.occupied(x, y, z));
                if let Some(y) = top {
                    self.height_map.set(x, z, y + 1);
                }
            }
        }
    }

    /// Convert source palettes once; synthesize underlying water only in sections
    ///
    /// containing fluid-bearing native blocks. Unrepresentable Java properties
    /// remain exact before this boundary. Never invert this conversion.
    pub fn convert_to_bedrock(&mut self) -> std::io::Result<()> {
        self.revision.touch();
        #[cfg(feature = "java-data")]
        if self.state_space.is_java() {
            return self.convert_java_chunk();
        }
        Ok(())
    }

    /// Validate actors before projecting either palette into Bedrock states.
    #[cfg(feature = "java-data")]
    fn convert_java_chunk(&mut self) -> std::io::Result<()> {
        self.light_log.restart();
        // Validate/adapt every actor before mutating any source-world state.
        // An unrepresentable actor must not leave mixed Java/Bedrock identities.
        let mut actors = Vec::with_capacity(self.block_entities.len());
        for actor in &self.block_entities {
            if !self.bounds.contains(&actor.position()[1]) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!(
                        "native actor at {:?} cannot be stored within Bedrock build bounds {:?}",
                        actor.position(),
                        self.bounds,
                    ),
                ));
            }
            let mut actor = actor.clone();
            actor.convert_to_bedrock()?;
            actors.push(actor);
        }
        self.block_entities = actors;
        let mut air_changed = false;
        for section in &mut self.sub_chunks {
            // Generated sections: their palettes are compacted when saved (the
            // mapping below can also list one Bedrock state twice).
            section.changed = true;
            section.project_native_secondary();
            let storage = &mut section.storage;
            let mut section_air_changed = false;
            for state in &mut storage.palette {
                let mapped = BlockStateSpace::Java.to_bedrock(*state);
                section_air_changed |=
                    BlockStateSpace::Java.is_air(*state) != (mapped == *blocks::AIR);
                *state = mapped;
            }
            if storage
                .palette
                .iter()
                .all(|&state| state == storage.palette[0])
            {
                storage.palette.truncate(1);
                storage.indices.clear();
                storage.size = PaletteSize::Bits0;
            }
            if section_air_changed {
                section.recount(BlockStateSpace::Bedrock);
                air_changed = true;
            }
        }
        for storage in &mut self.biomes {
            for biome in &mut storage.palette {
                *biome = unastar_noise::java_biomes::JavaBiome::from_index(
                    u16::try_from(*biome).expect("native Java biome id overflow"),
                )
                .expect("native Java biome id")
                .data()
                .bedrock_id;
            }
            if storage
                .palette
                .iter()
                .all(|&biome| biome == storage.palette[0])
            {
                storage.palette.truncate(1);
                storage.indices.clear();
                storage.size = PaletteSize::Bits0;
            }
        }
        self.state_space = BlockStateSpace::Bedrock;
        if air_changed {
            self.rebuild_heightmap();
        }
        Ok(())
    }

    fn assert_bedrock(&self) {
        assert_eq!(
            self.state_space,
            BlockStateSpace::Bedrock,
            "canonical Java chunk must be finalized before Bedrock storage/network encoding"
        );
    }

    /// Fill the layers from world Y=0 upward with blocks.
    ///
    /// # Arguments
    /// * `layers` - Number of Y layers to fill.
    pub fn fill_floor(&mut self, layers: u32, block_id: u32) {
        self.fill_layers(0..layers.min(MAX_LAYERS) as i32, block_id);
    }

    /// Fill the layers at `heights` (world Y) with blocks, those within the
    /// chunk's bounds.
    pub fn fill_layers(&mut self, heights: Range<i32>, block_id: u32) {
        self.light_log.restart();
        let heights = heights.start.max(self.bounds.start)..heights.end.min(self.bounds.end);
        if heights.is_empty() {
            return;
        }
        let first = (heights.start - MIN_Y) >> 4;
        let end = (heights.end - 1 - MIN_Y) / 16 + 1;
        self.revision.mark((1 << end) - (1 << first));
        self.retain_block_entities_for_fill(heights.start, heights.end, block_id);
        for y in heights.clone() {
            let at = (y - MIN_Y) as usize;
            self.sub_chunks[at / 16].fill_layer(at % 16, block_id, self.state_space);
        }

        // Update heightmap to reflect the topmost layer if non-air
        if !self.state_space.is_air(block_id) {
            let top_y = heights.end as i16; // Height is Y of first air above highest block
            for z in 0u8..16 {
                for x in 0u8..16 {
                    let current = self.height_map.at(x, z);
                    if top_y > current {
                        self.height_map.set(x, z, top_y);
                    }
                }
            }
        } else {
            self.refresh_subchunk_heightmap((heights.end - 1) >> 4);
        }
    }

    /// Fill an entire subchunk (16x16x16) with a single block type.
    /// Uses single-value palette for efficient encoding.
    ///
    /// # Arguments
    /// * `subchunk_idx` - Array index of subchunk to fill (0-23)
    /// * `block_id` - Runtime block ID to fill with
    pub fn fill_subchunk_solid(&mut self, subchunk_idx: usize, block_id: u32) {
        if subchunk_idx >= self.sub_chunks.len() {
            return;
        }
        let min_y = MIN_Y + subchunk_idx as i32 * 16;
        if self.bounds.contains(&min_y) {
            self.revision.section(min_y);
            self.retain_block_entities_for_fill(min_y, min_y + 16, block_id);
            self.sub_chunks[subchunk_idx].fill_solid(block_id, self.state_space);
            self.light_log.restart();

            // Update height map if this is a non-air block
            if !self.state_space.is_air(block_id) {
                // Calculate the world Y for the top of this subchunk
                let subchunk_top_y = (MIN_Y + (subchunk_idx as i32 + 1) * 16) as i16;

                // Update all columns to have height at top of this subchunk
                for z in 0u8..16 {
                    for x in 0u8..16 {
                        let current = self.height_map.at(x, z);
                        if subchunk_top_y > current {
                            self.height_map.set(x, z, subchunk_top_y);
                        }
                    }
                }
            } else {
                self.refresh_subchunk_heightmap(min_y >> 4);
            }
        }
    }

    fn retain_block_entities_for_fill(&mut self, min_y: i32, max_y: i32, block: u32) {
        let sub_chunks = &self.sub_chunks;
        let state_space = self.state_space;
        self.block_entities.retain(|entity| {
            let [x, y, z] = entity.position();
            if !(min_y..max_y).contains(&y) {
                return true;
            }
            let old = sub_chunks[((y - MIN_Y) >> 4) as usize].get_block(
                (x & 15) as u8,
                (y & 15) as u8,
                (z & 15) as u8,
                state_space,
            );
            state_space.same_block(old, block)
        });
    }

    /// Get the count of sub-chunks from bottom to highest non-empty.
    /// Returns 0 if all are empty, otherwise returns highest_index + 1.
    pub fn highest_subchunk(&self) -> u16 {
        for (i, sub) in self.sub_chunks.iter().enumerate().rev() {
            if !self.bounds.contains(&(MIN_Y + i as i32 * 16)) {
                continue;
            }
            if sub.has_liquid()
                || !sub
                    .storage
                    .palette
                    .iter()
                    .all(|&state| self.state_space.is_air(state))
            {
                return (i + 1) as u16; // Return count, not index
            }
        }
        0
    }

    /// Set one biome id for the whole chunk.
    /// This affects grass/foliage color tinting on the client.
    pub fn set_biome(&mut self, biome_id: u32) {
        self.revision.touch();
        for section in &mut self.biomes {
            *section = PalettedStorage::single_block(biome_id);
        }
    }

    /// Source-edition biome at a block. Native Java y clamps to build bounds;
    /// Bedrock reads retain `None` outside the legal storage range.
    pub fn biome_at(&self, x: u8, y: i16, z: u8) -> Option<u32> {
        let y = if self.state_space.is_java() {
            i32::from(y).clamp(self.bounds.start, self.bounds.end - 1)
        } else {
            if !self.bounds.contains(&i32::from(y)) {
                return None;
            }
            i32::from(y)
        };
        let adjusted_y = y - MIN_Y;
        let section = &self.biomes[(adjusted_y >> 4) as usize];
        Some(section.get_block(x as usize & 15, adjusted_y as usize & 15, z as usize & 15))
    }

    /// Set every block's biome from quart-resolution (4x4x4) generator biomes.
    pub fn set_biomes_from_quarts(
        &mut self,
        quarts: &QuartBiomes,
        mut to_bedrock: impl FnMut(NativeBiome) -> u32,
    ) {
        self.revision.touch();
        for (index, section) in self.biomes.iter_mut().enumerate() {
            let mut ids = [0u32; 64];
            for qy in 0..4 {
                for qz in 0..4 {
                    for qx in 0..4 {
                        ids[(qy * 4 + qz) * 4 + qx] =
                            to_bedrock(quarts.get(qx, index * 4 + qy, qz));
                    }
                }
            }
            if ids.iter().all(|&id| id == ids[0]) {
                *section = PalettedStorage::single_block(ids[0]);
                continue;
            }
            let mut dense = [0u32; BLOCKS_PER_SUBCHUNK];
            for (i, slot) in dense.iter_mut().enumerate() {
                let (y, z, x) = (i >> 8, (i >> 4) & 15, i & 15);
                *slot = ids[((y >> 2) * 4 + (z >> 2)) * 4 + (x >> 2)];
            }
            *section = PalettedStorage::from_dense_yzx(&dense);
        }
    }

    /// Set the biomes of a chunk whose biomes are the same at every height, by
    /// block column (`z * 16 + x`).
    pub fn set_column_biomes(&mut self, biomes: &[u32; 256]) {
        self.revision.touch();
        let section = if biomes.iter().all(|&id| id == biomes[0]) {
            PalettedStorage::single_block(biomes[0])
        } else {
            let dense: [u32; BLOCKS_PER_SUBCHUNK] = std::array::from_fn(|i| biomes[i & 0xff]);
            PalettedStorage::from_dense_yzx(&dense)
        };
        self.biomes.fill(section);
    }

    /// The biomes of every section there is memory for, in the network
    /// format of [`Self::encode_own_biomes`].
    pub fn encode_biomes(&self) -> Vec<u8> {
        self.encode_biome_sections(&self.biomes)
    }

    /// Encode biome data only for protocol 2168 request-mode LevelChunk
    /// packets. The caller supplies the zero sub-chunk count and optional
    /// limit; this payload contains the biome sections and border count.
    /// The sections are those inside [`Self::block_bounds`], from the bottom.
    pub fn encode_own_biomes(&self) -> Vec<u8> {
        let section = |y: i32| ((y - MIN_Y) / 16) as usize;
        self.encode_biome_sections(
            &self.biomes[section(self.bounds.start)..section(self.bounds.end)],
        )
    }

    fn encode_biome_sections(&self, sections: &[PalettedStorage]) -> Vec<u8> {
        self.assert_bedrock();
        let mut buf = BytesMut::with_capacity(sections.len() * 2 + 1);

        // One network-format paletted storage per section, like block storage.
        for section in sections {
            section.encode(&mut buf, |biome| biome);
        }

        // Border blocks count (0 = none)
        buf.put_u8(0);

        buf.to_vec()
    }

    /// Encode biomes as Bedrock's on-disk Data3D value (LevelDB key tag `0x2B`).
    ///
    /// Layout, as found in BDS-generated worlds (see `decode_biomes` in
    /// `examples/bds_worldgen_reference.rs`):
    /// - 256 i16 LE heights indexed `x + z * 16`, each the first air Y above the
    ///   column relative to the bottom of `range`;
    /// - one biome storage per sub-chunk from the bottom: header `(bits << 1) | 1`
    ///   (BDS sets the low bit), the packed u32 LE index words, the palette length
    ///   as i32 LE and the palette as i32 LE biome ids. A single-value storage
    ///   (`bits == 0`) is the header plus one i32 id, without a length. Header
    ///   `0xFF` repeats the section below.
    ///
    /// Every section is stored up to the last one whose biomes differ from the
    /// section below; only the run above it is written as `0xFF`. BDS writes
    /// `0xFF` only above its last stored section, and a value with `0xFF` below
    /// a stored section stops BDS while it loads the chunk (measured: see
    /// `docs/solutions/storage/`).
    ///
    /// `range` is the height of the dimension the chunk is of, in whole sections:
    /// BDS stores as many as it has (24, 8 in the Nether, 16 in the End).
    pub fn encode_biomes_disk_of(&self, range: &Range<i32>) -> Vec<u8> {
        self.assert_bedrock();
        let biomes = &self.biomes[Self::sections_of(range)];
        let mut out = Vec::with_capacity(DATA3D_HEIGHTMAP_LEN + biomes.len() * 5);
        for height in self.height_map.data {
            let height = i32::from(height).clamp(range.start, range.end) - range.start;
            out.extend_from_slice(&(height as i16).to_le_bytes());
        }
        let last_stored = (1..biomes.len())
            .rev()
            .find(|&index| biomes[index] != biomes[index - 1])
            .unwrap_or(0);
        for (index, section) in biomes.iter().enumerate() {
            if index > last_stored {
                out.push(DATA3D_COPY_PREVIOUS);
            } else {
                section.encode_disk_biomes(&mut out);
            }
        }
        out
    }

    /// [`Self::encode_biomes_disk_of`] a chunk with the Overworld's height.
    pub fn encode_biomes_disk(&self) -> Vec<u8> {
        self.encode_biomes_disk_of(&Self::STORAGE)
    }

    /// The physical sections of a dimension's height.
    fn sections_of(range: &Range<i32>) -> Range<usize> {
        Self::assert_bounds(range);
        ((range.start - MIN_Y) / 16) as usize..((range.end - MIN_Y) / 16) as usize
    }

    /// [`Self::decode_biomes_disk`] of a dimension of the height `range`, whose
    /// first section is at its bottom; it repeats below that, where nothing is.
    ///
    /// This server used to store the 24 sections from y -64 up in every dimension:
    /// a value with more than the dimension has is one of those.
    pub fn decode_biomes_disk_of(&mut self, data: &[u8], range: &Range<i32>) -> Result<(), String> {
        let own = Self::sections_of(range);
        let mut stored = Self::decode_biome_sections(data)?;
        if stored.len() <= own.len() {
            let bottom = stored[0].clone();
            stored.splice(0..0, std::iter::repeat_n(bottom, own.start));
        }
        self.take_biomes(stored);
        Ok(())
    }

    /// Replace this chunk's biomes with a Data3D value from [`Self::encode_biomes_disk`]
    /// or BDS. The height map is skipped (heights come from the blocks); when fewer
    /// than [`SUBCHUNK_COUNT`] sections are present the last one repeats upward.
    /// On error the chunk's biomes are unchanged.
    pub fn decode_biomes_disk(&mut self, data: &[u8]) -> Result<(), String> {
        let stored = Self::decode_biome_sections(data)?;
        self.take_biomes(stored);
        Ok(())
    }

    /// Replace this chunk's biomes with a Data2D value, which BDS wrote before 1.18: the
    /// height map, then the biome of each column as a byte, `x` fastest.
    pub fn decode_biomes_2d(&mut self, data: &[u8]) -> Result<(), String> {
        let columns = data
            .get(DATA3D_HEIGHTMAP_LEN..)
            .filter(|columns| columns.len() == 256)
            .ok_or_else(|| format!("{} bytes are not 256 heights and biomes", data.len()))?;
        let mut dense = [0u32; BLOCKS_PER_SUBCHUNK];
        for (cell, biome) in dense.iter_mut().enumerate() {
            *biome = u32::from(columns[cell % 256]);
        }
        self.take_biomes(vec![PalettedStorage::from_dense_yzx(&dense)]);
        Ok(())
    }

    /// Takes `sections`, at least one, from the bottom up; the last repeats.
    fn take_biomes(&mut self, mut sections: Vec<PalettedStorage>) {
        if let Some(last) = sections.last().cloned() {
            sections.resize(SUBCHUNK_COUNT as usize, last);
            self.revision.touch();
            self.biomes = sections;
        }
    }

    /// The biome sections a Data3D value stores: one at least, and at most
    /// [`SUBCHUNK_COUNT`].
    fn decode_biome_sections(data: &[u8]) -> Result<Vec<PalettedStorage>, String> {
        let mut rest = data.get(DATA3D_HEIGHTMAP_LEN..).ok_or_else(|| {
            format!(
                "Data3D value is {} bytes, shorter than its {DATA3D_HEIGHTMAP_LEN}-byte height map",
                data.len()
            )
        })?;
        let mut sections: Vec<PalettedStorage> = Vec::with_capacity(SUBCHUNK_COUNT as usize);
        while let Some(&header) = rest.first() {
            if sections.len() == SUBCHUNK_COUNT as usize {
                return Err(format!(
                    "Data3D value has {} bytes after {SUBCHUNK_COUNT} biome sections",
                    rest.len()
                ));
            }
            let section = if header == DATA3D_COPY_PREVIOUS {
                rest = &rest[1..];
                sections
                    .last()
                    .cloned()
                    .ok_or("Data3D first biome section is a copy marker")?
            } else {
                let (section, used) = PalettedStorage::decode_disk_biomes(rest)
                    .map_err(|e| format!("Data3D biome section {}: {e}", sections.len()))?;
                rest = &rest[used..];
                section
            };
            sections.push(section);
        }
        if sections.is_empty() {
            return Err("Data3D value has no biome sections".into());
        }
        Ok(sections)
    }

    /// Replace this chunk's biomes with exactly the layout of [`Self::encode_biomes`]:
    /// [`SUBCHUNK_COUNT`] network-format storages, a zero border-block count, and no
    /// other bytes. On error the chunk's biomes are unchanged.
    pub fn decode_biomes_network(&mut self, data: &[u8]) -> Result<(), String> {
        self.revision.touch();
        let mut rest = data;
        let mut sections = Vec::with_capacity(SUBCHUNK_COUNT as usize);
        for index in 0..SUBCHUNK_COUNT {
            let (section, used) = PalettedStorage::decode_runtime(rest)
                .map_err(|e| format!("network biome section {index}: {e}"))?;
            rest = &rest[used..];
            sections.push(section);
        }
        if rest != [0] {
            return Err(format!(
                "expected only a zero border-block count after {SUBCHUNK_COUNT} network biome sections, found {} bytes",
                rest.len()
            ));
        }
        self.biomes = sections;
        Ok(())
    }

    /// Encode a section and its rooted network-NBT actors for a SubChunk response,
    /// with block palettes in the wire id scheme `StartGame` advertised.
    ///
    /// Request-mode LevelChunk carries only biomes; actors follow their section's
    /// block storage here (without a count or border byte).
    pub fn encode_subchunk(
        &self,
        y_index: i32,
        ids: crate::registry::block::BlockNetworkIds,
    ) -> Option<Vec<u8>> {
        self.assert_bedrock();
        if !((self.bounds.start >> 4)..(self.bounds.end >> 4)).contains(&y_index) {
            return None;
        }
        let section = &self.sub_chunks[(y_index - (MIN_Y >> 4)) as usize];
        Some(section.network_bytes(y_index, ids, &self.block_entities))
    }

    /// What is different in section `y_index` now from `sent`, what
    /// [`Self::encode_subchunk`] made of it earlier with the same `ids`: the
    /// blocks of both layers, and the actors as they are now if one of them
    /// or a block changed (a block sent again takes its actor from a client).
    pub fn changes_since(
        &self,
        y_index: i32,
        ids: crate::registry::block::BlockNetworkIds,
        sent: &[u8],
    ) -> Result<SectionChanges<'_>, String> {
        let mut changes = SectionChanges::default();
        let now = self
            .encode_subchunk(y_index, ids)
            .ok_or_else(|| format!("no section {y_index}"))?;
        if now == sent {
            return Ok(changes);
        }
        let storages = usize::from(*sent.get(1).ok_or("no storage count")?);
        let mut offset = 3;
        let mut before = Vec::with_capacity(storages);
        for _ in 0..storages {
            let rest = sent.get(offset..).ok_or("truncated storages")?;
            let (storage, used) = PalettedStorage::decode_runtime(rest)?;
            before.push(storage);
            offset += used;
        }
        let air = ids.to_wire(*blocks::AIR);
        let base = [self.x * 16, y_index * 16, self.z * 16];
        for layer in 0..=1u8 {
            let before = before.get(usize::from(layer));
            for cell in 0..BLOCKS_PER_SUBCHUNK {
                let [x, z, y] = [cell >> 8, (cell >> 4) & 15, cell & 15];
                let position = [base[0] + x as i32, base[1] + y as i32, base[2] + z as i32];
                let state = self.get_block_layer(x as u8, position[1] as i16, z as u8, layer);
                let was = before.map_or(air, |storage| storage.get_block(x, y, z));
                if ids.to_wire(state) != was {
                    changes.blocks.push((position, layer, state));
                }
            }
        }
        let actors: Vec<&BlockEntity> = self
            .block_entities
            .iter()
            .filter(|actor| actor.position()[1] >> 4 == y_index)
            .collect();
        let actors_now = actors.iter().map(|actor| actor.network_nbt().0.len());
        let actor_bytes: usize = actors_now.sum();
        if !changes.blocks.is_empty() || now[now.len() - actor_bytes..] != sent[offset..] {
            changes.actors = actors;
        }
        Ok(changes)
    }

    /// Puts the blocks of `registry` in the place of the states that stand for
    /// them in a column that was read from storage.
    pub fn define(&mut self, registry: &crate::registry::BlockRegistry) {
        let storages = self.sub_chunks.iter_mut().flat_map(|section| {
            let second = section.secondary.as_mut().map(|layer| &mut layer.storage);
            std::iter::once(&mut section.storage).chain(second)
        });
        for state in storages.flat_map(|storage| &mut storage.palette) {
            if *state >= unastar_data::added::FIRST_STATE
                && let Some(defined) = registry.defined(*state)
            {
                self.revision.touch();
                *state = defined;
            }
        }
    }

    /// The first block state in this chunk's saved storages (both layers of
    /// every section inside its bounds) that is not a canonical state, if any.
    /// The providers refuse to save a column holding one: the persistent form
    /// names every state, and the registry has no name for such an id.
    pub fn unknown_block_state(&self) -> Option<u32> {
        self.assert_bedrock();
        let registry = BlockRegistry::vanilla();
        self.section_y_indices()
            .map(|y| &self.sub_chunks[(i32::from(y) - (MIN_Y >> 4)) as usize])
            .flat_map(|section| {
                std::iter::once(&section.storage)
                    .chain(section.secondary.as_ref().map(|layer| &layer.storage))
            })
            .flat_map(|storage| storage.palette.iter().copied())
            .find(|&id| registry.get_by_runtime_id(id).is_none())
    }

    /// The sub-chunk record the providers store for section `y_index`, as BDS
    /// 1.26.51 saves it (see [`SubChunk::encode_disk`]): block storage only, as
    /// providers persist actors separately under Bedrock tag 0x31.
    ///
    /// `None` outside the chunk's bounds and for a section of air in both
    /// layers, which BDS keeps no record for.
    pub fn encode_subchunk_disk(&self, y_index: i32) -> Option<Vec<u8>> {
        self.assert_bedrock();
        if !((self.bounds.start >> 4)..(self.bounds.end >> 4)).contains(&y_index) {
            return None;
        }
        let sub = self
            .sub_chunks
            .get(y_index.checked_sub(MIN_Y >> 4)? as usize)?;
        sub.encode_disk(y_index as i8)
    }

    pub fn has_block_entities_in_subchunk(&self, y_index: i32) -> bool {
        self.block_entities
            .iter()
            .any(|entity| entity.position()[1] >> 4 == y_index)
    }

    /// Immutable actors in this chunk, at absolute block coordinates.
    pub fn block_entities(&self) -> &[BlockEntity] {
        &self.block_entities
    }

    /// Borrow a section in array order (index zero begins at [`MIN_Y`]).
    pub(crate) fn sub_chunk(&self, index: usize) -> &SubChunk {
        &self.sub_chunks[index]
    }

    /// Whether the section at world height `y` may hold a block `wanted`
    /// accepts, from its palette alone (which can list states no cell holds
    /// any more).
    pub(crate) fn section_may_contain(&self, y: i32, wanted: impl Fn(u32) -> bool) -> bool {
        self.bounds.contains(&y)
            && self.sub_chunks[((y - MIN_Y) / 16) as usize]
                .storage
                .palette
                .iter()
                .any(|&state| wanted(state))
    }

    /// Change the list of block actors as a whole. `change` keeps one a position, and
    /// each inside the chunk.
    pub(crate) fn change_block_entities(&mut self, change: impl FnOnce(&mut Vec<BlockEntity>)) {
        self.revision.touch();
        change(&mut self.block_entities);
    }

    /// Call `each` with every block of the first layer whose state is `wanted`, at its
    /// place in the world. Sections whose palette names none are skipped.
    pub(crate) fn for_each_block(
        &self,
        wanted: impl Fn(u32) -> bool,
        mut each: impl FnMut(glam::IVec3, u32),
    ) {
        for base in self.block_bounds().step_by(16) {
            if !self.section_may_contain(base, &wanted) {
                continue;
            }
            for cell in 0..16 * 16 * 16 {
                let (x, y, z) = (cell & 15, base + (cell >> 8), (cell >> 4) & 15);
                let state = self.get_block(x as u8, y as i16, z as u8);
                if wanted(state) {
                    each(glam::IVec3::new(self.x * 16 + x, y, self.z * 16 + z), state);
                }
            }
        }
    }

    /// Insert or replace an actor, rejecting another chunk or invalid world height.
    pub fn set_block_entity(&mut self, entity: BlockEntity) -> bool {
        let [x, y, z] = entity.position();
        if x >> 4 != self.x || z >> 4 != self.z || !self.bounds.contains(&y) {
            return false;
        }
        self.insert_block_entity(entity)
    }

    /// ProtoChunk retains pending actor NBT even when its block write is outside
    /// build height. This source-native path never relaxes Bedrock/storage input.
    pub(crate) fn set_native_block_entity(&mut self, entity: BlockEntity) -> bool {
        assert!(self.state_space.is_java());
        let [x, _, z] = entity.position();
        if x >> 4 != self.x || z >> 4 != self.z {
            return false;
        }
        self.insert_block_entity(entity)
    }

    fn insert_block_entity(&mut self, entity: BlockEntity) -> bool {
        let position = entity.position();
        self.revision.section(position[1]);
        if let Some(old) = self
            .block_entities
            .iter_mut()
            .find(|old| old.position() == position)
        {
            *old = entity;
        } else {
            self.block_entities.push(entity);
        }
        true
    }

    /// FULL-status promotion of native pending actors. Markers outside build
    /// height are dropped; the rest instantiate from the current block state.
    #[cfg(feature = "java-data")]
    pub(crate) fn promote_java_pending_actors(&mut self) {
        self.revision.touch();
        assert!(self.state_space.is_java());
        let mut actors = std::mem::take(&mut self.block_entities);
        actors.retain_mut(|actor| {
            if !actor.is_java_pending() {
                return true;
            }
            let [x, y, z] = actor.position();
            if !self.bounds.contains(&y) {
                return false;
            }
            let state = self.get_block((x & 15) as u8, y as i16, (z & 15) as u8);
            let state = unastar_noise::features::JavaState(
                u16::try_from(state).expect("canonical Java state id"),
            );
            actor.promote_java_pending(state.block().name())
        });
        self.block_entities = actors;
    }

    /// Remove an actor at an absolute position; returns whether one existed.
    pub fn remove_block_entity(&mut self, x: i32, y: i32, z: i32) -> bool {
        if !self.bounds.contains(&y) {
            return false;
        }
        let Some(index) = self
            .block_entities
            .iter()
            .position(|entity| entity.position() == [x, y, z])
        else {
            return false;
        };
        self.revision.section(y);
        self.block_entities.remove(index);
        true
    }

    /// Check if sub-chunk at given Y index is all air.
    pub fn is_subchunk_empty(&self, y_index: i32) -> bool {
        if !((self.bounds.start >> 4)..(self.bounds.end >> 4)).contains(&y_index) {
            return true;
        }
        let array_idx = (y_index - (MIN_Y >> 4)) as usize;
        self.sub_chunks
            .get(array_idx)
            .map(|s| {
                !s.has_liquid()
                    && s.storage
                        .palette
                        .iter()
                        .all(|&state| self.state_space.is_air(state))
            })
            .unwrap_or(true)
    }

    /// Whether the section at `y_index` may hold a block `wanted` picks: its
    /// palette lists one. A palette can list states no cell uses any more,
    /// so `true` is no promise; `false` is.
    pub fn section_may_hold(&self, y_index: i32, wanted: impl Fn(u32) -> bool) -> bool {
        usize::try_from(y_index - (MIN_Y >> 4))
            .ok()
            .and_then(|index| self.sub_chunks.get(index))
            .is_some_and(|section| section.storage.palette.iter().any(|&state| wanted(state)))
    }

    /// Get the height map for this chunk.
    pub fn height_map(&self) -> &HeightMap {
        &self.height_map
    }

    /// Get heightmap data for a specific subchunk Y index.
    ///
    /// This returns the data in the format expected by SubChunk responses.
    pub fn get_subchunk_heightmap(&self, sub_y_index: i32) -> (HeightMapType, Option<[u8; 256]>) {
        self.height_map.for_subchunk(sub_y_index)
    }

    /// Get the block at world coordinates.
    ///
    /// # Arguments
    /// * `x` - Local X coordinate (0-15)
    /// * `y` - Absolute block Y within this chunk's logical build bounds
    /// * `z` - Local Z coordinate (0-15)
    ///
    /// Returns the block runtime ID, or AIR if out of bounds.
    pub fn get_block(&self, x: u8, y: i16, z: u8) -> u32 {
        let adjusted_y = (y as i32) - MIN_Y;
        if x >= 16 || z >= 16 || !self.bounds.contains(&i32::from(y)) {
            return self.state_space.air();
        }

        let subchunk_idx = (adjusted_y / 16) as usize;
        let local_y = (adjusted_y % 16) as u8;

        self.sub_chunks
            .get(subchunk_idx)
            .map(|s| s.get_block(x, local_y, z, self.state_space))
            .unwrap_or_else(|| self.state_space.air())
    }

    /// Read primary (0) or underlying-liquid (1) storage. Absent/out-of-height
    /// cells are air in the chunk's identity domain; Java has no separate layer.
    pub fn get_block_layer(&self, x: u8, y: i16, z: u8, layer: u8) -> u32 {
        assert!(layer <= 1, "only primary and secondary block layers exist");
        if layer == 0 {
            return self.get_block(x, y, z);
        }
        if x >= 16 || z >= 16 || !self.bounds.contains(&i32::from(y)) {
            return self.state_space.air();
        }
        let adjusted_y = i32::from(y) - MIN_Y;
        self.sub_chunks[(adjusted_y / 16) as usize]
            .secondary
            .as_ref()
            .map(|layer| {
                layer
                    .storage
                    .get_block(x as usize, (adjusted_y % 16) as usize, z as usize)
            })
            .unwrap_or_else(|| self.state_space.air())
    }

    /// Atomically replace both Bedrock storages at one cell. Source Java states
    /// retain waterlogging in their primary identity until conversion instead.
    pub fn set_block_layers(
        &mut self,
        x: u8,
        y: i16,
        z: u8,
        primary: u32,
        secondary: Option<u32>,
    ) -> Option<u32> {
        self.assert_bedrock();
        self.set_block_inner(x, y, z, primary, secondary)
    }

    /// Set the block at world coordinates.
    ///
    /// # Arguments
    /// * `x` - Local X coordinate (0-15)
    /// * `y` - Absolute block Y within this chunk's logical build bounds
    /// * `z` - Local Z coordinate (0-15)
    /// * `block_id` - Block runtime ID to set
    ///
    /// Returns the previous block runtime ID, or None if out of bounds.
    pub fn set_block(&mut self, x: u8, y: i16, z: u8, block_id: u32) -> Option<u32> {
        self.set_block_inner(x, y, z, block_id, None)
    }

    fn set_block_inner(
        &mut self,
        x: u8,
        y: i16,
        z: u8,
        block_id: u32,
        secondary: Option<u32>,
    ) -> Option<u32> {
        let adjusted_y = (y as i32) - MIN_Y;
        if x >= 16 || z >= 16 || !self.bounds.contains(&i32::from(y)) {
            return None;
        }

        let subchunk_idx = (adjusted_y / 16) as usize;
        let local_y = (adjusted_y % 16) as u8;

        self.revision.section(i32::from(y));
        let section = &mut self.sub_chunks[subchunk_idx];
        let light = self.light_log.is_on().then(|| section.light(x, local_y, z));
        let old = section.set_block_layers(x, local_y, z, block_id, secondary, self.state_space);
        if light.is_some_and(|light| light != section.light(x, local_y, z)) {
            self.light_log.record(x, adjusted_y as u32, z);
        }
        if old != block_id && !self.block_entities.is_empty() {
            let position = [(self.x << 4) | x as i32, y as i32, (self.z << 4) | z as i32];
            if let Some(index) = self
                .block_entities
                .iter()
                .position(|entity| entity.position() == position)
            {
                // Resolve native identity only at an occupied actor cell. State-only
                // changes (e.g. chest facing) must not destroy its persistent contents.
                let same_type = self.state_space.same_block(old, block_id);
                if !same_type {
                    self.block_entities.remove(index);
                }
            }
        }

        let occupied = if self.state_space.is_air(block_id) {
            secondary.unwrap_or(block_id)
        } else {
            block_id
        };
        self.update_heightmap_for_block(x, y, z, occupied);

        Some(old)
    }

    /// Update the height map after a block change.
    fn update_heightmap_for_block(&mut self, x: u8, y: i16, z: u8, block_id: u32) {
        let current_height = self.height_map.at(x, z);

        if !self.state_space.is_air(block_id) {
            // Non-air block: update height if higher than current
            if y >= current_height {
                self.height_map.set(x, z, y + 1);
            }
        } else if y + 1 == current_height {
            // Air block at the current height - need to recalculate
            // Scan downward to find new highest non-air block
            let mut new_height = self.bounds.start as i16;
            for check_y in (self.bounds.start as i16..y).rev() {
                if self.occupied(x, check_y, z) {
                    new_height = check_y + 1;
                    break;
                }
            }
            self.height_map.set(x, z, new_height);
        }
    }

    fn occupied(&self, x: u8, y: i16, z: u8) -> bool {
        !self.state_space.is_air(self.get_block(x, y, z))
            || !self.state_space.is_air(self.get_block_layer(x, y, z, 1))
    }

    /// Decode a subchunk from disk/network format.
    ///
    /// # Arguments
    /// * `y_index` - The absolute Y index of the subchunk (e.g., -4 to 19 for overworld)
    /// * `data` - The encoded subchunk bytes
    ///
    /// Returns an error string if decoding failed.
    pub fn decode_subchunk(&mut self, y_index: i32, data: &[u8]) -> Result<(), String> {
        self.assert_bedrock();
        // Convert absolute Y index to array index
        let array_idx = (y_index - (MIN_Y >> 4)) as usize;
        if array_idx >= self.sub_chunks.len()
            || !((self.bounds.start >> 4)..(self.bounds.end >> 4)).contains(&y_index)
        {
            return Err(format!("Y index {} out of range", y_index));
        }

        self.revision.section(y_index << 4);
        if data.is_empty() {
            return Err("Empty subchunk data".to_string());
        }

        let version = data[0];
        // 9 has its Y index beside the number of storages, 1 has one storage without a
        // number. Before 1.2.13 blocks were numbers.
        let mut offset = match version {
            SUBCHUNK_VERSION => 3,
            8 => 2,
            1 => 1,
            0 | 2..=7 => {
                self.sub_chunks[array_idx] = SubChunk::with_storage(
                    PalettedStorage::decode_numbers(&data[1..], &mut self.unshaped)?,
                    None,
                    BlockStateSpace::Bedrock,
                );
                self.light_log.restart();
                self.refresh_subchunk_heightmap(y_index);
                return Ok(());
            }
            _ => return Err(format!("Unsupported subchunk version: {}", version)),
        };
        if data.len() < offset {
            return Err("Subchunk data too short".to_string());
        }
        let storage_count = if version == 1 { 1 } else { data[1] };
        if storage_count > 2 {
            return Err(format!(
                "Unsupported subchunk storage count: {storage_count}"
            ));
        }
        // Runtime numbers in a saved storage came with version 8: a section of a later
        // version whose number is damaged is not taken for one of version 1.
        if version == 1 && data.get(offset).is_some_and(|header| header & 1 != 0) {
            return Err("block storage: numbers in a section of version 1".to_string());
        }
        let storage = if storage_count == 0 {
            PalettedStorage::single_block(*blocks::AIR)
        } else {
            let (storage, consumed) =
                PalettedStorage::decode_saved_blocks(&data[offset..], &mut self.unshaped)
                    .map_err(|error| format!("block storage: {error}"))?;
            offset += consumed;
            storage
        };
        let secondary = if storage_count == 2 {
            let (storage, _) =
                PalettedStorage::decode_saved_blocks(&data[offset..], &mut self.unshaped)
                    .map_err(|error| format!("liquid storage: {error}"))?;
            Some(SecondaryStorage::decoded(storage)?)
        } else {
            None
        };
        // Commit only after both layers decode. A later single-layer snapshot
        // replaces, rather than accidentally retaining, an older liquid layer.
        self.sub_chunks[array_idx] =
            SubChunk::with_storage(storage, secondary, BlockStateSpace::Bedrock);
        self.light_log.restart();
        self.refresh_subchunk_heightmap(y_index);

        Ok(())
    }

    fn refresh_subchunk_heightmap(&mut self, y_index: i32) {
        let base = y_index * 16;
        for x in 0u8..16 {
            for z in 0u8..16 {
                let current = self.height_map.at(x, z);
                if i32::from(current) > base + 16 {
                    continue;
                }
                let top = (0..16)
                    .rev()
                    .map(|y| (base + y) as i16)
                    .find(|&y| self.occupied(x, y, z));
                let height = if let Some(top) = top {
                    (top + 1).max(if i32::from(current) <= base {
                        current
                    } else {
                        self.bounds.start as i16
                    })
                } else if i32::from(current) > base {
                    (self.bounds.start as i16..base as i16)
                        .rev()
                        .find(|&y| self.occupied(x, y, z))
                        .map_or(self.bounds.start as i16, |y| y + 1)
                } else {
                    current
                };
                self.height_map.set(x, z, height);
            }
        }
    }
}

impl Default for Chunk {
    fn default() -> Self {
        Self::new(0, 0)
    }
}

/// A section copied for the network, with no storage for an all-air answer.
pub(crate) struct NetworkSection {
    pub y: i32,
    blocks: Option<SubChunk>,
    actors: Vec<BlockEntity>,
}

impl NetworkSection {
    /// The block layers followed by the actors, or an all-air answer.
    pub fn encode(&self, ids: crate::registry::block::BlockNetworkIds) -> Option<Vec<u8>> {
        Some(
            self.blocks
                .as_ref()?
                .network_bytes(self.y, ids, &self.actors),
        )
    }
}

impl SubChunk {
    /// Append only actors rooted in this section to the network block storage.
    fn network_bytes(
        &self,
        y: i32,
        ids: crate::registry::block::BlockNetworkIds,
        actors: &[BlockEntity],
    ) -> Vec<u8> {
        let mut buf = BytesMut::with_capacity(1024);
        self.encode(&mut buf, y as i8, |id| ids.to_wire(id));
        for actor in actors {
            if actor.position()[1] >> 4 == y {
                buf.extend_from_slice(&actor.network_nbt().0);
            }
        }
        buf.to_vec()
    }

    /// Create an empty (all air) Bedrock sub-chunk.
    pub fn empty() -> Self {
        Self::with_storage(
            PalettedStorage::single_block(*blocks::AIR),
            None,
            BlockStateSpace::Bedrock,
        )
    }

    fn with_storage(
        storage: PalettedStorage,
        secondary: Option<Box<SecondaryStorage>>,
        space: BlockStateSpace,
    ) -> Self {
        let mut section = Self {
            storage,
            secondary,
            non_air: 0,
            changed: false,
        };
        section.recount(space);
        section
    }

    /// Recount non-air primary cells after a bulk storage change.
    fn recount(&mut self, space: BlockStateSpace) {
        let storage = &self.storage;
        self.non_air = if storage.size == PaletteSize::Bits0 {
            if space.is_air(storage.palette[0]) {
                0
            } else {
                BLOCKS_PER_SUBCHUNK as u16
            }
        } else {
            let air: Vec<bool> = storage
                .palette
                .iter()
                .map(|&state| space.is_air(state))
                .collect();
            storage
                .unpack()
                .iter()
                .filter(|&&index| !air[usize::from(index)])
                .count() as u16
        };
    }

    /// Check if this subchunk is all air.
    pub fn is_empty(&self) -> bool {
        !self.has_liquid()
            && self.storage.palette.len() == 1
            && self.storage.palette[0] == *blocks::AIR
    }

    /// Fill an entire Y layer with a block.
    pub fn fill_layer(&mut self, y: usize, block_id: u32, space: BlockStateSpace) {
        self.changed = true;
        self.storage.fill_layer(y, block_id);
        self.recount(space);
        if let Some(layer) = &mut self.secondary {
            for x in 0..16 {
                for z in 0..16 {
                    let old = layer.storage.set_block(x, y, z, *blocks::AIR);
                    layer.non_air -= u16::from(old != *blocks::AIR);
                }
            }
        }
    }

    /// Fill the entire subchunk with a single block type.
    /// Uses single-value palette for maximum efficiency.
    pub fn fill_solid(&mut self, block_id: u32, space: BlockStateSpace) {
        self.changed = true;
        self.storage = PalettedStorage::single_block(block_id);
        self.secondary = None;
        self.non_air = if space.is_air(block_id) {
            0
        } else {
            BLOCKS_PER_SUBCHUNK as u16
        };
    }

    /// Observed primary block at local coordinates (0-15 for each axis): plain
    /// air throughout a section with only air, as Java's chunk `getBlockState`.
    #[inline]
    pub fn get_block(&self, x: u8, y: u8, z: u8, space: BlockStateSpace) -> u32 {
        if self.non_air == 0 {
            return space.air();
        }
        self.storage.get_block(x as usize, y as usize, z as usize)
    }

    /// Atomically write both storages, exactly as [`Chunk::set_block_layers`]
    /// does for this section; returns the previous primary block. A plain-air
    /// write into a section with only air changes nothing and returns that air,
    /// as Java's chunk `setBlockState` does.
    pub(crate) fn set_block_layers(
        &mut self,
        x: u8,
        y: u8,
        z: u8,
        primary: u32,
        secondary: Option<u32>,
        space: BlockStateSpace,
    ) -> u32 {
        if self.non_air == 0 && primary == space.air() && secondary.is_none() && !self.has_liquid()
        {
            return primary;
        }
        let old = self
            .storage
            .set_block(x as usize, y as usize, z as usize, primary);
        self.changed |= old != primary;
        self.non_air =
            self.non_air + u16::from(!space.is_air(primary)) - u16::from(!space.is_air(old));
        if self.secondary.is_some() || secondary.is_some() {
            self.set_secondary(x, y, z, secondary.unwrap_or(*blocks::AIR));
        }
        old
    }

    /// Whether any cell of the liquid storage holds a block.
    fn has_liquid(&self) -> bool {
        self.secondary
            .as_ref()
            .is_some_and(|layer| layer.non_air != 0)
    }

    /// Underlying-liquid block, or `None` when this section has no secondary storage.
    pub(crate) fn secondary_block(&self, x: u8, y: u8, z: u8) -> Option<u32> {
        self.secondary
            .as_ref()
            .map(|layer| layer.storage.get_block(x as usize, y as usize, z as usize))
    }

    /// What the cell does to light: its primary block and the liquid under it.
    /// Bedrock sections only.
    pub(crate) fn light(&self, x: u8, y: u8, z: u8) -> BlockLight {
        let primary = unastar_data::light::of(self.get_block(x, y, z, BlockStateSpace::Bedrock));
        match self.secondary_block(x, y, z) {
            Some(under) => primary.with(unastar_data::light::of(under)),
            None => primary,
        }
    }

    /// Whether a cell may give off light, from the palettes alone (they can
    /// list states no cell holds any more). Bedrock sections only.
    pub(crate) fn may_emit_light(&self) -> bool {
        let emits = |storage: &PalettedStorage| {
            storage
                .palette
                .iter()
                .any(|&state| unastar_data::light::of(state).emission > 0)
        };
        emits(&self.storage)
            || self
                .secondary
                .as_ref()
                .is_some_and(|layer| emits(&layer.storage))
    }

    fn set_secondary(&mut self, x: u8, y: u8, z: u8, block: u32) {
        if let Some(layer) = &mut self.secondary {
            let old = layer
                .storage
                .set_block(x as usize, y as usize, z as usize, block);
            self.changed |= old != block;
            layer.non_air =
                layer.non_air + u16::from(block != *blocks::AIR) - u16::from(old != *blocks::AIR);
        } else if block != *blocks::AIR {
            self.changed = true;
            let mut storage = PalettedStorage::single_block(*blocks::AIR);
            storage.set_block(x as usize, y as usize, z as usize, block);
            self.secondary = Some(Box::new(SecondaryStorage {
                storage,
                non_air: 1,
            }));
        }
    }

    #[cfg(feature = "java-data")]
    fn project_native_secondary(&mut self) {
        let water = &unastar_noise::java_blocks::JAVA_SECONDARY_WATER;
        if !self.storage.palette.iter().any(|&id| water[id as usize]) {
            return;
        }
        if self.storage.palette.iter().all(|&id| water[id as usize]) {
            self.secondary = Some(Box::new(SecondaryStorage {
                storage: PalettedStorage::single_block(*blocks::WATER),
                non_air: BLOCKS_PER_SUBCHUNK as u16,
            }));
            return;
        }
        for x in 0..16u8 {
            for z in 0..16u8 {
                for y in 0..16u8 {
                    let state = self.storage.get_block(x as usize, y as usize, z as usize);
                    if water[state as usize] {
                        self.set_secondary(x, y, z, *blocks::WATER);
                    }
                }
            }
        }
    }

    /// This section's record as BDS 1.26.51 saves it when the chunk unloads,
    /// or `None` when both layers are air everywhere (BDS keeps no record for
    /// such a section).
    ///
    /// Version 9, the storage count, the y index, then the block storage and,
    /// if the section has one, the liquid storage, each in the persistent form
    /// ([`PalettedStorage::encode_persistent`]). A section that changed since it
    /// was read is written with both palettes compacted
    /// ([`PalettedStorage::compacted`]), as BDS writes the sections it changed
    /// when the chunk unloads (or the server stops) and so whenever unastar
    /// saves; an unchanged section is written exactly as it was read.
    fn encode_disk(&self, y_index: i8) -> Option<Vec<u8>> {
        if self.non_air == 0 && !self.has_liquid() {
            return None;
        }
        let mut out = vec![
            SUBCHUNK_VERSION,
            1 + u8::from(self.secondary.is_some()),
            y_index as u8,
        ];
        let layers = std::iter::once(&self.storage)
            .chain(self.secondary.as_ref().map(|layer| &layer.storage));
        for storage in layers {
            match storage.compacted(self.changed) {
                Some(compacted) => compacted.encode_persistent(&mut out),
                None => storage.encode_persistent(&mut out),
            }
        }
        Some(out)
    }

    /// Encode this sub-chunk, writing each palette entry as `wire(id)`.
    fn encode(&self, buf: &mut BytesMut, y_index: i8, wire: impl Fn(u32) -> u32 + Copy) {
        // SubChunk format v9:
        // - Version: u8 = 9
        // - Storage count: u8
        // - Y index: i8 (relative to world min Y)
        // - For each storage: paletted data

        // The liquid storage goes on the wire only while a cell holds liquid:
        // the all-air one a section keeps for its saved record is not sent.
        let liquid = self.secondary.as_ref().filter(|layer| layer.non_air != 0);
        buf.put_u8(SUBCHUNK_VERSION);
        buf.put_u8(1 + u8::from(liquid.is_some()));
        buf.put_i8(y_index);

        self.storage.encode(buf, wire);
        if let Some(layer) = liquid {
            layer.storage.encode(buf, wire);
        }
    }
}

impl PalettedStorage {
    /// Create storage with a single block type (0 bytes for indices).
    fn single_block(runtime_id: u32) -> Self {
        Self {
            palette: vec![runtime_id],
            size: PaletteSize::Bits0,
            indices: vec![],
        }
    }

    /// Pack 4096 blocks given in `(y, z, x)` order (y outermost) into the `(x, z, y)` index
    /// layout, with the smallest palette width that fits.
    fn from_dense_yzx(blocks: &[u32]) -> Self {
        Self::pack_yzx(blocks, Vec::new())
    }

    /// Preserve any entries appended before packing, including unused ones.
    fn pack_yzx(blocks: &[u32], mut palette: Vec<u32>) -> Self {
        debug_assert_eq!(blocks.len(), BLOCKS_PER_SUBCHUNK);
        if palette.is_empty() && blocks.iter().all(|&id| id == blocks[0]) {
            return Self::single_block(blocks[0]);
        }
        let mut indices = [0u16; BLOCKS_PER_SUBCHUNK];
        // Verify the full state on a hit: unrelated states can share the low byte.
        let mut recent = [u16::MAX; 256];
        let mut last = (!blocks[0], 0u16);
        for (i, &block) in blocks.iter().enumerate() {
            let index = if block == last.0 {
                last.1
            } else {
                let cached = &mut recent[block as u8 as usize];
                if palette.get(usize::from(*cached)) != Some(&block) {
                    *cached = match palette.iter().position(|&p| p == block) {
                        Some(index) => index as u16,
                        None => {
                            palette.push(block);
                            (palette.len() - 1) as u16
                        }
                    };
                }
                last = (block, *cached);
                *cached
            };
            let (y, z, x) = (i >> 8, (i >> 4) & 15, i & 15);
            indices[(x << 8) | (z << 4) | y] = index;
        }
        let size = PaletteSize::from_palette_len(palette.len());
        Self {
            palette,
            size,
            indices: size.pack(&indices),
        }
    }

    /// Expand XZY indices word by word, excluding padding and the unused tail.
    fn unpack(&self) -> [u16; BLOCKS_PER_SUBCHUNK] {
        fn expand<const BITS: usize>(words: &[u32], indices: &mut [u16]) {
            let mask = (1 << BITS) - 1;
            for (&word, group) in words.iter().zip(indices.chunks_mut(32 / BITS)) {
                for (i, index) in group.iter_mut().enumerate() {
                    *index = ((word >> (i * BITS)) & mask) as u16;
                }
            }
        }
        let mut indices = [0; BLOCKS_PER_SUBCHUNK];
        if self.size != PaletteSize::Bits0 {
            with_index_width!(self.size, expand(&self.indices, &mut indices));
        }
        indices
    }

    /// Fill an entire Y layer with a block.
    fn fill_layer(&mut self, y: usize, block_id: u32) {
        let palette_idx = self.get_or_add_palette_entry(block_id);

        // If still single-value, nothing more to do
        if self.size == PaletteSize::Bits0 {
            return;
        }

        // Fill the layer
        for x in 0..SUBCHUNK_SIZE {
            for z in 0..SUBCHUNK_SIZE {
                self.set_palette_index(x, y, z, palette_idx);
            }
        }
    }

    /// Get block runtime ID at local coordinates (0-15 each).
    #[inline]
    fn get_block(&self, x: usize, y: usize, z: usize) -> u32 {
        // Fast path: single-value palette
        if self.size == PaletteSize::Bits0 {
            return self.palette[0];
        }

        let palette_idx = self.get_palette_index(x, y, z);
        self.palette[palette_idx as usize]
    }

    /// Get palette index using bit unpacking.
    #[inline]
    fn get_palette_index(&self, x: usize, y: usize, z: usize) -> u16 {
        // XZY order: (x << 8) | (z << 4) | y
        let block_idx = (x << 8) | (z << 4) | y;
        let bits = self.size as usize;
        let (word_idx, bit_pos) = self.size.location(block_idx);

        let mask = (1u32 << bits) - 1;
        let word = self.indices.get(word_idx).copied().unwrap_or(0);
        ((word >> bit_pos) & mask) as u16
    }

    /// Set block runtime ID at local coordinates (0-15 each).
    /// Returns the previous runtime ID.
    fn set_block(&mut self, x: usize, y: usize, z: usize, block_id: u32) -> u32 {
        let old = self.get_block(x, y, z);
        if old == block_id {
            return old;
        }

        let palette_idx = self.get_or_add_palette_entry(block_id);

        // If still single-value, nothing more to do
        if self.size == PaletteSize::Bits0 {
            return old;
        }

        self.set_palette_index(x, y, z, palette_idx);
        old
    }

    /// Set palette index using bit packing.
    #[inline]
    fn set_palette_index(&mut self, x: usize, y: usize, z: usize, index: u16) {
        let block_idx = (x << 8) | (z << 4) | y;
        let bits = self.size as usize;
        let (word_idx, bit_pos) = self.size.location(block_idx);

        let mask = (1u32 << bits) - 1;
        let word = &mut self.indices[word_idx];
        *word = (*word & !(mask << bit_pos)) | ((index as u32 & mask) << bit_pos);
    }

    /// Get palette index for a block, adding if needed. May trigger resize.
    fn get_or_add_palette_entry(&mut self, block_id: u32) -> u16 {
        // Check if already in palette
        for (i, &id) in self.palette.iter().enumerate() {
            if id == block_id {
                return i as u16;
            }
        }

        // Add new entry
        let new_idx = self.palette.len();
        self.palette.push(block_id);

        // Check if resize needed
        let needed_size = PaletteSize::from_palette_len(self.palette.len());
        if (needed_size as u8) > (self.size as u8) {
            self.grow_to(needed_size);
        }

        new_idx as u16
    }

    /// Grow storage to a larger bit width, preserving all data.
    fn grow_to(&mut self, new_size: PaletteSize) {
        let old_size = self.size;

        // Transitioning from single-value to multi-value
        if old_size == PaletteSize::Bits0 {
            self.size = new_size;
            self.indices = vec![0u32; new_size.word_count()];
            return;
        }

        self.indices = new_size.pack(&self.unpack());
        self.size = new_size;
    }

    /// Calculate bits needed per block index.
    #[allow(dead_code)]
    fn bits_per_block(&self) -> u8 {
        self.size as u8
    }

    /// Encode this storage with runtime-id palette entries written as `wire(id)`.
    fn encode(&self, buf: &mut BytesMut, wire: impl Fn(u32) -> u32) {
        let bits = self.size as u8;

        // Network encoding header: (bits_per_block << 1) | 1
        buf.put_u8((bits << 1) | 1);

        if bits == 0 {
            // Single-value: just the palette entry as signed varint
            write_signed_varint32(buf, wire(self.palette[0]) as i32);
        } else {
            // Write packed u32 words in little-endian
            for &word in &self.indices {
                buf.put_u32_le(word);
            }

            // Palette length as signed varint
            write_signed_varint32(buf, self.palette.len() as i32);

            // Palette entries as signed varints
            for &runtime_id in &self.palette {
                write_signed_varint32(buf, wire(runtime_id) as i32);
            }
        }
    }

    /// This storage as BDS saves a section it changed when the chunk unloads:
    /// when dropping the palette entries no cell uses lets a smaller width hold
    /// the palette, those entries go, the rest keep their order, and the width
    /// becomes the smallest that holds them (0 bits for one entry). Otherwise
    /// BDS keeps the palette, unused entries and all, and so does this (`None`).
    ///
    /// BDS never lists a state twice. A palette that does (a Java conversion
    /// can map two Java states to one Bedrock state, also in sections unastar
    /// saved before) is compacted whether or not the section changed: its later
    /// duplicates merge into the first, and unused entries go as well only when
    /// `changed`.
    fn compacted(&self, changed: bool) -> Option<Self> {
        if self.size == PaletteSize::Bits0 {
            return None;
        }
        let mut seen = std::collections::HashSet::with_capacity(self.palette.len());
        let listed_twice = !self.palette.iter().all(|&state| seen.insert(state));
        if !changed && !listed_twice {
            return None;
        }
        let mut indices = self.unpack();
        let mut used = vec![!changed; self.palette.len()];
        if changed {
            for &index in &indices {
                used[usize::from(index)] = true;
            }
        }
        // Kept entries in their order; a state listed again maps to its first.
        let mut palette: Vec<u32> = Vec::with_capacity(self.palette.len());
        let mut first = std::collections::HashMap::with_capacity(self.palette.len());
        let mut remap = vec![0u16; self.palette.len()];
        for (old, &state) in self.palette.iter().enumerate() {
            if used[old] {
                remap[old] = *first.entry(state).or_insert_with(|| {
                    palette.push(state);
                    (palette.len() - 1) as u16
                });
            }
        }
        let narrower = (PaletteSize::from_palette_len(palette.len()) as u8) < (self.size as u8);
        let compact = listed_twice || (changed && narrower);
        if !compact {
            return None;
        }
        let size = PaletteSize::from_palette_len(palette.len());
        for index in &mut indices {
            *index = remap[usize::from(*index)];
        }
        Some(Self {
            palette,
            size,
            indices: size.pack(&indices),
        })
    }

    /// Append this block storage in the persistent form BDS saves (header low
    /// bit 0): header `bits << 1`, the index words, the palette length as
    /// `i32 LE` (absent at 0 bits) and one `{name, states, version}` compound per
    /// palette entry, in palette order.
    ///
    /// Bits of a word that hold no index (the top bits at 3, 5 and 6 bits, and
    /// the slots past the 4096th) are written as zero, as BDS writes them.
    fn encode_persistent(&self, out: &mut Vec<u8>) {
        let bits = self.size as u8;
        out.push(bits << 1);
        if self.size != PaletteSize::Bits0 {
            let per_word = self.size.indices_per_word();
            let mask = |slots: usize| match slots * usize::from(bits) {
                32 => u32::MAX,
                used => (1u32 << used) - 1,
            };
            let last = self.indices.len() - 1;
            let last_slots = BLOCKS_PER_SUBCHUNK - last * per_word;
            for (i, &word) in self.indices.iter().enumerate() {
                let slots = if i == last { last_slots } else { per_word };
                out.extend_from_slice(&(word & mask(slots)).to_le_bytes());
            }
            let len =
                i32::try_from(self.palette.len()).expect("palettes hold at most 65536 entries");
            out.extend_from_slice(&len.to_le_bytes());
        }
        for &id in &self.palette {
            persistent::write_palette_entry(out, id);
        }
    }

    /// Decode one block storage of a sub-chunk record; returns (storage, bytes used).
    ///
    /// The header byte is `bits << 1 | form`. Form 0 is the persistent form BDS
    /// saves, and unastar too: palette entries are block names and states (see
    /// [`persistent`]). Form 1 is the runtime form: palette entries are runtime
    /// ids, as the network carries them and as unastar saved sub-chunks before
    /// it wrote the persistent form; such a storage is rewritten in form 0 the
    /// next time its column is saved. Either way every palette entry is a
    /// canonical block state.
    #[cfg(test)]
    fn decode_block_storage(data: &[u8]) -> Result<(Self, usize), String> {
        Self::decode_saved_blocks(data, &mut Unshaped::default())
    }

    /// The blocks of a section saved before 1.2.13: 4,096 numbers, then as many data
    /// values of 4 bits, the lower first, both with `y` fastest and `x` slowest. The light
    /// that follows is not read.
    fn decode_numbers(data: &[u8], unshaped: &mut Unshaped) -> Result<Self, String> {
        let (Some(numbers), Some(values)) = (
            data.get(..BLOCKS_PER_SUBCHUNK),
            data.get(BLOCKS_PER_SUBCHUNK..BLOCKS_PER_SUBCHUNK * 3 / 2),
        ) else {
            return Err("truncated block numbers".to_owned());
        };
        let registry = BlockRegistry::vanilla();
        let mut known = std::collections::HashMap::<(u8, u8), u32>::new();
        let mut dense = [0u32; BLOCKS_PER_SUBCHUNK];
        for (cell, &number) in numbers.iter().enumerate() {
            let value = values[cell / 2] >> (4 * (cell % 2)) & 15;
            let state = match known.entry((number, value)) {
                std::collections::hash_map::Entry::Occupied(state) => *state.get(),
                std::collections::hash_map::Entry::Vacant(free) => {
                    let block = unastar_data::block_upgrade::numbered(number, value);
                    unshaped.add(Unshaped::of_all(block.states.keys()));
                    let state = registry.state_of_today(&block);
                    *free.insert(state.ok_or_else(|| format!("{block:?} is not known"))?)
                }
            };
            let (x, z, y) = (cell >> 8, cell >> 4 & 15, cell & 15);
            dense[y << 8 | z << 4 | x] = state;
        }
        Ok(Self::from_dense_yzx(&dense))
    }

    fn decode_saved_blocks(data: &[u8], unshaped: &mut Unshaped) -> Result<(Self, usize), String> {
        match data.first() {
            None => Err("missing storage header".to_owned()),
            Some(header) if header & 1 == 0 => Self::decode_persistent(data, unshaped),
            Some(_) => {
                let (storage, used) = Self::decode_runtime(data)?;
                let registry = BlockRegistry::vanilla();
                if let Some(id) = storage
                    .palette
                    .iter()
                    .find(|&&id| registry.get_by_runtime_id(id).is_none())
                {
                    return Err(format!("runtime id {id} is not a block state"));
                }
                Ok((storage, used))
            }
        }
    }

    /// Header bit width and index words; returns (size, words, bytes used).
    fn decode_words(data: &[u8]) -> Result<(PaletteSize, Vec<u32>, usize), String> {
        let header = *data.first().ok_or("missing storage header")?;
        let bits = header >> 1;
        let size =
            PaletteSize::from_bits(bits).ok_or_else(|| format!("unsupported bit width {bits}"))?;
        let word_bytes = size.word_count() * 4;
        let words = data
            .get(1..1 + word_bytes)
            .ok_or_else(|| format!("truncated {bits}-bit index words"))?;
        let indices = words
            .chunks_exact(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        Ok((size, indices, 1 + word_bytes))
    }

    /// Decode a runtime-form storage (palette entries are runtime ids as
    /// signed varints, the length too); returns (storage, bytes used).
    fn decode_runtime(data: &[u8]) -> Result<(Self, usize), String> {
        let (size, indices, mut offset) = Self::decode_words(data)?;
        let len = if size == PaletteSize::Bits0 {
            1
        } else {
            let (len, used) =
                read_signed_varint32(&data[offset..]).ok_or("truncated runtime palette length")?;
            offset += used;
            palette_len(len)?
        };
        let mut palette = Vec::with_capacity(len.min(BLOCKS_PER_SUBCHUNK));
        for _ in 0..len {
            let (id, used) =
                read_signed_varint32(&data[offset..]).ok_or("truncated runtime palette entry")?;
            offset += used;
            palette.push(id as u32);
        }
        Ok((Self::checked(palette, size, indices)?, offset))
    }

    /// Decode a persistent-form storage, as BDS saves it: the palette length
    /// as i32 LE (absent when `bits` is 0, where the palette is one entry),
    /// then one NBT block state per entry; returns (storage, bytes used).
    fn decode_persistent(data: &[u8], unshaped: &mut Unshaped) -> Result<(Self, usize), String> {
        let (size, indices, mut offset) = Self::decode_words(data)?;
        let len = if size == PaletteSize::Bits0 {
            1
        } else {
            palette_len(read_i32_le(data, &mut offset)?)?
        };
        let mut palette = Vec::with_capacity(len.min(BLOCKS_PER_SUBCHUNK));
        for entry in 0..len {
            palette.push(
                persistent::read_palette_entry(data, &mut offset, unshaped)
                    .map_err(|error| format!("palette entry {entry}: {error}"))?,
            );
        }
        Ok((Self::checked(palette, size, indices)?, offset))
    }

    /// A decoded storage whose 4096 indices all name palette entries.
    ///
    /// Entries past what `size` can index are read (BDS reads such a palette
    /// too) but dropped, since no index reaches them and edits must never
    /// write an index the bit width cannot hold.
    fn checked(
        mut palette: Vec<u32>,
        size: PaletteSize,
        indices: Vec<u32>,
    ) -> Result<Self, String> {
        palette.truncate(1 << (size as u8));
        let storage = Self {
            palette,
            size,
            indices,
        };
        storage.check_indices()?;
        Ok(storage)
    }

    /// Every one of the 4096 indices must name a palette entry. BDS reads an
    /// index past its palette as the palette's first entry; it never writes
    /// one, so here it marks a corrupt record (see `docs/solutions/storage/`).
    fn check_indices(&self) -> Result<(), String> {
        if self.size == PaletteSize::Bits0 {
            return Ok(());
        }
        for index in 0..BLOCKS_PER_SUBCHUNK {
            let (x, z, y) = (index >> 8, (index >> 4) & 0xF, index & 0xF);
            let palette_index = self.get_palette_index(x, y, z);
            if usize::from(palette_index) >= self.palette.len() {
                return Err(format!(
                    "index {palette_index} at block {index} is outside the palette of {}",
                    self.palette.len()
                ));
            }
        }
        Ok(())
    }

    /// Append this storage in the Data3D biome format (see [`Chunk::encode_biomes_disk`]).
    fn encode_disk_biomes(&self, out: &mut Vec<u8>) {
        let bits = self.size as u8;
        out.push((bits << 1) | 1);
        if bits == 0 {
            out.extend_from_slice(&(self.palette[0] as i32).to_le_bytes());
            return;
        }
        for &word in &self.indices {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out.extend_from_slice(&(self.palette.len() as i32).to_le_bytes());
        for &id in &self.palette {
            out.extend_from_slice(&(id as i32).to_le_bytes());
        }
    }

    /// Decode one Data3D biome storage (not a copy marker); returns (storage, bytes used).
    /// Either value of the header's low bit is accepted.
    fn decode_disk_biomes(data: &[u8]) -> Result<(Self, usize), String> {
        let header = *data.first().ok_or("missing storage header")?;
        let bits = header >> 1;
        let size =
            PaletteSize::from_bits(bits).ok_or_else(|| format!("unsupported bit width {bits}"))?;
        let mut offset = 1;
        if size == PaletteSize::Bits0 {
            let id = read_biome_id(data, &mut offset)?;
            return Ok((Self::single_block(id), offset));
        }

        let word_bytes = size.word_count() * 4;
        let words = data
            .get(offset..offset + word_bytes)
            .ok_or("truncated index words")?;
        let indices: Vec<u32> = words
            .chunks_exact(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        offset += word_bytes;

        let palette_len = read_i32_le(data, &mut offset)?;
        if palette_len < 1 || palette_len as u64 > 1u64 << bits {
            return Err(format!(
                "palette length {palette_len} does not fit {bits}-bit indices"
            ));
        }
        let palette = (0..palette_len)
            .map(|_| read_biome_id(data, &mut offset))
            .collect::<Result<Vec<u32>, String>>()?;

        let storage = Self {
            palette,
            size,
            indices,
        };
        // Out-of-palette indices would read as air in `get_block`; reject them here.
        for index in 0..BLOCKS_PER_SUBCHUNK {
            let (x, z, y) = (index >> 8, (index >> 4) & 0xF, index & 0xF);
            let palette_index = storage.get_palette_index(x, y, z);
            if palette_index as usize >= storage.palette.len() {
                return Err(format!(
                    "index {palette_index} outside palette of {}",
                    storage.palette.len()
                ));
            }
        }
        Ok((storage, offset))
    }
}

fn same_bedrock_block(old: u32, new: u32) -> bool {
    if old == new {
        return true;
    }
    let registry = BlockRegistry::vanilla();
    match (
        registry.get_by_runtime_id(old),
        registry.get_by_runtime_id(new),
    ) {
        (Some(old), Some(new)) => old.id == new.id,
        _ => false,
    }
}

/// A block storage's palette length: at least one entry. More entries than the
/// bit width can index are allowed, as BDS reads them.
fn palette_len(len: i32) -> Result<usize, String> {
    usize::try_from(len)
        .ok()
        .filter(|&len| len >= 1)
        .ok_or_else(|| format!("palette length {len} is not positive"))
}

/// Read an i32 LE at `offset`, advancing it.
fn read_i32_le(data: &[u8], offset: &mut usize) -> Result<i32, String> {
    let bytes = data
        .get(*offset..*offset + 4)
        .ok_or("truncated i32 value")?;
    *offset += 4;
    Ok(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Read a Data3D palette entry (i32 LE biome id), rejecting negative ids.
fn read_biome_id(data: &[u8], offset: &mut usize) -> Result<u32, String> {
    let id = read_i32_le(data, offset)?;
    u32::try_from(id).map_err(|_| format!("negative biome id {id}"))
}

/// Write a signed varint32 (zigzag encoded).
fn write_signed_varint32(buf: &mut BytesMut, value: i32) {
    let zigzag = ((value << 1) ^ (value >> 31)) as u32;
    write_unsigned_varint32(buf, zigzag);
}

/// Write an unsigned varint32.
fn write_unsigned_varint32(buf: &mut BytesMut, mut value: u32) {
    loop {
        let mut byte = (value & 0x7F) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        buf.put_u8(byte);
        if value == 0 {
            break;
        }
    }
}

/// Read a signed varint32 (zigzag encoded).
/// Returns (value, bytes_consumed) or None if invalid.
fn read_signed_varint32(data: &[u8]) -> Option<(i32, usize)> {
    let (zigzag, consumed) = read_unsigned_varint32(data)?;
    // Decode zigzag: (n >> 1) ^ -(n & 1)
    let value = ((zigzag >> 1) as i32) ^ -((zigzag & 1) as i32);
    Some((value, consumed))
}

/// Read an unsigned varint32.
/// Returns (value, bytes_consumed) or None if invalid.
fn read_unsigned_varint32(data: &[u8]) -> Option<(u32, usize)> {
    let mut value: u32 = 0;
    let mut shift = 0;
    for (i, &byte) in data.iter().enumerate() {
        value |= ((byte & 0x7F) as u32) << shift;
        if byte & 0x80 == 0 {
            return Some((value, i + 1));
        }
        shift += 7;
        if shift >= 32 {
            return None; // Overflow
        }
    }
    None // Ran out of data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actors_obey_absolute_chunk_and_height_boundaries() {
        let mut chunk = Chunk::new(-2, -1);
        for position in [[-32, -64, -16], [-17, 319, -1]] {
            assert!(chunk.set_block_entity(BlockEntity::generated(
                position,
                "Chest",
                &[],
                None,
                None
            )));
        }
        for position in [
            [-33, 0, -1],
            [-16, 0, -1],
            [-17, -65, -1],
            [-17, 320, -1],
            [-17, 0, 0],
        ] {
            assert!(!chunk.set_block_entity(BlockEntity::generated(
                position,
                "Chest",
                &[],
                None,
                None
            )));
        }
        assert_eq!(chunk.block_entities().len(), 2);
        assert!(chunk.set_block_entity(BlockEntity::generated(
            [-32, -64, -16],
            "MobSpawner",
            &[],
            None,
            Some("minecraft:pig")
        )));
        assert_eq!(chunk.block_entities().len(), 2);
        assert!(chunk.remove_block_entity(-32, -64, -16));
        assert!(!chunk.remove_block_entity(-32, -64, -16));
        assert_eq!(chunk.block_entities()[0].position(), [-17, 319, -1]);
    }

    #[test]
    fn state_only_changes_preserve_actors_but_replacements_and_bulk_fills_remove_them() {
        let registry = BlockRegistry::vanilla();
        let chest = registry.get_by_name("minecraft:chest").unwrap();
        assert!(chest.min_state_id < chest.max_state_id);
        let mut chunk = Chunk::new(-1, -1);
        chunk.set_block(15, -1, 15, chest.min_state_id);
        let entity = BlockEntity::generated([-1, -1, -1], "Chest", &[], None, None);
        chunk.set_block_entity(entity.clone());
        chunk.set_block(15, -1, 15, chest.max_state_id);
        assert_eq!(chunk.block_entities(), std::slice::from_ref(&entity));
        chunk.set_block(15, -1, 15, *blocks::STONE);
        assert!(chunk.block_entities().is_empty());
        chunk.set_block(15, -1, 15, chest.min_state_id);
        chunk.set_block_entity(entity);
        chunk.fill_subchunk_solid(3, chest.max_state_id);
        assert_eq!(chunk.block_entities().len(), 1);
        chunk.fill_subchunk_solid(3, *blocks::AIR);
        assert!(chunk.block_entities().is_empty());
        chunk.set_block(15, 0, 15, chest.min_state_id);
        chunk.set_block_entity(BlockEntity::generated(
            [-1, 0, -1],
            "Chest",
            &[],
            None,
            None,
        ));
        chunk.fill_floor(1, *blocks::STONE);
        assert!(chunk.block_entities().is_empty());
    }

    #[test]
    fn subchunk_payload_contains_only_its_actors_after_block_storage() {
        use valentine::bedrock::codec::{BedrockCodec, Nbt};
        let mut chunk = Chunk::new(-1, -1);
        for y in [-64, -49, -48, -1, 0, 319] {
            chunk.set_block(15, y, 15, *blocks::STONE);
            chunk.set_block_entity(BlockEntity::generated(
                [-1, y as i32, -1],
                "Chest",
                &[],
                None,
                None,
            ));
        }
        for section in -4..20 {
            let bytes = chunk
                .encode_subchunk(section, crate::registry::block::BlockNetworkIds::Sequential)
                .unwrap();
            // The network block storage (runtime ids), then the actors.
            let mut blocks = BytesMut::new();
            chunk.sub_chunks[(section - (MIN_Y >> 4)) as usize].encode(
                &mut blocks,
                section as i8,
                |id| id,
            );
            assert!(bytes.starts_with(&blocks));
            let mut input = &bytes[blocks.len()..];
            let mut positions = Vec::new();
            while !input.is_empty() {
                let nbt = Nbt::decode(&mut input, ()).unwrap();
                positions.push(BlockEntity::from_network_nbt(nbt).unwrap().position());
            }
            let expected: Vec<_> = chunk
                .block_entities()
                .iter()
                .filter(|entity| entity.position()[1] >> 4 == section)
                .map(BlockEntity::position)
                .collect();
            assert_eq!(positions, expected);
            assert_eq!(
                chunk.has_block_entities_in_subchunk(section),
                !expected.is_empty()
            );
        }
        let ids = crate::registry::block::BlockNetworkIds::Sequential;
        assert!(chunk.encode_subchunk(i32::MIN, ids).is_none());
        assert!(chunk.encode_subchunk(20, ids).is_none());
    }

    #[test]
    fn test_chunk_creation() {
        let chunk = Chunk::new(1, -2);
        assert_eq!(chunk.x, 1);
        assert_eq!(chunk.z, -2);
        assert_eq!(chunk.sub_chunks.len(), SUBCHUNK_COUNT as usize);
    }

    #[test]
    fn from_dense_matches_block_by_block_construction() {
        let air = *blocks::AIR;
        let palette = [
            air,
            *blocks::STONE,
            *blocks::DIRT,
            *blocks::WATER,
            *blocks::DEEPSLATE,
        ];
        let mut dense = vec![air; SUBCHUNK_COUNT as usize * BLOCKS_PER_SUBCHUNK];
        let mut expected = Chunk::new(3, -2);
        let mut state = 0x9e37_79b9u32;
        for (i, slot) in dense.iter_mut().enumerate() {
            let y = (i >> 8) as i32;
            // Solid below y=200 with a few block kinds and holes, air above.
            if y < 200 {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let block = palette[(state % palette.len() as u32) as usize];
                *slot = block;
                let (z, x) = (((i >> 4) & 15) as u8, (i & 15) as u8);
                expected.set_block(x, (y + MIN_Y) as i16, z, block);
            }
        }
        let packed = Chunk::from_dense(3, -2, &dense, BlockStateSpace::Bedrock);
        for y in MIN_Y..MIN_Y + SUBCHUNK_COUNT as i32 * 16 {
            for z in 0..16u8 {
                for x in 0..16u8 {
                    assert_eq!(
                        packed.get_block(x, y as i16, z),
                        expected.get_block(x, y as i16, z)
                    );
                }
            }
        }
        for z in 0..16u8 {
            for x in 0..16u8 {
                assert_eq!(packed.height_map().at(x, z), expected.height_map().at(x, z));
            }
        }
    }

    #[test]
    fn test_biome_encoding() {
        let chunk = Chunk::new(0, 0);
        let biomes = chunk.encode_biomes();
        // 24 sections * (1 header + 1 byte varint for biome ID 0) + 1 border byte = 49 bytes
        assert_eq!(biomes.len(), SUBCHUNK_COUNT as usize * 2 + 1);
        // Last byte should be 0 (no border blocks)
        assert_eq!(*biomes.last().unwrap(), 0);
    }

    /// A client counts biome sections from the lowest block of its dimension,
    /// and reads as many as the dimension has.
    #[test]
    fn own_biomes_are_the_sections_of_the_dimension() {
        let mut quarts = QuartBiomes::filled(1);
        // The section from y 0 on.
        for (qx, qz) in (0..16).map(|i| (i % 4, i / 4)) {
            for qy in 16..20 {
                quarts.set(qx, qy, qz, 8);
            }
        }
        let mut chunk = Chunk::new(0, 0);
        chunk.set_biomes_from_quarts(&quarts, u32::from);
        let all = chunk.encode_biomes();
        assert_eq!(chunk.encode_own_biomes(), all, "the Overworld's 24");
        chunk.confine(&(0..128));
        let own = chunk.encode_own_biomes();
        assert_eq!(own.len(), 8 * 2 + 1);
        assert_eq!(own[..16], all[4 * 2..12 * 2]);
        assert_ne!(own[..2], own[2..4]);
        assert_eq!(own[16], 0, "no border blocks");
    }

    /// Data3D value: section 0 single-value biome 1, section 1 a copy marker,
    /// section 2 a 1-bit storage with biome 2 for x < 8 and 3 for x >= 8; the
    /// remaining sections are omitted.
    fn hand_made_data3d() -> Vec<u8> {
        let mut blob = vec![0u8; DATA3D_HEIGHTMAP_LEN];
        blob.push(1);
        blob.extend_from_slice(&1i32.to_le_bytes());
        blob.push(DATA3D_COPY_PREVIOUS);
        blob.push((1 << 1) | 1);
        // Index (x << 8) | (z << 4) | y, 32 per word: words 64.. cover x >= 8.
        for word in 0..128 {
            let bits: u32 = if word < 64 { 0 } else { u32::MAX };
            blob.extend_from_slice(&bits.to_le_bytes());
        }
        for value in [2i32, 2, 3] {
            blob.extend_from_slice(&value.to_le_bytes());
        }
        blob
    }

    #[test]
    fn data3d_decode_hand_made_blob_with_copy_marker() {
        let mut chunk = Chunk::new(0, 0);
        chunk
            .decode_biomes_disk(&hand_made_data3d())
            .expect("valid Data3D value");
        assert_eq!(chunk.biome_at(0, -64, 0), Some(1));
        assert_eq!(chunk.biome_at(15, -48, 15), Some(1), "copy of section 0");
        assert_eq!(chunk.biome_at(4, -33, 9), Some(1));
        assert_eq!(chunk.biome_at(7, -32, 15), Some(2));
        assert_eq!(chunk.biome_at(8, -17, 0), Some(3));
        // Missing sections repeat the last decoded one.
        assert_eq!(chunk.biome_at(0, 319, 9), Some(2));
        assert_eq!(chunk.biome_at(15, 100, 0), Some(3));
    }

    #[test]
    fn data3d_decode_rejects_malformed_values() {
        let blob = hand_made_data3d();
        let mut first_is_copy = vec![0u8; DATA3D_HEIGHTMAP_LEN];
        first_is_copy.push(DATA3D_COPY_PREVIOUS);
        let mut out_of_palette = blob.clone();
        let palette_len_at = blob.len() - 12;
        out_of_palette[palette_len_at..palette_len_at + 4].copy_from_slice(&1i32.to_le_bytes());
        out_of_palette.truncate(blob.len() - 4);

        let mut chunk = Chunk::new(0, 0);
        chunk.set_biome(9);
        for bad in [
            &blob[..blob.len() - 1],
            &blob[..DATA3D_HEIGHTMAP_LEN - 1],
            &blob[..DATA3D_HEIGHTMAP_LEN],
            &first_is_copy[..],
            &out_of_palette[..],
        ] {
            assert!(
                chunk.decode_biomes_disk(bad).is_err(),
                "{} bytes",
                bad.len()
            );
        }
        assert_eq!(
            chunk.biome_at(8, 0, 8),
            Some(9),
            "failed decode keeps biomes"
        );
    }

    /// The header byte of every biome section of a Data3D value.
    fn data3d_headers(data: &[u8]) -> Vec<u8> {
        let mut offset = DATA3D_HEIGHTMAP_LEN;
        let mut headers = Vec::new();
        while offset < data.len() {
            let header = data[offset];
            headers.push(header);
            if header == DATA3D_COPY_PREVIOUS {
                offset += 1;
                continue;
            }
            let (_, used) = PalettedStorage::decode_disk_biomes(&data[offset..]).unwrap();
            offset += used;
        }
        headers
    }

    #[test]
    fn data3d_round_trips_mixed_biomes_and_writes_heights() {
        let mut quarts = QuartBiomes::filled(1);
        for qz in 0..4 {
            for qx in 0..4 {
                for qy in 40..44 {
                    quarts.set(qx, qy, qz, 2);
                }
            }
        }
        quarts.set(3, 21, 0, 3);
        let mut chunk = Chunk::new(0, 0);
        chunk.set_biomes_from_quarts(&quarts, u32::from);
        chunk.set_block(3, 75, 5, *blocks::STONE);

        let data = chunk.encode_biomes_disk();
        let column = 3 + 5 * 16;
        assert_eq!(
            i16::from_le_bytes([data[2 * column], data[2 * column + 1]]),
            76 - MIN_Y as i16
        );
        // Stored up to section 11, the last that differs from the section
        // below (plains again above section 10); copy markers only above it.
        // BDS stops loading a chunk with a copy marker below a stored section.
        let headers = data3d_headers(&data);
        assert_eq!(headers.len(), SUBCHUNK_COUNT as usize);
        assert!(headers[..=11].iter().all(|&h| h != DATA3D_COPY_PREVIOUS));
        assert!(headers[12..].iter().all(|&h| h == DATA3D_COPY_PREVIOUS));

        let mut loaded = Chunk::new(0, 0);
        loaded
            .decode_biomes_disk(&data)
            .expect("own encoding decodes");
        assert_eq!(loaded.biome_at(12, 20, 0), Some(3));
        assert_eq!(loaded.biome_at(11, 20, 0), Some(1));
        assert_eq!(loaded.biome_at(0, 96, 15), Some(2));
        for x in 0..16 {
            for z in 0..16 {
                for y in MIN_Y as i16..MIN_Y as i16 + SUBCHUNK_COUNT as i16 * 16 {
                    assert_eq!(loaded.biome_at(x, y, z), chunk.biome_at(x, y, z));
                }
            }
        }
    }

    /// BDS stores 8 sections of a Nether column and 16 of one in the End, from the
    /// dimension's bottom, and its heights from there
    /// (`docs/solutions/storage/data3d-copy-markers-below-a-stored-section-stop-bds.md`). The 24 sections
    /// this server used to store there still load.
    #[test]
    fn data3d_has_the_sections_and_heights_of_its_dimension() {
        for (range, sections) in [(0..128, 8), (0..256, 16), (Chunk::STORAGE, 24)] {
            let mut quarts = QuartBiomes::filled(1);
            // Another biome from y 64 to 79.
            for (qx, qz) in (0..4).flat_map(|x| (0..4).map(move |z| (x, z))) {
                for qy in 32..36 {
                    quarts.set(qx, qy, qz, 2);
                }
            }
            let mut chunk = Chunk::new(0, 0);
            chunk.set_block_bounds(range.clone());
            chunk.set_biomes_from_quarts(&quarts, u32::from);
            chunk.set_block(3, 75, 5, *blocks::STONE);
            let data = chunk.encode_biomes_disk_of(&range);
            assert_eq!(data3d_headers(&data).len(), sections, "{range:?}");
            let height = |x: usize, z: usize| {
                let at = 2 * (x + z * 16);
                i32::from(i16::from_le_bytes([data[at], data[at + 1]]))
            };
            assert_eq!(height(3, 5), 76 - range.start);
            assert_eq!(height(0, 0), 0, "nothing stands there");

            for stored in [data, chunk.encode_biomes_disk()] {
                let mut loaded = Chunk::new(0, 0);
                loaded.decode_biomes_disk_of(&stored, &range).unwrap();
                for y in [0, 63, 64, 79, 80, 127] {
                    let expected = if (64..80).contains(&y) { 2 } else { 1 };
                    assert_eq!(loaded.biome_at(8, y, 8), Some(expected), "{range:?} {y}");
                }
            }
        }
    }

    #[test]
    fn test_heightmap_types() {
        let mut hm = HeightMap::new();
        for z in 0u8..16 {
            for x in 0u8..16 {
                hm.set(x, z, 16);
            }
        }

        // Subchunk y=0 (0..15): height 16 is above.
        assert_eq!(hm.for_subchunk(0).0, HeightMapType::TooHigh);

        // Subchunk y=1 (16..31): height 16 is within.
        let (ty, data) = hm.for_subchunk(1);
        assert_eq!(ty, HeightMapType::HasData);
        let data = data.expect("heightmap data");
        assert_eq!(data[0], 0);

        // Subchunk y=2 (32..47): height 16 is below.
        assert_eq!(hm.for_subchunk(2).0, HeightMapType::TooLow);
    }

    #[test]
    fn test_fill_floor() {
        let mut chunk = Chunk::new(0, 0);
        chunk.fill_floor(3, *blocks::GRASS_BLOCK);

        // Subchunk 4 should no longer be empty
        assert!(!chunk.sub_chunks[4].is_empty());

        // Subchunk 3 should still be empty (below Y=0)
        assert!(chunk.sub_chunks[3].is_empty());
    }

    #[test]
    fn layers_fill_where_they_are_named_and_inside_the_bounds_only() {
        let mut chunk = Chunk::new(0, 0);
        chunk.fill_layers(-70..-46, *blocks::STONE);
        let at = |chunk: &Chunk, y| chunk.get_block(3, y, 9) == *blocks::STONE;
        assert!((-64..-46).all(|y| at(&chunk, y)));
        assert!(!at(&chunk, -46));
        assert_eq!(chunk.height_map().at(3, 9), -46);
        assert_eq!(chunk.highest_subchunk(), 2);
        chunk.fill_layers(-48..-46, *blocks::AIR);
        assert_eq!(chunk.height_map().at(3, 9), -48);

        let mut nether = Chunk::new(0, 0);
        nether.set_block_bounds(0..128);
        nether.fill_layers(-64..-60, *blocks::STONE);
        assert_eq!(nether.highest_subchunk(), 0);
    }

    #[test]
    fn test_subchunk_encoding() {
        let mut chunk = Chunk::new(0, 0);
        chunk.fill_floor(1, *blocks::GRASS_BLOCK);

        // Y index 0 corresponds to subchunk index 4
        let data = chunk.encode_subchunk(0, crate::registry::block::BlockNetworkIds::Sequential);
        assert!(data.is_some());
        let data = data.unwrap();

        // Version 9, 1 storage, Y index 0
        assert_eq!(data[0], 9);
        assert_eq!(data[1], 1);
        assert_eq!(data[2] as i8, 0);
    }

    #[test]
    fn palette_widths_match_scalar_xzy_words_and_edits() {
        for len in [1, 2, 4, 8, 16, 32, 64, 256, 257] {
            let palette: Vec<_> = (0..len).map(|i| u32::MAX - i as u32).collect();
            let dense: Vec<_> = (0..BLOCKS_PER_SUBCHUNK).map(|i| palette[i % len]).collect();
            let mut storage = PalettedStorage::from_dense_yzx(&dense);
            assert_eq!(storage.palette, palette);
            let bits = storage.size as usize;
            if bits == 0 {
                assert!(storage.indices.is_empty());
                continue;
            }
            let n = 32 / bits;
            let mut expected = vec![0; BLOCKS_PER_SUBCHUNK.div_ceil(n)];
            let mut indices = [0u16; BLOCKS_PER_SUBCHUNK];
            for (i, index) in indices.iter_mut().enumerate() {
                let (x, z, y) = (i >> 8, (i >> 4) & 15, i & 15);
                let yzx = (y << 8) | (z << 4) | x;
                *index = (yzx % len) as u16;
                expected[i / n] |= u32::from(*index) << ((i % n) * bits);
                assert_eq!(storage.get_block(x, y, z), dense[yzx]);
            }
            assert_eq!(storage.indices, expected);
            assert_eq!(storage.unpack(), indices);
            for i in 0..BLOCKS_PER_SUBCHUNK {
                let index = (i + 1) % len;
                storage.set_palette_index(i >> 8, i & 15, (i >> 4) & 15, index as u16);
                let shift = (i % n) * bits;
                expected[i / n] &= !(((1u32 << bits) - 1) << shift);
                expected[i / n] |= (index as u32) << shift;
            }
            assert_eq!(storage.indices, expected);
        }
    }

    #[test]
    fn test_palette_size_word_counts() {
        assert_eq!(PaletteSize::Bits0.word_count(), 0);
        assert_eq!(PaletteSize::Bits1.word_count(), 128);
        assert_eq!(PaletteSize::Bits4.word_count(), 512);
        assert_eq!(PaletteSize::Bits8.word_count(), 1024);
        assert_eq!(PaletteSize::Bits16.word_count(), 2048);
    }

    #[test]
    fn test_single_block_zero_indices() {
        let storage = PalettedStorage::single_block(*blocks::AIR);
        assert_eq!(storage.size, PaletteSize::Bits0);
        assert!(storage.indices.is_empty());
        assert_eq!(storage.get_block(0, 0, 0), *blocks::AIR);
        assert_eq!(storage.get_block(15, 15, 15), *blocks::AIR);
    }

    #[test]
    fn test_storage_growth() {
        let mut storage = PalettedStorage::single_block(*blocks::AIR);

        // Add second block type - should grow to Bits1
        storage.set_block(0, 0, 0, *blocks::STONE);
        assert_eq!(storage.size, PaletteSize::Bits1);
        assert_eq!(storage.indices.len(), 128); // 512 bytes

        // Verify both blocks readable
        assert_eq!(storage.get_block(0, 0, 0), *blocks::STONE);
        assert_eq!(storage.get_block(1, 0, 0), *blocks::AIR);
    }

    #[test]
    fn test_memory_reduction() {
        // Typical terrain: ~10 block types = 4 bits
        let mut storage = PalettedStorage::single_block(*blocks::AIR);
        for i in 0..10 {
            storage.set_block(i, 0, 0, i as u32);
        }

        assert_eq!(storage.size, PaletteSize::Bits4);
        // 512 words × 4 bytes = 2048 bytes (vs 8192 with Vec<u16>)
        assert_eq!(storage.indices.len() * 4, 2048);
    }

    #[test]
    fn test_encode_decode_roundtrip() {
        let mut storage = PalettedStorage::single_block(*blocks::AIR);
        storage.set_block(5, 5, 5, *blocks::STONE);
        storage.set_block(10, 10, 10, *blocks::DIRT);

        let mut buf = BytesMut::new();
        storage.encode(&mut buf, |id| id);

        let (decoded, _) = PalettedStorage::decode_runtime(&buf).unwrap();

        assert_eq!(decoded.get_block(0, 0, 0), *blocks::AIR);
        assert_eq!(decoded.get_block(5, 5, 5), *blocks::STONE);
        assert_eq!(decoded.get_block(10, 10, 10), *blocks::DIRT);
    }

    /// The loader crashed counting blocks of a storage whose indices named
    /// entries past the end of its palette. Such a storage is a decode error
    /// in either palette form, and the section keeps its previous blocks.
    #[test]
    fn indices_outside_the_palette_are_errors_not_panics() {
        let mut storage = PalettedStorage::single_block(*blocks::AIR);
        for (x, block) in [*blocks::STONE, *blocks::DIRT, *blocks::GRASS_BLOCK]
            .into_iter()
            .enumerate()
        {
            storage.set_block(x, 0, 0, block);
        }
        assert_eq!(storage.size, PaletteSize::Bits2);
        storage.palette.truncate(2);
        let mut record = BytesMut::from(&[9u8, 1, 0][..]);
        storage.encode(&mut record, |id| id);

        let mut chunk = Chunk::new(0, 0);
        chunk.fill_subchunk_solid(4, *blocks::BEDROCK);
        let error = chunk.decode_subchunk(0, &record).unwrap_err();
        assert_eq!(
            error,
            "block storage: index 2 at block 256 is outside the palette of 2"
        );
        assert_eq!(chunk.get_block(0, 0, 0), *blocks::BEDROCK);

        // The same indices with the 2-bit persistent (BDS) header and palette.
        let mut persistent = vec![9u8, 1, 0, 2 << 1];
        for word in &storage.indices {
            persistent.extend_from_slice(&word.to_le_bytes());
        }
        persistent.extend_from_slice(&2i32.to_le_bytes());
        for name in ["minecraft:air", "minecraft:stone"] {
            persistent.extend_from_slice(&[10, 0, 0, 8, 4, 0]);
            persistent.extend_from_slice(b"name");
            persistent.extend_from_slice(&(name.len() as u16).to_le_bytes());
            persistent.extend_from_slice(name.as_bytes());
            persistent.extend_from_slice(&[10, 6, 0]);
            persistent.extend_from_slice(b"states");
            persistent.extend_from_slice(&[0, 0]);
        }
        let error = chunk.decode_subchunk(0, &persistent).unwrap_err();
        assert_eq!(
            error,
            "block storage: index 2 at block 256 is outside the palette of 2"
        );
        assert_eq!(chunk.get_block(0, 0, 0), *blocks::BEDROCK);
    }

    /// A palette length below one is an error. A palette longer than the bit
    /// width can index reads like BDS reads it: the extra entries are consumed
    /// (the next storage starts after them) and dropped, since no index
    /// reaches them. A huge length allocates nothing up front.
    #[test]
    fn palette_lengths_are_positive_and_may_exceed_the_bit_width() {
        let runtime = |len: i32, ids: &[u32]| {
            let mut wire = BytesMut::new();
            wire.put_u8((1 << 1) | 1);
            wire.put_bytes(0, PaletteSize::Bits1.word_count() * 4);
            write_signed_varint32(&mut wire, len);
            for &id in ids {
                write_signed_varint32(&mut wire, id as i32);
            }
            wire
        };
        let persistent = |len: i32| {
            let mut storage = vec![1 << 1];
            storage.resize(1 + PaletteSize::Bits1.word_count() * 4, 0);
            storage.extend_from_slice(&len.to_le_bytes());
            storage
        };
        for len in [-1, 0] {
            let expected = format!("palette length {len} is not positive");
            assert_eq!(
                PalettedStorage::decode_block_storage(&runtime(len, &[])).unwrap_err(),
                expected
            );
            assert_eq!(
                PalettedStorage::decode_block_storage(&persistent(len)).unwrap_err(),
                expected
            );
        }
        assert_eq!(
            PalettedStorage::decode_block_storage(&runtime(i32::MAX, &[])).unwrap_err(),
            "truncated runtime palette entry"
        );
        assert!(
            PalettedStorage::decode_block_storage(&persistent(i32::MAX))
                .unwrap_err()
                .contains("palette entry 0: palette entry is truncated")
        );

        let ids = [*blocks::STONE, *blocks::DIRT, *blocks::GRASS_BLOCK];
        let wire = runtime(3, &ids);
        let (storage, used) = PalettedStorage::decode_block_storage(&wire).unwrap();
        assert_eq!(used, wire.len());
        assert_eq!(storage.palette, ids[..2]);
        assert_eq!(storage.get_block(15, 15, 15), *blocks::STONE);
    }

    /// Record framing as BDS reads it: the section goes where the caller's Y
    /// (the LevelDB key) says whatever the version 9 Y byte holds, version 8
    /// has no Y byte, and bytes after the last storage are not read.
    #[test]
    fn record_framing_follows_the_key_not_the_y_byte() {
        let mut storage = PalettedStorage::single_block(*blocks::AIR);
        storage.set_block(0, 3, 0, *blocks::STONE);
        let mut body = BytesMut::new();
        storage.encode(&mut body, |id| id);

        let mut record = vec![9, 1, 5];
        record.extend_from_slice(&body);
        record.extend_from_slice(&[0xAB; 8]);
        let mut chunk = Chunk::new(0, 0);
        chunk.decode_subchunk(0, &record).unwrap();
        assert_eq!(chunk.get_block(0, 3, 0), *blocks::STONE);
        assert_eq!(chunk.get_block(0, 83, 0), *blocks::AIR);

        let mut version_8 = vec![8, 1];
        version_8.extend_from_slice(&body);
        let mut chunk = Chunk::new(0, 0);
        chunk.decode_subchunk(-2, &version_8).unwrap();
        assert_eq!(chunk.get_block(0, -29, 0), *blocks::STONE);
    }

    /// A runtime-form block palette may only hold canonical states: anything
    /// else would load and then fail wherever the state is looked up, such as
    /// when the section is sent to a client.
    #[test]
    fn runtime_palette_ids_must_be_block_states() {
        let unknown = BlockRegistry::vanilla().len() as u32 * 1000;
        let mut record = BytesMut::from(&[9u8, 1, 0][..]);
        PalettedStorage::single_block(unknown).encode(&mut record, |id| id);
        let mut chunk = Chunk::new(0, 0);
        assert_eq!(
            chunk.decode_subchunk(0, &record).unwrap_err(),
            format!("block storage: runtime id {unknown} is not a block state")
        );
        assert_eq!(chunk.get_block(0, 0, 0), *blocks::AIR);
    }

    #[test]
    fn test_all_palette_sizes() {
        // Test that we can write and read at various palette sizes
        for &(block_count, expected_size) in &[
            (1, PaletteSize::Bits0),
            (2, PaletteSize::Bits1),
            (4, PaletteSize::Bits2),
            (8, PaletteSize::Bits3),
            (16, PaletteSize::Bits4),
            (32, PaletteSize::Bits5),
            (64, PaletteSize::Bits6),
        ] {
            let mut storage = PalettedStorage::single_block(0);
            for i in 1..block_count {
                storage.set_block(i as usize % 16, (i as usize / 16) % 16, 0, i as u32);
            }
            assert_eq!(
                storage.size, expected_size,
                "Expected {:?} for {} blocks, got {:?}",
                expected_size, block_count, storage.size
            );

            // Verify all blocks can be read back
            for i in 1..block_count {
                let x = i as usize % 16;
                let y = (i as usize / 16) % 16;
                assert_eq!(storage.get_block(x, y, 0), i as u32);
            }
        }
    }

    #[test]
    fn test_fill_layer_bit_packed() {
        let mut storage = PalettedStorage::single_block(*blocks::AIR);

        // Fill layer 0 with stone
        storage.fill_layer(0, *blocks::STONE);

        // Check all blocks in layer 0 are stone
        for x in 0..16 {
            for z in 0..16 {
                assert_eq!(storage.get_block(x, 0, z), *blocks::STONE);
            }
        }

        // Check layer 1 is still air
        for x in 0..16 {
            for z in 0..16 {
                assert_eq!(storage.get_block(x, 1, z), *blocks::AIR);
            }
        }
    }
}

#[cfg(test)]
#[cfg(feature = "java-data")]
mod native_state_tests {
    use super::*;
    use unastar_noise::features::java_blocks::states;

    /// Java 1.21.11 chunks read plain air everywhere in a section holding only air
    /// states and ignore plain-air writes there; the stored variant reappears once
    /// a non-air block enters the section. Native carving of seed
    /// -55506848734215641 (Nether chunk 62500,-62500, section y 96..111) removed a
    /// netherrack shelf this way: 291 carved `cave_air` cells observed as `air`.
    #[test]
    fn all_air_sections_read_plain_air_until_a_block_enters_them() {
        let air = u32::from(states::AIR.0);
        let cave_air = u32::from(states::CAVE_AIR.0);
        let mut chunk = Chunk::new_in_space(-1, -1, BlockStateSpace::Java);
        chunk.set_block(15, 319, 15, u32::from(states::VOID_AIR.0));
        assert_eq!(chunk.get_block(15, 319, 15), air);
        assert_eq!(chunk.highest_subchunk(), 0);
        chunk.set_block(15, 10, 15, u32::from(states::STONE.0));
        assert_eq!(chunk.height_map().at(15, 15), 11);
        chunk.set_block(14, 10, 15, cave_air);
        assert_eq!(chunk.get_block(14, 10, 15), cave_air);
        chunk.set_block(15, 10, 15, cave_air);
        assert_eq!(chunk.height_map().at(15, 15), MIN_Y as i16);
        assert_eq!(chunk.get_block(14, 10, 15), air);
        assert_eq!(chunk.get_block(15, 10, 15), air);
        // A plain-air write into the all-air section leaves the stored cave air.
        assert_eq!(chunk.set_block(15, 10, 15, air), Some(air));
        chunk.set_block(0, 0, 0, u32::from(states::STONE.0));
        assert_eq!(chunk.get_block(15, 10, 15), cave_air);
        assert_eq!(chunk.get_block(14, 10, 15), cave_air);
        assert_eq!(chunk.get_block(1, 0, 0), air);
        chunk.convert_to_bedrock().unwrap();
        assert_eq!(chunk.state_space(), BlockStateSpace::Bedrock);
        assert_eq!(chunk.get_block(15, 10, 15), *blocks::AIR);
        assert_eq!(chunk.get_block(15, 320, 15), *blocks::AIR);
        assert_eq!(chunk.height_map().at(15, 15), MIN_Y as i16);
    }

    #[test]
    fn java_chest_property_changes_retain_contents_but_block_changes_remove_them() {
        let mut chunk = Chunk::new_in_space(0, 0, BlockStateSpace::Java);
        let actor = BlockEntity::generated([15, 10, 15], "Chest", &[], None, None);
        let east = states::CHEST.with("facing", "east");
        chunk.set_block(15, 10, 15, u32::from(states::CHEST.0));
        chunk.set_block_entity(actor.clone());
        chunk.set_block(15, 10, 15, u32::from(east.0));
        assert_eq!(chunk.block_entities(), std::slice::from_ref(&actor));
        chunk.set_block(15, 10, 15, u32::from(states::STONE.0));
        assert!(chunk.block_entities().is_empty());
        chunk.set_block(15, 10, 15, u32::from(east.0));
        chunk.set_block_entity(actor.clone());
        chunk.convert_to_bedrock().unwrap();
        assert_eq!(chunk.block_entities(), std::slice::from_ref(&actor));
        chunk.set_block(15, 10, 15, *blocks::STONE);
        assert!(chunk.block_entities().is_empty());
    }

    #[test]
    #[should_panic]
    fn canonical_ids_cannot_leak_into_bedrock_block_encoding() {
        let chunk = Chunk::new_in_space(0, 0, BlockStateSpace::Java);
        let _ = chunk.encode_subchunk_disk(0);
    }
}

#[cfg(test)]
mod layered_state_tests {
    use super::*;
    #[cfg(feature = "java-data")]
    use unastar_noise::features::JavaBlock;

    #[cfg(feature = "java-data")]
    #[test]
    fn java_waterlogging_and_aquatic_fluid_survive_the_single_projection_boundary() {
        let bars = JavaBlock::by_name("minecraft:iron_bars")
            .unwrap()
            .default_state();
        let wet = bars.with("waterlogged", "true");
        let dry = bars.with("waterlogged", "false");
        let plant = JavaBlock::by_name("minecraft:seagrass")
            .unwrap()
            .default_state();
        let flowing = JavaBlock::by_name("minecraft:water")
            .unwrap()
            .default_state()
            .with("level", "7");
        let mut chunk = Chunk::new_in_space(-1, -1, BlockStateSpace::Java);
        chunk.set_block(15, -1, 15, u32::from(wet.0));
        chunk.set_block(15, 0, 15, u32::from(dry.0));
        chunk.set_block(14, 0, 15, u32::from(plant.0));
        chunk.set_block(13, 0, 15, u32::from(flowing.0));
        assert_eq!(chunk.get_block(15, -1, 15), u32::from(wet.0));
        assert_eq!(
            chunk.get_block_layer(15, -1, 15, 1),
            BlockStateSpace::Java.air()
        );
        chunk.convert_to_bedrock().unwrap();
        assert_eq!(
            chunk.get_block(15, -1, 15),
            blocks::get_block_id("minecraft:iron_bars")
        );
        assert_eq!(
            chunk.get_block(15, 0, 15),
            blocks::get_block_id("minecraft:iron_bars")
        );
        assert_eq!(chunk.get_block_layer(15, -1, 15, 1), *blocks::WATER);
        assert_eq!(chunk.get_block_layer(15, 0, 15, 1), *blocks::AIR);
        assert_eq!(chunk.get_block_layer(14, 0, 15, 1), *blocks::WATER);
        assert_eq!(chunk.get_block_layer(13, 0, 15, 1), *blocks::AIR);
        for section in [-1, 0] {
            let wire = chunk
                .encode_subchunk(section, crate::registry::block::BlockNetworkIds::Sequential)
                .unwrap();
            assert_eq!(wire[1], 2);
            let mut decoded = Chunk::new(-1, -1);
            decoded.decode_subchunk(section, &wire).unwrap();
            let (x, y) = if section == -1 { (15, -1) } else { (14, 0) };
            assert_eq!(decoded.get_block_layer(x, y, 15, 1), *blocks::WATER);
            assert_eq!(decoded.get_block(x, y, 15), chunk.get_block(x, y, 15));
        }
        chunk.convert_to_bedrock().unwrap();
        assert_eq!(chunk.get_block_layer(15, -1, 15, 1), *blocks::WATER);
    }

    fn uniform_packet(version: u8, primary: u32, secondary: Option<u32>) -> Vec<u8> {
        let mut wire = BytesMut::new();
        wire.put_u8(version);
        wire.put_u8(1 + u8::from(secondary.is_some()));
        if version == 9 {
            wire.put_i8(-1);
        }
        wire.put_u8(1); // Runtime palette, zero bits per block.
        write_signed_varint32(&mut wire, primary as i32);
        if let Some(secondary) = secondary {
            wire.put_u8(1);
            write_signed_varint32(&mut wire, secondary as i32);
        }
        wire.to_vec()
    }

    #[test]
    fn two_storage_wire_versions_replace_both_layers_and_reject_partial_commits() {
        let primary = blocks::get_block_id("minecraft:iron_bars");
        let mut chunk = Chunk::new(0, 0);
        for version in [8, 9] {
            let wire = uniform_packet(version, primary, Some(*blocks::WATER));
            chunk.decode_subchunk(-1, &wire).unwrap();
            for (x, y, z) in [(0, -16, 0), (15, -1, 15)] {
                assert_eq!(chunk.get_block(x, y, z), primary);
                assert_eq!(chunk.get_block_layer(x, y, z, 1), *blocks::WATER);
            }
            assert!(chunk.decode_subchunk(-1, &wire[..wire.len() - 1]).is_err());
            assert_eq!(chunk.get_block_layer(15, -1, 15, 1), *blocks::WATER);
            chunk
                .decode_subchunk(-1, &uniform_packet(version, *blocks::AIR, None))
                .unwrap();
            assert_eq!(chunk.get_block(15, -1, 15), *blocks::AIR);
            assert_eq!(chunk.get_block_layer(15, -1, 15, 1), *blocks::AIR);
            assert_eq!(chunk.height_map().at(15, 15), MIN_Y as i16);
        }
        chunk
            .set_block_layers(15, -1, 15, primary, Some(*blocks::WATER))
            .unwrap();
        assert!(chunk.decode_subchunk(-1, &[9, 3, 255]).is_err());
        assert_eq!(chunk.get_block_layer(15, -1, 15, 1), *blocks::WATER);
        chunk.decode_subchunk(-1, &[9, 0, 255]).unwrap();
        assert_eq!(chunk.get_block_layer(15, -1, 15, 1), *blocks::AIR);
        assert_eq!(chunk.highest_subchunk(), 0);
    }

    #[test]
    fn primary_replacement_and_bulk_clear_remove_liquid_without_hiding_other_layers() {
        let mut chunk = Chunk::new(0, 0);
        chunk
            .set_block_layers(15, 0, 15, *blocks::AIR, Some(*blocks::WATER))
            .unwrap();
        chunk
            .set_block_layers(15, 319, 15, *blocks::AIR, Some(*blocks::WATER))
            .unwrap();
        assert_eq!(chunk.highest_subchunk(), 24);
        assert!(!chunk.is_subchunk_empty(19));
        assert_eq!(chunk.height_map().at(15, 15), 320);
        chunk.set_block(15, 319, 15, *blocks::AIR).unwrap();
        assert_eq!(chunk.get_block_layer(15, 319, 15, 1), *blocks::AIR);
        // Air in both layers: the section has no record.
        assert_eq!(chunk.encode_subchunk_disk(19), None);
        assert_eq!(chunk.height_map().at(15, 15), 1);
        assert_eq!(chunk.highest_subchunk(), 5);
        chunk.fill_subchunk_solid(4, *blocks::AIR);
        assert_eq!(chunk.get_block_layer(15, 0, 15, 1), *blocks::AIR);
        assert_eq!(chunk.height_map().at(15, 15), MIN_Y as i16);
        assert_eq!(chunk.highest_subchunk(), 0);
        chunk
            .set_block_layers(15, 1, 15, *blocks::AIR, Some(*blocks::WATER))
            .unwrap();
        chunk.fill_floor(2, *blocks::AIR);
        assert_eq!(chunk.height_map().at(15, 15), MIN_Y as i16);
        assert_eq!(chunk.encode_subchunk_disk(0), None);
    }

    #[test]
    fn clipping_world_bounds_cannot_reveal_old_secondary_water_after_expansion() {
        let mut chunk = Chunk::new(0, 0);
        chunk
            .set_block_layers(0, 319, 0, *blocks::AIR, Some(*blocks::WATER))
            .unwrap();
        chunk.set_block_bounds(0..256);
        chunk.set_block_bounds(MIN_Y..320);
        assert_eq!(chunk.get_block_layer(0, 319, 0, 1), *blocks::AIR);
        assert_eq!(chunk.encode_subchunk_disk(19), None);
        assert_eq!(chunk.highest_subchunk(), 0);
    }

    #[cfg(feature = "java-data")]
    #[test]
    fn unrepresentable_native_actor_bounds_leave_the_entire_source_chunk_unchanged() {
        let bars = JavaBlock::by_name("minecraft:iron_bars")
            .unwrap()
            .default_state()
            .with("waterlogged", "true");
        let mut chunk = Chunk::new_in_space(0, 0, BlockStateSpace::Java);
        chunk.set_block(0, 10, 0, u32::from(bars.0));
        chunk.set_native_block_entity(BlockEntity::pending_java([1, 10, 0], "minecraft:chest"));
        chunk.set_native_block_entity(BlockEntity::pending_java([1, 320, 0], "minecraft:chest"));
        let actors = chunk.block_entities().to_vec();
        assert!(chunk.convert_to_bedrock().is_err());
        assert_eq!(chunk.state_space(), BlockStateSpace::Java);
        assert_eq!(chunk.get_block(0, 10, 0), u32::from(bars.0));
        assert_eq!(
            chunk.get_block_layer(0, 10, 0, 1),
            BlockStateSpace::Java.air()
        );
        assert_eq!(chunk.block_entities(), actors.as_slice());
    }
}

/// The sub-chunk writer: BDS's persistent form and the palettes BDS saves.
#[cfg(test)]
mod persistent_form_tests {
    use super::*;
    use crate::registry::block::StateValue;

    fn state(name: &str, states: &[(&str, StateValue)]) -> u32 {
        let block = BlockRegistry::vanilla().get_by_name(name).unwrap();
        (block.min_state_id..=block.max_state_id)
            .find(|&id| {
                states
                    .iter()
                    .all(|&(key, value)| block.state_value(id, key) == Some(value))
            })
            .unwrap()
    }

    fn gold() -> u32 {
        state("minecraft:gold_block", &[])
    }

    fn diamond() -> u32 {
        state("minecraft:diamond_block", &[])
    }

    /// Storages of a record: (bits, palette length, header low bit).
    fn shape(record: &[u8]) -> Vec<(u8, usize, u8)> {
        let mut offset = 3;
        let mut out = Vec::new();
        for _ in 0..record[1] {
            let header = record[offset];
            let (storage, used) = PalettedStorage::decode_block_storage(&record[offset..]).unwrap();
            out.push((storage.size as u8, storage.palette.len(), header & 1));
            offset += used;
        }
        assert_eq!(offset, record.len(), "bytes after the storages");
        out
    }

    /// Every canonical state survives the writer and the reader: six sections
    /// hold all 22,091 states, saved by name and states and loaded back.
    #[test]
    fn every_block_state_round_trips_through_the_persistent_form() {
        let registry = BlockRegistry::vanilla();
        let states: Vec<u32> = registry
            .iter()
            .flat_map(|block| block.min_state_id..=block.max_state_id)
            .collect();
        assert_eq!(states.len(), 22_091);
        let mut chunk = Chunk::new(0, 0);
        for (i, &id) in states.iter().enumerate() {
            let (section, cell) = (i / BLOCKS_PER_SUBCHUNK, i % BLOCKS_PER_SUBCHUNK);
            let (x, z, y) = (cell >> 8, (cell >> 4) & 15, cell & 15);
            chunk.set_block(x as u8, (section * 16 + y) as i16, z as u8, id);
        }
        let mut loaded = Chunk::new(0, 0);
        for y in 0..6 {
            let record = chunk.encode_subchunk_disk(y).unwrap();
            assert!(shape(&record).iter().all(|&(_, _, form)| form == 0));
            loaded.decode_subchunk(y, &record).unwrap();
        }
        for (i, &id) in states.iter().enumerate() {
            let (section, cell) = (i / BLOCKS_PER_SUBCHUNK, i % BLOCKS_PER_SUBCHUNK);
            let (x, z, y) = (cell >> 8, (cell >> 4) & 15, cell & 15);
            assert_eq!(
                loaded.get_block(x as u8, (section * 16 + y) as i16, z as u8),
                id
            );
        }
    }

    /// An entry is `{name, states, version}` with the states sorted by name
    /// and typed as the registry types them, and `version` 18168865.
    #[test]
    fn palette_entries_are_written_as_bds_writes_them() {
        let lever = state(
            "minecraft:lever",
            &[
                ("lever_direction", StateValue::Str("north")),
                ("open_bit", StateValue::Byte(1)),
            ],
        );
        let mut entry = Vec::new();
        persistent::write_palette_entry(&mut entry, lever);
        let mut expected = vec![10, 0, 0, 8, 4, 0];
        expected.extend_from_slice(b"name");
        expected.extend_from_slice(&[15, 0]);
        expected.extend_from_slice(b"minecraft:lever");
        expected.extend_from_slice(&[10, 6, 0]);
        expected.extend_from_slice(b"states");
        expected.extend_from_slice(&[8, 15, 0]);
        expected.extend_from_slice(b"lever_direction");
        expected.extend_from_slice(&[5, 0]);
        expected.extend_from_slice(b"north");
        expected.extend_from_slice(&[1, 8, 0]);
        expected.extend_from_slice(b"open_bit");
        expected.push(1);
        expected.extend_from_slice(&[0, 3, 7, 0]);
        expected.extend_from_slice(b"version");
        expected.extend_from_slice(&18_168_865i32.to_le_bytes());
        expected.push(0);
        assert_eq!(entry, expected);
        let mut offset = 0;
        assert_eq!(
            persistent::read_palette_entry(&entry, &mut offset, &mut Unshaped::default()),
            Ok(lever)
        );
        assert_eq!(offset, entry.len());
    }

    /// The record framing: version 9, one storage, the y byte of the key, the
    /// persistent header, a 0-bit storage without a length, and no record for
    /// a section of air.
    #[test]
    fn records_frame_storages_as_bds_does() {
        let mut chunk = Chunk::new(0, 0);
        assert_eq!(chunk.encode_subchunk_disk(-2), None);
        chunk.fill_subchunk_solid(2, *blocks::STONE);
        let mut expected = vec![9, 1, (-2i8) as u8, 0];
        persistent::write_palette_entry(&mut expected, *blocks::STONE);
        assert_eq!(chunk.encode_subchunk_disk(-2), Some(expected));
        chunk.set_block(0, 0, 0, gold());
        let record = chunk.encode_subchunk_disk(0).unwrap();
        assert_eq!(&record[..4], &[9, 1, 0, 1 << 1]);
        assert_eq!(shape(&record), [(1, 2, 0)]);
        // Cleared again: no record.
        chunk.set_block(0, 0, 0, *blocks::AIR);
        assert_eq!(chunk.encode_subchunk_disk(0), None);
    }

    /// `[air, stone, gold, diamond]` with gold unused, as BDS saves it.
    fn unused_gold() -> Chunk {
        let mut chunk = Chunk::new(0, 0);
        chunk.set_block(0, 0, 0, *blocks::STONE);
        chunk.set_block(1, 0, 0, gold());
        chunk.set_block(2, 0, 0, diamond());
        chunk.set_block(1, 0, 0, *blocks::AIR);
        let mut loaded = Chunk::new(0, 0);
        let mut record = vec![9, 1, 0];
        chunk.sub_chunks[4].storage.encode_persistent(&mut record);
        loaded.decode_subchunk(0, &record).unwrap();
        loaded
    }

    /// An unchanged section keeps its palette; a changed one drops its unused
    /// entries only when that narrows the width, as BDS's save on unload.
    #[test]
    fn changed_sections_drop_unused_entries_only_to_narrow_the_width() {
        let unchanged = unused_gold();
        let record = unchanged.encode_subchunk_disk(0).unwrap();
        assert_eq!(shape(&record), [(2, 4, 0)]);

        // Stone into another cell: compaction would keep 2 bits, so gold stays.
        let mut same_width = unused_gold();
        same_width.set_block(5, 0, 0, *blocks::STONE);
        assert_eq!(
            shape(&same_width.encode_subchunk_disk(0).unwrap()),
            [(2, 4, 0)]
        );

        // Writing the block a cell holds changes nothing.
        let mut no_change = unused_gold();
        no_change.set_block(0, 0, 0, *blocks::STONE);
        assert_eq!(no_change.encode_subchunk_disk(0), Some(record));

        // Stone removed: [air, diamond] fits 1 bit.
        let mut narrower = unused_gold();
        narrower.set_block(0, 0, 0, *blocks::AIR);
        let compacted = narrower.encode_subchunk_disk(0).unwrap();
        assert_eq!(shape(&compacted), [(1, 2, 0)]);
        let mut loaded = Chunk::new(0, 0);
        loaded.decode_subchunk(0, &compacted).unwrap();
        assert_eq!(loaded.get_block(2, 0, 0), diamond());
        assert_eq!(loaded.get_block(0, 0, 0), *blocks::AIR);
        let palette = &loaded.sub_chunks[4].storage.palette;
        assert_eq!(palette, &[*blocks::AIR, diamond()]);

        // Diamond over the rest of the section: one entry left, 0 bits.
        let mut uniform = narrower;
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..16 {
                    uniform.set_block(x, y, z, diamond());
                }
            }
        }
        assert_eq!(
            shape(&uniform.encode_subchunk_disk(0).unwrap()),
            [(0, 1, 0)]
        );
    }

    /// A section keeps its liquid storage after the last waterlogged block is
    /// gone, as BDS does, and saves it compacted to a 0-bit `[air]`.
    #[test]
    fn the_liquid_storage_outlives_its_last_liquid_cell() {
        let slab = state(
            "minecraft:oak_slab",
            &[("minecraft:vertical_half", StateValue::Str("bottom"))],
        );
        let mut chunk = Chunk::new(0, 0);
        chunk.set_block(0, 0, 0, *blocks::STONE);
        chunk.set_block_layers(5, 5, 5, slab, Some(*blocks::WATER));
        let record = chunk.encode_subchunk_disk(0).unwrap();
        assert_eq!(shape(&record), [(2, 3, 0), (1, 2, 0)]);
        let mut loaded = Chunk::new(0, 0);
        loaded.decode_subchunk(0, &record).unwrap();
        assert_eq!(loaded.encode_subchunk_disk(0), Some(record));

        loaded.set_block(5, 5, 5, *blocks::STONE);
        assert_eq!(loaded.get_block_layer(5, 5, 5, 1), *blocks::AIR);
        assert_eq!(
            shape(&loaded.encode_subchunk_disk(0).unwrap()),
            [(1, 2, 0), (0, 1, 0)]
        );
        // Air in both layers: no record, liquid storage or not.
        loaded.set_block(0, 0, 0, *blocks::AIR);
        loaded.set_block(5, 5, 5, *blocks::AIR);
        assert_eq!(loaded.encode_subchunk_disk(0), None);
    }

    /// Bits of a word that hold no index are written as zero, as BDS writes
    /// them, even when a record read had them set.
    #[test]
    fn word_padding_is_written_as_zero() {
        let mut chunk = Chunk::new(0, 0);
        for (x, block) in [*blocks::STONE, *blocks::DIRT, gold(), diamond()]
            .into_iter()
            .enumerate()
        {
            chunk.set_block(x as u8, 0, 0, block);
        }
        let mut record = chunk.encode_subchunk_disk(0).unwrap();
        assert_eq!(shape(&record), [(3, 5, 0)]);
        let words = PaletteSize::Bits3.word_count();
        for word in record[4..4 + words * 4].chunks_exact_mut(4) {
            word[3] |= 0xC0; // the two padding bits of every 3-bit word
        }
        let mut loaded = Chunk::new(0, 0);
        loaded.decode_subchunk(0, &record).unwrap();
        let rewritten = loaded.encode_subchunk_disk(0).unwrap();
        for word in record[4..4 + words * 4].chunks_exact_mut(4) {
            word[3] &= 0x3F;
        }
        assert_eq!(rewritten, record);
    }

    /// Java-generated sections can map two Java states to one Bedrock state,
    /// also in sections unastar saved before; the saved palette lists each
    /// state once, as BDS's palettes do, whether or not the section changed.
    /// An unchanged section keeps its unused entries.
    #[test]
    fn a_state_listed_twice_is_saved_once() {
        let mut storage = PalettedStorage::single_block(*blocks::AIR);
        storage.set_block(0, 0, 0, *blocks::STONE);
        storage.set_block(1, 0, 0, *blocks::DIRT);
        storage.set_block(2, 0, 0, gold());
        storage.set_block(2, 0, 0, *blocks::AIR); // gold unused
        storage.palette[2] = *blocks::STONE; // dirt's entry now names stone too
        let mut section = SubChunk::with_storage(storage, None, BlockStateSpace::Bedrock);
        for (changed, expected) in [(false, [(2, 3, 0)]), (true, [(1, 2, 0)])] {
            section.changed = changed;
            let record = section.encode_disk(0).unwrap();
            assert_eq!(shape(&record), expected, "changed {changed}");
            let mut loaded = Chunk::new(0, 0);
            loaded.decode_subchunk(0, &record).unwrap();
            assert_eq!(loaded.get_block(0, 0, 0), *blocks::STONE);
            assert_eq!(loaded.get_block(1, 0, 0), *blocks::STONE);
            assert_eq!(loaded.get_block(2, 0, 0), *blocks::AIR);
        }
    }
}
