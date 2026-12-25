//! Block registry for runtime block management.
//!
//! Blocks are more complex than items/entities because of block states.
//! Each block type has multiple runtime IDs (one per state combination).

use super::RegistryEntry;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, OnceLock};
use unastar_data::added::{self, Added};
pub use unastar_data::blocks::{BlockId, StateValue};

const MISSING_INDEX: usize = usize::MAX;

static VANILLA_BLOCK_REGISTRY: LazyLock<Arc<BlockRegistry>> = LazyLock::new(|| {
    let mut registry = BlockRegistry::new();
    registry.load_vanilla();
    Arc::new(registry)
});

/// The liquid of a block state (material and `liquid_depth`), resolved once
/// from the block data (`unastar_data::motion`); the movement simulation's
/// own types.
pub use unastar_rules::movement::{LiquidKind, LiquidState};

/// Runtime block entry in the registry.
#[derive(Debug, Clone)]
pub struct BlockEntry {
    /// Registry ID: the block's first canonical runtime state ID.
    pub id: u32,
    /// String identifier (e.g., "minecraft:stone").
    pub string_id: String,
    /// Native identifier, retained in the name field for registry consumers.
    pub name: String,
    /// Number of known canonical state variants.
    ///
    /// This currently mirrors `state_id_count` because the normalized block
    /// artifact intentionally treats canonical runtime ranges as the source of
    /// truth until richer native state metadata exists.
    pub state_count: u32,
    /// Number of canonical runtime state IDs in this block's range.
    pub state_id_count: u32,
    /// Minimum runtime state ID (from canonical block states).
    pub min_state_id: u32,
    /// Maximum runtime state ID (from canonical block states).
    pub max_state_id: u32,
    /// Default state ID for this block.
    pub default_state_id: u32,
    /// Native destroy speed of the first canonical state.
    pub hardness: f32,
    /// Native explosion resistance of the first canonical state.
    pub resistance: f32,
    /// Inverse native opaque-full-block flag of the first canonical state.
    pub is_transparent: bool,
    /// Native emitted light level of the first canonical state.
    pub emit_light: u8,
    /// Native light damping of the first canonical state.
    pub filter_light: u8,
    /// Generated native row: tags, physics flags, friction, shape and the
    /// per-state property table.
    pub data: &'static unastar_data::blocks::BlockData,
}

/// The entries of the added blocks, each at its first state's place among them:
/// read without a lock.
static ADDED_ENTRIES: LazyLock<Box<[OnceLock<Box<BlockEntry>>]>> = LazyLock::new(|| {
    let states = added::MAX_STATES + added::MAX_STAND_INS;
    (0..states).map(|_| OnceLock::new()).collect()
});

/// The block of a state that was added beside the vanilla ones, by whatever
/// server.
#[cold]
fn added_entry(runtime_id: u32) -> Option<&'static BlockEntry> {
    let block = added::of(runtime_id)?;
    let place = (block.data.min_state_id - added::FIRST_STATE) as usize;
    let entry = ADDED_ENTRIES.get(place)?;
    Some(entry.get_or_init(|| Box::new(BlockEntry::of(&block.data))))
}

impl BlockEntry {
    fn of(block: &'static unastar_data::blocks::BlockData) -> Self {
        Self {
            id: block.id,
            string_id: block.identifier.to_string(),
            name: block.name.to_string(),
            state_count: block.state_id_count,
            state_id_count: block.state_id_count,
            min_state_id: block.min_state_id,
            max_state_id: block.max_state_id,
            default_state_id: block.default_state_id,
            hardness: block.hardness,
            resistance: block.resistance,
            is_transparent: block.is_transparent,
            emit_light: block.emit_light,
            filter_light: block.filter_light,
            data: block,
        }
    }

    /// The block's type.
    #[inline]
    pub fn block_id(&self) -> BlockId {
        BlockId(self.id)
    }

    /// Whether the native block tag list contains `tag`.
    pub fn has_tag(&self, tag: &str) -> bool {
        self.data.tags.contains(&tag)
    }

    /// Value of a state property in this block's canonical state `runtime_id`.
    pub fn state_value(&self, runtime_id: u32, property: &str) -> Option<StateValue> {
        self.data.state_value(runtime_id, property)
    }

    /// The canonical state equal to `runtime_id` except for `property`.
    pub fn with_state_value(
        &self,
        runtime_id: u32,
        property: &str,
        value: StateValue,
    ) -> Option<u32> {
        self.data.with_state_value(runtime_id, property, value)
    }

    /// This block's default state with every property value that `state` of
    /// `from` has and this block shares: a stripped log along the same axis, a
    /// copper stair turned the same way at another oxidation stage.
    pub fn state_like(&self, from: &BlockEntry, state: u32) -> u32 {
        let mut out = self.default_state_id;
        for property in from.data.properties {
            if let Some(value) = from.state_value(state, property.name) {
                out = self
                    .with_state_value(out, property.name, value)
                    .unwrap_or(out);
            }
        }
        out
    }
}

impl RegistryEntry for BlockEntry {
    fn id(&self) -> u32 {
        self.id
    }

    fn string_id(&self) -> &str {
        &self.string_id
    }
}

/// A block-state property value as saved worlds store it: one field of a
/// palette entry's `states` compound, borrowed from the bytes it was read from.
/// Fixtures spell it `{"byte": 1}`, `{"int": 0}` or `{"str": "bottom"}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SavedStateValue<'a> {
    /// `TAG_Byte` (booleans such as `open_bit`).
    Byte(u8),
    /// `TAG_Int`.
    Int(i32),
    /// `TAG_String`.
    Str(#[serde(borrow)] &'a str),
}

impl SavedStateValue<'_> {
    pub(crate) fn owned(self) -> added::OwnedValue {
        match self {
            Self::Byte(byte) => added::OwnedValue::Byte(byte),
            Self::Int(int) => added::OwnedValue::Int(int),
            Self::Str(text) => added::OwnedValue::Str(text.to_owned()),
        }
    }

    /// Same value and same NBT type as the registry's `value`.
    fn is(self, value: StateValue) -> bool {
        match (self, value) {
            (Self::Byte(saved), StateValue::Byte(known)) => saved == known,
            (Self::Int(saved), StateValue::Int(known)) => saved == known,
            (Self::Str(saved), StateValue::Str(known)) => saved == known,
            _ => false,
        }
    }
}

/// A saved `{name, states}` pair that names no canonical block state.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UnknownBlockState {
    /// No block has this name.
    #[error("unknown block `{0}`")]
    Block(String),
    /// The block exists but has no state with exactly these properties.
    #[error("block `{name}` has no state {states}")]
    State { name: String, states: String },
    /// The block belongs to a pack that is gone, and cannot be kept.
    #[error("block `{name}` cannot be kept: {reason}")]
    NotKept { name: String, reason: String },
}

/// Whether a block of this name is of a pack, not of the game.
fn is_of_a_pack(name: &str) -> bool {
    name.split_once(':')
        .is_some_and(|(namespace, _)| namespace != "minecraft")
}

/// A block or block state a system needs when it loads is not in the block
/// registry.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MissingBlock {
    #[error("the block registry has no `{0}`")]
    Block(BlockId),
    #[error("`{block}` has no state with {property} = {value}")]
    State {
        block: BlockId,
        property: &'static str,
        value: String,
    },
}

/// `{key=value, ...}` in the saved order, values tagged with their NBT type.
fn describe_states(states: &[(&str, SavedStateValue<'_>)]) -> String {
    let fields: Vec<String> = states
        .iter()
        .map(|(key, value)| match value {
            SavedStateValue::Byte(byte) => format!("{key}={byte}b"),
            SavedStateValue::Int(int) => format!("{key}={int}"),
            SavedStateValue::Str(text) => format!("{key}={text:?}"),
        })
        .collect();
    format!("{{{}}}", fields.join(", "))
}

/// Block registry with O(1) runtime_id -> block lookup.
#[derive(Debug, Clone, Default)]
pub struct BlockRegistry {
    entries: Vec<BlockEntry>,
    /// Maps each block's first canonical state ID to its entry.
    id_map: HashMap<u32, usize>,
    /// Maps string ID to entry index.
    name_map: HashMap<String, usize>,
    /// Maps runtime state ID to entry index. Index = runtime_id.
    runtime_id_map: Vec<usize>,
    /// Water/lava identity and depth, indexed by canonical runtime state.
    liquid_states: Vec<Option<LiquidState>>,
    /// Hashed network id of each canonical runtime state. Index = runtime_id.
    network_hashes: Vec<u32>,
    /// Canonical runtime state of each hashed network id.
    runtime_by_hash: HashMap<u32, u32>,
    /// Neighbour connection facts and canonical transitions, resolved at load.
    pub(super) connections: Arc<super::collision::ConnectionCache>,
}

/// How block states are numbered on the wire, as `StartGame`'s
/// `block_network_ids_are_hashes` advertises to the client.
///
/// Internally (chunks, storage, items, plugins) a block state is always its
/// canonical palette ordinal; only packet encoding and decoding translate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockNetworkIds {
    /// Each state's 32-bit FNV-1a hash of its `{name, states}` NBT, independent
    /// of palette order. BDS 1.26.51 advertises this.
    #[default]
    Hashed,
    /// The canonical palette ordinal. The client numbers its built-in blocks
    /// plus the blocks `StartGame` defines, so this requires
    /// [`BlockRegistry::to_block_properties`] to define every data-driven block.
    Sequential,
    /// [`Self::Sequential`] on a server whose packs bring blocks, which no
    /// configuration names: see [`Self::with_blocks_of`].
    #[serde(skip)]
    Mixed(&'static Numbering),
}

/// The numbers of all states of a server with blocks of packs, one after the other. The
/// palette is in the order of the names' 64-bit FNV-1 hash: the test shows that all 1,477
/// vanilla blocks are. So a pack's block stands among them and moves all that follow.
/// Provisional: that clients put them there too, and the order of a block's states.
#[derive(Debug, PartialEq, Eq)]
pub struct Numbering {
    /// By vanilla state.
    vanilla: Box<[u32]>,
    /// First and last state of each block of a pack and the number of the first, by state.
    added: Box<[(u32, u32, u32)]>,
    /// The state of each number.
    states: Box<[u32]>,
}

impl Numbering {
    fn of(registry: &BlockRegistry) -> Self {
        let mut blocks: Vec<&BlockEntry> = registry.iter().collect();
        blocks.sort_by_cached_key(|block| name_hash(&block.string_id));
        let mut vanilla = vec![0; added::FIRST_STATE as usize];
        let mut own = Vec::new();
        let mut states = Vec::new();
        for block in blocks {
            let first = states.len() as u32;
            if block.min_state_id >= added::FIRST_STATE {
                own.push((block.min_state_id, block.max_state_id, first));
            }
            for state in block.min_state_id..=block.max_state_id {
                if let Some(number) = vanilla.get_mut(state as usize) {
                    *number = states.len() as u32;
                }
                states.push(state);
            }
        }
        own.sort_unstable();
        Self {
            vanilla: vanilla.into(),
            added: own.into(),
            states: states.into(),
        }
    }

    /// The number of `state`; `None` for one no pack of this server defines.
    fn number(&self, state: u32) -> Option<u32> {
        if let Some(number) = self.vanilla.get(state as usize) {
            return Some(*number);
        }
        let after = self.added.partition_point(|(first, ..)| *first <= state);
        let (first, last, number) = self.added.get(after.checked_sub(1)?)?;
        (state <= *last).then(|| number + (state - first))
    }
}

/// FNV-1 with 64 bits, by which the palette is ordered.
fn name_hash(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte| {
        hash.wrapping_mul(0x0100_0000_01b3) ^ u64::from(byte)
    })
}

impl BlockNetworkIds {
    /// `StartGame.block_network_ids_are_hashes`.
    pub fn is_hashed(self) -> bool {
        self == Self::Hashed
    }

    /// This numbering on a server with the blocks of `registry`. The table of one
    /// with blocks of packs is made once and stays for the rest of the process.
    pub fn with_blocks_of(self, registry: &BlockRegistry) -> Self {
        match self {
            Self::Sequential if registry.has_added() => {
                Self::Mixed(Box::leak(Box::new(Numbering::of(registry))))
            }
            other => other,
        }
    }

    /// Wire id of a canonical runtime state of the vanilla palette.
    ///
    /// # Panics
    /// If `runtime_id` is not a vanilla canonical state; internal block ids
    /// always are.
    pub fn to_wire(self, runtime_id: u32) -> u32 {
        match self {
            // Clients number only what they know. No pack brings blocks to a server
            // with this numbering, so an added state is one nobody defines. The same
            // state shows such a one among a pack's.
            Self::Sequential if added::of(runtime_id).is_some() => BlockId::UNKNOWN.0,
            Self::Sequential => runtime_id,
            Self::Mixed(numbers) => numbers
                .number(runtime_id)
                .or_else(|| numbers.number(BlockId::UNKNOWN.0))
                .expect("minecraft:unknown is a vanilla block"),
            Self::Hashed => BlockRegistry::vanilla()
                .network_hash(runtime_id)
                .unwrap_or_else(|| {
                    panic!("block runtime id {runtime_id} is not a canonical state")
                }),
        }
    }

    /// Canonical runtime state of a wire id a client sent, if it names a vanilla
    /// one. For those of a server's packs ask
    /// [`ItemRegistry::block_from_wire`](super::ItemRegistry::block_from_wire).
    pub fn from_wire(self, wire_id: u32) -> Option<u32> {
        let registry = BlockRegistry::vanilla();
        match self {
            Self::Sequential => registry.get_by_runtime_id(wire_id).map(|_| wire_id),
            Self::Mixed(numbers) => numbers.states.get(wire_id as usize).copied(),
            Self::Hashed => registry.runtime_by_hash.get(&wire_id).copied(),
        }
    }

    /// [`Self::to_wire`] for an item descriptor's `block_runtime_id`.
    ///
    /// Item stacks store a canonical ordinal where 0 doubles as "not a block".
    /// Ordinal 0 is also a real state (the sole state of one vanilla block,
    /// `minecraft:cyan_terracotta` in 1.26.51), so the item decides: BDS sends
    /// that block item with its hash, every other 0 stays 0.
    pub fn item_block_to_wire(self, item_network_id: i32, runtime_id: u32) -> u32 {
        if runtime_id == 0 && item_network_id != super::item::ordinal_zero_block_item() {
            0
        } else {
            self.to_wire(runtime_id)
        }
    }

    /// [`Self::from_wire`] for an item descriptor's `block_runtime_id`.
    pub fn item_block_from_wire(self, wire_id: u32) -> Option<u32> {
        if wire_id == 0 {
            Some(0)
        } else {
            self.from_wire(wire_id)
        }
    }
}

impl BlockRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Shared vanilla-only, read-only registry snapshot for systems that need
    /// protocol block IDs outside ECS resource access.
    ///
    /// Runtime-mutated or plugin-provided block registries should flow through
    /// explicit `BlockRegistry` resources instead of this global snapshot.
    pub fn vanilla() -> &'static Self {
        &VANILLA_BLOCK_REGISTRY
    }

    /// [`Self::vanilla`] for a server to hold: every server without blocks of
    /// packs has this one.
    pub fn shared_vanilla() -> Arc<Self> {
        Arc::clone(&VANILLA_BLOCK_REGISTRY)
    }

    /// Load vanilla blocks from the normalized block artifact.
    ///
    /// Canonical ranges and physical measurements come from protocolgen's
    /// native BDS 1.26.51 snapshot through `unastar-data`.
    pub fn load_vanilla(&mut self) {
        use unastar_data::blocks::ALL_BLOCKS;

        self.entries.clear();
        self.id_map.clear();
        self.name_map.clear();

        // Find max runtime_id to size the lookup table.
        let max_rid = ALL_BLOCKS
            .iter()
            .map(|block| block.max_state_id)
            .max()
            .unwrap_or(0);
        self.runtime_id_map = vec![MISSING_INDEX; (max_rid + 1) as usize];
        self.liquid_states = vec![None; self.runtime_id_map.len()];
        self.network_hashes = vec![0; self.runtime_id_map.len()];
        self.runtime_by_hash.clear();
        for block in ALL_BLOCKS.iter() {
            let entry = BlockEntry::of(block);

            let entry_index = self.entries.len();

            // Fill the runtime_id -> entry mapping for every state.
            for rid in entry.min_state_id..=entry.max_state_id {
                self.runtime_id_map[rid as usize] = entry_index;
                let hash = block.network_hashes[(rid - entry.min_state_id) as usize];
                self.network_hashes[rid as usize] = hash;
                assert!(
                    self.runtime_by_hash.insert(hash, rid).is_none(),
                    "duplicate block network hash {hash}"
                );
            }

            for rid in block.min_state_id..=block.max_state_id {
                self.liquid_states[rid as usize] = unastar_data::motion::liquid(rid);
            }

            // Registry IDs are unique first-palette ordinals.
            self.id_map.entry(entry.id).or_insert(entry_index);
            self.name_map.insert(entry.string_id.clone(), entry_index);
            self.entries.push(entry);
        }
        self.connections = Arc::new(super::collision::ConnectionCache::new(self));
    }

    /// Makes a block of a pack known here, by name and network numbers.
    /// [`Self::connect_added`] follows the last one.
    pub fn add_block(&mut self, block: &'static Added) -> Result<(), String> {
        let data = &block.data;
        if self.name_map.contains_key(data.identifier) {
            return Err(format!("there is a block {} already", data.identifier));
        }
        let taken = |hash: &&u32| self.runtime_by_hash.contains_key(*hash);
        if let Some(hash) = data.network_hashes.iter().find(taken) {
            return Err(format!(
                "another block has the network number {hash} of one of its states"
            ));
        }
        let states = data.min_state_id..=data.max_state_id;
        self.runtime_by_hash
            .extend(data.network_hashes.iter().copied().zip(states.clone()));
        let len = self
            .runtime_id_map
            .len()
            .max(data.max_state_id as usize + 1);
        self.runtime_id_map.resize(len, MISSING_INDEX);
        self.liquid_states.resize(len, None);
        self.network_hashes.resize(len, 0);
        let index = self.entries.len();
        for state in states {
            self.runtime_id_map[state as usize] = index;
            self.network_hashes[state as usize] = block.network_hash(state);
        }
        self.id_map.insert(data.id, index);
        self.name_map.insert(data.identifier.to_owned(), index);
        self.entries.push(BlockEntry::of(data));
        Ok(())
    }

    /// Works out how fences and walls meet the added blocks.
    pub fn connect_added(&mut self) {
        self.connections = Arc::new(super::collision::ConnectionCache::new(self));
    }

    /// The network number and state of every state of this registry's packs.
    pub fn added_network_numbers(&self) -> impl Iterator<Item = (u32, u32)> {
        let added = self
            .entries
            .iter()
            .filter(|entry| entry.id >= added::FIRST_STATE);
        added.flat_map(|entry| {
            let states = entry.min_state_id..=entry.max_state_id;
            entry.data.network_hashes.iter().copied().zip(states)
        })
    }

    /// Whether this registry has blocks of packs.
    pub fn has_added(&self) -> bool {
        self.runtime_id_map.len() > added::FIRST_STATE as usize
    }

    /// The state of this registry's own block that `state`, read from a saved
    /// world, stands for. `None`: `state` stands for none, or for a block that
    /// is not defined here, and stays as it is.
    ///
    /// A pack can change the states of its block between two starts. What the
    /// saved ones do not say, or say with a value there is no more, is the
    /// default (provisional).
    pub fn defined(&self, state: u32) -> Option<u32> {
        let saved = &added::of(state).filter(|block| block.is_placeholder)?.data;
        let block = self.get_by_name(saved.identifier)?.data;
        let states = saved.properties.iter();
        Some(states.fold(block.default_state_id, |state, property| {
            let value = property.values[0];
            let known = block.with_state_value(state, property.name, value);
            known.unwrap_or(state)
        }))
    }

    /// [`Self::state_by_properties`] for a block of a saved world, which can be of
    /// a pack: this server's own then, whatever states it had when it was saved
    /// ([`Self::defined`]), or a state that keeps name and values.
    pub fn saved_state(
        &self,
        name: &str,
        states: &[(&str, SavedStateValue<'_>)],
    ) -> Result<u32, UnknownBlockState> {
        if !is_of_a_pack(name) {
            return self.state_by_properties(name, states);
        }
        let not_kept = |reason: String| UnknownBlockState::NotKept {
            name: name.to_owned(),
            reason,
        };
        let mut owned: Vec<_> = states
            .iter()
            .map(|(property, value)| ((*property).to_owned(), value.owned()))
            .collect();
        owned.sort_by(|(a, _), (b, _)| a.cmp(b));
        if owned.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(not_kept("it has a state twice".into()));
        }
        let saved = added::placeholder(name, owned).map_err(|e| not_kept(e.to_string()))?;
        Ok(self.defined(saved).unwrap_or(saved))
    }

    /// Whether the vanilla blocks are all here, first and under their own
    /// numbers. Blocks of packs come after them and move none.
    pub fn has_vanilla(&self) -> bool {
        use unastar_data::blocks::ALL_BLOCKS;
        let last = ALL_BLOCKS.len() - 1;
        let entry = self.entries.get(last);
        entry.is_some_and(|entry| entry.id == ALL_BLOCKS[last].id)
    }

    /// The entry of the block `name`, for as long as the process runs.
    pub fn lasting_entry(&self, name: &str) -> Option<&'static BlockEntry> {
        let state = self.default_state_id_by_name(name)?;
        Self::vanilla().get_by_runtime_id(state)
    }

    /// Get block entry by runtime ID (state ID). O(1).
    ///
    /// Every registry answers for the states added beside the vanilla ones
    /// ([`unastar_data::added`]), which have one meaning in the whole process.
    /// Only the names and network numbers are this registry's own.
    #[inline]
    pub fn get_by_runtime_id(&self, runtime_id: u32) -> Option<&BlockEntry> {
        match self.runtime_id_map.get(runtime_id as usize) {
            Some(&entry_index) if entry_index != MISSING_INDEX => self.entries.get(entry_index),
            _ => added_entry(runtime_id),
        }
    }

    /// Water/lava state facts; unknown or non-liquid states return `None`.
    #[inline]
    pub fn liquid_state(&self, runtime_id: u32) -> Option<LiquidState> {
        self.liquid_states
            .get(runtime_id as usize)
            .copied()
            .flatten()
    }

    /// Hashed network id of a canonical runtime state.
    #[inline]
    pub fn network_hash(&self, runtime_id: u32) -> Option<u32> {
        if let Some(added) = added::of(runtime_id) {
            return Some(added.network_hash(runtime_id));
        }
        self.get_by_runtime_id(runtime_id)?;
        self.network_hashes.get(runtime_id as usize).copied()
    }

    /// Get entry by registry ID (the first canonical state ID). O(1).
    #[inline]
    pub fn get(&self, id: u32) -> Option<&BlockEntry> {
        self.id_map
            .get(&id)
            .and_then(|index| self.entries.get(*index))
    }

    /// Get entry by string ID. O(1).
    pub fn get_by_name(&self, name: &str) -> Option<&BlockEntry> {
        self.name_map
            .get(name)
            .and_then(|index| self.entries.get(*index))
    }

    /// The entry of `block`, for systems that resolve the blocks they need
    /// once, when they load.
    pub fn require(&self, block: BlockId) -> Result<&BlockEntry, MissingBlock> {
        self.get(block.0).ok_or(MissingBlock::Block(block))
    }

    /// The default state of `block` with `property` set to `value`, resolved
    /// when a system loads.
    pub fn require_state(
        &self,
        block: BlockId,
        property: &'static str,
        value: StateValue,
    ) -> Result<u32, MissingBlock> {
        let entry = self.require(block)?;
        entry
            .with_state_value(entry.default_state_id, property, value)
            .ok_or_else(|| MissingBlock::State {
                block,
                property,
                value: format!("{value:?}"),
            })
    }

    /// The block type of canonical state `runtime_id`.
    #[inline]
    pub fn block_id(&self, runtime_id: u32) -> Option<BlockId> {
        self.get_by_runtime_id(runtime_id).map(BlockEntry::block_id)
    }

    /// Whether canonical state `runtime_id` is a state of `block`.
    #[inline]
    pub fn is(&self, runtime_id: u32, block: BlockId) -> bool {
        self.block_id(runtime_id) == Some(block)
    }

    /// Get a block's default runtime state ID by string ID.
    pub fn default_state_id_by_name(&self, name: &str) -> Option<u32> {
        self.get_by_name(name).map(|block| block.default_state_id)
    }

    /// Canonical runtime state of block `name` whose state properties are
    /// exactly `states`: every property of the block once, each with its value
    /// and its NBT type, as saved worlds store them (`{name, states}`).
    ///
    /// No property may be missing, extra, repeated or of another type; this
    /// never substitutes a default state.
    pub fn state_by_properties(
        &self,
        name: &str,
        states: &[(&str, SavedStateValue<'_>)],
    ) -> Result<u32, UnknownBlockState> {
        let block = self
            .get_by_name(name)
            .ok_or_else(|| UnknownBlockState::Block(name.to_owned()))?;
        let data = block.data;
        let unknown = || UnknownBlockState::State {
            name: name.to_owned(),
            states: describe_states(states),
        };
        let width = data.properties.len();
        if states.len() != width {
            return Err(unknown());
        }
        let mut columns: Vec<Option<u8>> = vec![None; width];
        for &(key, value) in states {
            let column = data
                .properties
                .iter()
                .position(|property| property.name == key)
                .ok_or_else(unknown)?;
            let index = data.properties[column]
                .values
                .iter()
                .position(|&candidate| value.is(candidate))
                .ok_or_else(unknown)?;
            let slot = &mut columns[column];
            if slot.is_some() {
                return Err(unknown());
            }
            *slot = Some(u8::try_from(index).map_err(|_| unknown())?);
        }
        // Equal lengths and no repeats: every column is set.
        let wanted: Vec<u8> = columns.into_iter().map(Option::unwrap).collect();
        (data.min_state_id..=data.max_state_id)
            .find(|&state| {
                let start = (state - data.min_state_id) as usize * width;
                data.state_values.get(start..start + width) == Some(wanted.as_slice())
            })
            .ok_or_else(unknown)
    }

    /// Iterate over all entries.
    pub fn iter(&self) -> impl Iterator<Item = &BlockEntry> {
        self.entries.iter()
    }

    /// Number of registered entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Check if empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// `StartGame` block definitions: every vanilla data-driven block (behavior
    /// pack `blocks/`, e.g. concrete and wool slabs/stairs), as BDS sends them,
    /// then those of packs.
    ///
    /// With sequential network ids the client numbers its built-in blocks plus
    /// the blocks defined here, sorted by name hash. Runtime ids here are the
    /// full canonical palette, which includes the data-driven blocks, so leaving
    /// any out shifts every later client id and the client renders wrong blocks.
    pub fn to_block_properties(&self) -> Vec<jolyne::valentine::ServerBlockProperty> {
        self.entries
            .iter()
            .filter_map(|entry| {
                let definition = entry.data.server_definition?;
                Some(jolyne::valentine::ServerBlockProperty {
                    block_name: entry.string_id.as_str().into(),
                    block_definition: valentine::bedrock::codec::Nbt(bytes::Bytes::from_static(
                        definition,
                    )),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The palette's order is that of the names' hashes, and a pack's block takes its
    /// place there: every number names one state, and vanilla's keep their order.
    #[test]
    fn a_packs_block_takes_its_place_in_the_palette() {
        let vanilla = BlockRegistry::vanilla();
        let hashes: Vec<u64> = vanilla.iter().map(|b| name_hash(&b.string_id)).collect();
        assert_eq!(hashes.len(), 1477);
        assert!(hashes.is_sorted());
        let plain = BlockNetworkIds::Sequential;
        assert_eq!(plain.with_blocks_of(vanilla), plain);

        let new = |name: &str, count: i32| unastar_data::added::NewBlock {
            identifier: name.into(),
            tags: Vec::new(),
            properties: vec![(
                "test:n".into(),
                (0..count)
                    .map(unastar_data::added::OwnedValue::Int)
                    .collect(),
            )],
            states: vec![Default::default(); count as usize],
            hardness: 1.0,
            resistance: 1.0,
            friction: 0.6,
            definition: Vec::new(),
            placement: Default::default(),
            item_seconds: Vec::new(),
        };
        let mut registry = vanilla.clone();
        for block in [new("test:numbered", 3), new("test:numbered_too", 2)] {
            registry.add_block(added::add(block).unwrap()).unwrap();
        }
        let hashed = BlockNetworkIds::Hashed;
        assert_eq!(hashed.with_blocks_of(&registry), hashed);
        let mixed = plain.with_blocks_of(&registry);
        assert!(!mixed.is_hashed());
        let mut last = None;
        for number in 0..added::FIRST_STATE + 5 {
            let state = mixed.from_wire(number).unwrap();
            assert_eq!(mixed.to_wire(state), number);
            if state < added::FIRST_STATE {
                assert!(last.is_none_or(|last| last < state));
                last = Some(state);
            }
        }
        assert_eq!(mixed.from_wire(added::FIRST_STATE + 5), None);
        let own = registry.get_by_name("test:numbered").unwrap();
        let place = mixed.to_wire(own.min_state_id);
        assert_eq!(mixed.to_wire(own.max_state_id), place + 2);
        let hash = name_hash("test:numbered");
        let before = mixed.from_wire(place - 1).unwrap();
        let before = &registry.get_by_runtime_id(before).unwrap().string_id;
        assert!(name_hash(before) < hash);
        // One that is only kept is shown as what vanilla has for it.
        let kept = added::placeholder("test:gone", Vec::new()).unwrap();
        assert_eq!(mixed.to_wire(kept), mixed.to_wire(BlockId::UNKNOWN.0));
    }

    /// Ordinal 0 is a real block state, so a hashed client must receive the
    /// block item's hash (as BDS 1.26.51's CraftingData does), while a
    /// block-less item keeps 0 in both numberings.
    #[test]
    fn ordinal_zero_block_item_is_hashed_but_plain_items_stay_zero() {
        let block = BlockRegistry::vanilla().get_by_runtime_id(0).unwrap();
        let items = &*crate::item::test_support::VANILLA;
        let item = items.get_by_name(&block.name).unwrap().network_id();
        let stick = items.get_by_name("minecraft:stick").unwrap().network_id();
        assert_eq!(block.name, "minecraft:cyan_terracotta");
        assert_eq!(
            BlockNetworkIds::Hashed.item_block_to_wire(item, 0),
            973_836_165
        );
        assert_eq!(BlockNetworkIds::Hashed.item_block_to_wire(stick, 0), 0);
        assert_eq!(BlockNetworkIds::Sequential.item_block_to_wire(item, 0), 0);
        assert_eq!(
            BlockNetworkIds::Hashed.item_block_from_wire(973_836_165),
            Some(0)
        );
    }

    /// The client's sequential palette is its built-in blocks plus the blocks
    /// `StartGame` defines. That union must be exactly the canonical palette
    /// behind unastar's runtime ids, or every block after a gap is misnumbered.
    #[test]
    fn start_game_defines_every_vanilla_data_driven_block() {
        let defined: std::collections::BTreeSet<String> = BlockRegistry::vanilla()
            .to_block_properties()
            .iter()
            .map(|property| property.block_name.to_string())
            .collect();
        let pack_dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/vanilla_bp/behavior_pack/blocks"
        );
        let mut data_driven = std::collections::BTreeSet::new();
        for entry in std::fs::read_dir(pack_dir).expect("vanilla behavior pack blocks") {
            let path = entry.unwrap().path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                let definition: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                let name = definition["minecraft:block"]["description"]["identifier"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{} has no block identifier", path.display()));
                data_driven.insert(name.to_owned());
            }
        }
        assert_eq!(data_driven.len(), 98);
        assert_eq!(defined, data_driven);
    }

    #[test]
    fn vanilla_registry_preserves_block_properties() {
        let mut registry = BlockRegistry::new();
        registry.load_vanilla();
        assert_eq!(registry.len(), unastar_data::blocks::ALL_BLOCKS.len());

        let stone = registry
            .get_by_name("minecraft:stone")
            .expect("stone should be registered");
        assert_eq!(
            stone.default_state_id,
            unastar_data::blocks::get("minecraft:stone")
                .expect("generated stone data exists")
                .default_state_id
        );
        assert_eq!(stone.hardness, 1.5);
        assert_eq!(stone.resistance, 6.0);
        assert!(!stone.is_transparent);
        assert_eq!(stone.filter_light, 15);
    }

    #[test]
    fn state_id_count_uses_canonical_range() {
        let mut registry = BlockRegistry::new();
        registry.load_vanilla();

        let fence_gate = registry
            .get_by_name("minecraft:fence_gate")
            .expect("fence gate should be registered");
        assert_eq!(fence_gate.state_id_count, 16);
        assert_eq!(
            registry
                .get_by_runtime_id(fence_gate.max_state_id)
                .expect("runtime ID should map to fence gate")
                .string_id,
            "minecraft:fence_gate"
        );
    }

    #[test]
    fn registry_ids_match_first_canonical_state() {
        let registry = BlockRegistry::vanilla();
        let stone = registry.get(3317).expect("native stone registry ID");
        assert_eq!(stone.string_id, "minecraft:stone");
        let grass = registry.get_by_name("minecraft:grass_block").unwrap();
        assert_eq!(grass.id, grass.min_state_id);
        assert_eq!(
            registry
                .get_by_runtime_id(grass.default_state_id)
                .unwrap()
                .string_id,
            grass.string_id
        );
    }

    /// Every canonical state resolves from its own name and typed properties,
    /// in any property order; a near miss names the block and the states.
    #[test]
    fn every_state_resolves_from_its_name_and_properties() {
        let registry = BlockRegistry::vanilla();
        let mut checked = 0;
        for block in registry.iter() {
            for id in block.min_state_id..=block.max_state_id {
                let states: Vec<(&str, SavedStateValue<'_>)> = block
                    .data
                    .properties
                    .iter()
                    .rev()
                    .map(|property| {
                        let value = match block.state_value(id, property.name).unwrap() {
                            StateValue::Byte(byte) => SavedStateValue::Byte(byte),
                            StateValue::Int(int) => SavedStateValue::Int(int),
                            StateValue::Str(text) => SavedStateValue::Str(text),
                        };
                        (property.name, value)
                    })
                    .collect();
                assert_eq!(
                    registry.state_by_properties(&block.string_id, &states),
                    Ok(id)
                );
                checked += 1;
            }
        }
        assert_eq!(checked, 22_091);
        assert_eq!(
            registry.state_by_properties(
                "minecraft:oak_log",
                &[("pillar_axis", SavedStateValue::Int(0))]
            ),
            Err(UnknownBlockState::State {
                name: "minecraft:oak_log".to_owned(),
                states: "{pillar_axis=0}".to_owned(),
            })
        );
        assert_eq!(
            registry.state_by_properties("minecraft:stone", &[]),
            Ok(registry
                .default_state_id_by_name("minecraft:stone")
                .unwrap())
        );
        assert_eq!(
            registry.state_by_properties("stone", &[]),
            Err(UnknownBlockState::Block("stone".to_owned()))
        );
    }

    #[test]
    fn shared_vanilla_registry_resolves_default_state_ids() {
        let registry = BlockRegistry::vanilla();

        assert_eq!(
            registry.default_state_id_by_name("minecraft:stone"),
            registry
                .get_by_name("minecraft:stone")
                .map(|block| block.default_state_id)
        );
        assert!(
            registry
                .default_state_id_by_name("minecraft:not_a_real_block")
                .is_none()
        );
    }
}
