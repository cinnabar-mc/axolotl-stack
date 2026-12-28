//! Provider traits for world and player persistence.

use async_trait::async_trait;
use serde::{Deserialize, Deserializer};
use std::io;
use unastar_data::block_upgrade;
use uuid::Uuid;

use crate::entity::effects::saved::StoredEffect;
use crate::registry::block::{BlockNetworkIds, BlockRegistry};
use crate::registry::item::item_block_state;
use crate::server::game::client_packets::screens::ScreenOptions;
use crate::world::block_entity::BlockEntity;
use crate::world::{Chunk, ChunkPos, WorldBounds};

/// Result type for storage operations.
pub type StorageResult<T> = Result<T, StorageError>;

/// Storage operation errors.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("IO error: {0}")]
    Io(#[from] io::Error),

    #[error("Database error: {0}")]
    Database(String),

    #[error("Serialization error: {0}")]
    Serialization(String),

    #[error("Deserialization error: {0}")]
    Deserialization(String),

    #[error("Not found")]
    NotFound,
}

/// One saved actor: its unique ID and its Bedrock actor NBT (a rooted,
/// fixed-width little-endian compound, as Bedrock stores actors).
#[derive(Debug, Clone, PartialEq)]
pub struct StoredActor {
    pub unique_id: i64,
    pub nbt: Vec<u8>,
}

/// Data stored for a chunk column.
#[derive(Debug, Clone)]
pub struct ChunkColumn {
    /// The authoritative chunk block data and sparse block-entity metadata.
    pub chunk: Chunk,
    /// Actors whose feet are in this chunk. Saving replaces the chunk's
    /// previous actor list.
    pub actors: Vec<StoredActor>,
    /// Save only: unique IDs of actors this chunk listed earlier that were
    /// killed or despawned. Providers that store actor records apart from the
    /// chunk delete these records. An actor that only left the chunk is never
    /// among them: another chunk's list names the same record.
    pub removed_actors: Vec<i64>,
    /// Save only: storage has the blocks and biomes of `chunk` already. A provider
    /// with records of their own for them need not look at them.
    pub terrain_stored: bool,
}

impl ChunkColumn {
    /// Create a new column with just chunk data (no actors).
    pub fn new(chunk: Chunk) -> Self {
        Self {
            chunk,
            actors: Vec::new(),
            removed_actors: Vec::new(),
            terrain_stored: false,
        }
    }
}

/// Provider for chunk/column persistence.
///
/// Each world should have its own provider instance.
#[async_trait]
pub trait WorldProvider: Send + Sync + 'static {
    /// Load a chunk column from storage.
    ///
    /// Returns `Ok(None)` if the chunk doesn't exist (needs generation).
    async fn load_column(&self, pos: ChunkPos, dim: i32) -> StorageResult<Option<ChunkColumn>>;

    /// What storage has of a chunk whose ground it does not have. Asked for each chunk
    /// that is generated ([`people`]).
    async fn load_groundless(&self, _pos: ChunkPos, _dim: i32) -> StorageResult<Groundless> {
        Ok(Groundless::default())
    }

    /// The places of stored columns of `dim` within `bounds`, `most` of them at
    /// the most, whichever are found first: to see how a world was made. It may
    /// look through the whole storage, so it is for the start of a server only.
    async fn some_columns(
        &self,
        dim: i32,
        bounds: WorldBounds,
        most: usize,
    ) -> StorageResult<Vec<ChunkPos>> {
        let _ = (dim, bounds, most);
        Ok(Vec::new())
    }

    /// Save a chunk column to storage.
    async fn save_column(&self, pos: ChunkPos, dim: i32, col: &ChunkColumn) -> StorageResult<()>;

    /// Flush any pending writes to disk.
    async fn flush(&self) -> StorageResult<()>;

    /// Make every finished [`Self::save_column`] survive the process being
    /// killed: called after each autosave pass, so it must be cheap for a
    /// provider whose writes already do.
    async fn checkpoint(&self) -> StorageResult<()> {
        self.flush().await
    }

    /// Keep the world's files as they are until [`Self::release_files`], so
    /// that they can be copied: called once every write ended, and returns when
    /// nothing in the background changes a file any more, loads included. For
    /// a provider that only ever writes what it is given, that is so already.
    async fn hold_files(&self) -> StorageResult<()> {
        Ok(())
    }

    /// End a [`Self::hold_files`], if there is one.
    async fn release_files(&self) -> StorageResult<()> {
        Ok(())
    }

    /// Close the provider, flushing all data. Ends a [`Self::hold_files`].
    async fn close(&self) -> StorageResult<()>;
}

/// What BDS 1.26.51 saves of a chunk nobody changed, without its ground: that it makes
/// anew. Of its other records the waiting ticks were never seen alone, and those of
/// structures follow the ground (`put_structures` of the LevelDB provider).
#[derive(Debug, Default)]
pub struct Groundless {
    /// The actors it lists, `None` without a list.
    pub actors: Option<Vec<StoredActor>>,
    /// The chests and spawners of its structures, with their loot tables and seeds.
    pub block_entities: Vec<BlockEntity>,
}

/// What a block entity is, by its `id`.
fn kind(entity: &BlockEntity) -> Option<String> {
    let mut fields = entity.bedrock_compound()?.ok()?;
    match fields.0.remove("id") {
        Some(zuri_nbt::NBTTag::String(id)) => Some(id.0),
        _ => None,
    }
}

/// Gives `column`, which was generated because storage does not have it, what storage has
/// of it. The actors are those it has, instead of the ones it would get as a new chunk. A
/// block entity needs its block: this server may have made other ground there. When they
/// cannot be read the chunk cannot be had, or its first save would lose them.
pub(crate) async fn people(
    column: &mut ChunkColumn,
    provider: &dyn WorldProvider,
    dim: i32,
) -> StorageResult<()> {
    let pos = ChunkPos::new(column.chunk.x, column.chunk.z);
    let Groundless {
        actors,
        block_entities,
    } = provider.load_groundless(pos, dim).await?;
    if let Some(actors) = actors {
        column.actors = actors;
        column.chunk.set_populated();
    }
    for entity in block_entities {
        let of_its_kind = |made: &BlockEntity| {
            made.position() == entity.position()
                && kind(made).is_some_and(|id| kind(&entity) == Some(id))
        };
        if column.chunk.block_entities().iter().any(of_its_kind) {
            column.chunk.set_block_entity(entity);
        }
    }
    Ok(())
}

/// Player data for persistence.
///
/// JSON has no NaN or infinity: `serde_json` writes one as `null`. A record
/// never gets one written ([`PlayerData::mend`]), and one that has a `null`
/// reads it as NaN, for `mend` to replace, instead of failing to load.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PlayerData {
    /// Player UUID.
    pub uuid: String,
    /// Last position. Not finite, or missing in the record: none, and the
    /// player joins at the spawn point ([`PlayerData::place`]).
    #[serde(
        default = "nowhere",
        deserialize_with = "numbers",
        skip_serializing_if = "is_nowhere"
    )]
    pub position: [f64; 3],
    /// Last rotation (yaw, pitch).
    #[serde(deserialize_with = "numbers")]
    pub rotation: [f32; 2],
    /// Dimension ID.
    pub dimension: i32,
    /// Game mode (0, 1, 2 or 6; 5: the world's default).
    pub game_mode: u8,
    /// Health.
    #[serde(deserialize_with = "number")]
    pub health: f32,
    /// Hunger.
    pub food: i32,
    /// Experience level.
    pub experience: i32,
    /// Inventory slots in hotbar/main order. Missing on pre-inventory records.
    #[serde(default)]
    pub inventory: Vec<StoredItemStack>,
    #[serde(default)]
    pub armour: [StoredItemStack; 4],
    #[serde(default)]
    pub offhand: StoredItemStack,
    #[serde(default)]
    pub cursor: StoredItemStack,
    #[serde(default)]
    pub held_slot: u8,
    /// Ender chest slots in order. Missing on records saved before ender chests.
    #[serde(default)]
    pub ender_chest: Vec<StoredItemStack>,
    #[serde(default = "default_max_health", deserialize_with = "number")]
    pub max_health: f32,
    #[serde(default = "default_saturation", deserialize_with = "number")]
    pub saturation: f32,
    #[serde(default, deserialize_with = "number")]
    pub exhaustion: f32,
    #[serde(default, deserialize_with = "number")]
    pub experience_progress: f32,
    /// The player's own respawn point (`/spawnpoint`) in the `Position`
    /// convention (eyes above the feet). Missing: the world spawn.
    #[serde(default, deserialize_with = "maybe_numbers")]
    pub spawn_point: Option<[f64; 3]>,
    /// The head of the bed that set `spawn_point`, if a bed did. Missing
    /// on points set by `/spawnpoint` and on records saved before beds.
    #[serde(default)]
    pub spawn_bed: Option<[i32; 3]>,
    /// The respawn anchor that set `spawn_point`, if one did; `spawn_bed` is
    /// missing then. Missing on records saved before anchors.
    #[serde(default)]
    pub spawn_anchor: Option<[i32; 3]>,
    /// The dimension of `spawn_anchor`; 0 without one.
    #[serde(default)]
    pub spawn_dimension: i32,
    /// `/tag` tags, in the order they were added.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Unlocked recipe ids in unlock order, as BDS's player record lists
    /// them (`recipe_unlocking.unlocked_recipes`; its `used_contexts` is not
    /// kept). Missing on records saved before recipes were stored: the
    /// initial recipes.
    #[serde(default)]
    pub unlocked_recipes: Option<Vec<String>>,
    /// The id the player's scores are saved under (BDS's player
    /// `UniqueID`). Missing on records saved before scores were: a new one.
    #[serde(default)]
    pub unique_id: Option<i64>,
    /// Air supply in ticks (below zero while drowning, down to
    /// [`LOWEST_AIR`]). BDS 1.26.51 keeps it across a rejoin; records saved
    /// before it have full air.
    #[serde(default = "default_air")]
    pub air: i16,
    /// Stacks in the UI container besides the cursor, by slot: a crafting grid
    /// or station the player left open. Empty when there are none.
    #[serde(default)]
    pub ui: Vec<StoredItemStack>,
    /// The seed the player's enchanting-table offers are drawn from. Missing
    /// on records saved before enchanting: a new one.
    #[serde(default)]
    pub enchanting_seed: Option<u32>,
    /// Ticks in the world since the player last slept or died (insomnia): the
    /// `TimeSinceRest` (Int) of the player records of BDS 1.26.51. Missing on
    /// records saved before it: a rested player.
    #[serde(default)]
    pub time_since_rest: u32,
    /// How the player left its inventory and furnace screens. Missing on
    /// records saved before it: as a new player has them.
    #[serde(default)]
    pub screens: ScreenOptions,
    /// The player left the End once and saw the credits. Our name; missing on
    /// records saved before it.
    #[serde(default)]
    pub seen_credits: bool,
    /// The effects the player had. Missing on records saved before them: none.
    #[serde(default)]
    pub effects: Vec<StoredEffect>,
    /// What was left of the extra health of its Absorption.
    #[serde(default, deserialize_with = "number")]
    pub absorption: f32,
    /// The keys of the records of BDS the player was given, for good: a world that
    /// comes back from a copy has them once more ([`crate::server::bds_players`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taken_from_bds: Vec<String>,
}

impl Default for PlayerData {
    fn default() -> Self {
        Self {
            uuid: String::new(),
            position: [0.5, 17.0, 0.5],
            rotation: [0.0, 0.0],
            dimension: 0,
            game_mode: 1, // Creative
            health: 20.0,
            food: 20,
            experience: 0,
            inventory: Vec::new(),
            armour: Default::default(),
            offhand: Default::default(),
            cursor: Default::default(),
            held_slot: 0,
            ender_chest: Vec::new(),
            max_health: default_max_health(),
            saturation: default_saturation(),
            exhaustion: 0.0,
            experience_progress: 0.0,
            spawn_point: None,
            spawn_bed: None,
            spawn_anchor: None,
            spawn_dimension: 0,
            tags: Vec::new(),
            unlocked_recipes: None,
            unique_id: None,
            air: default_air(),
            ui: Vec::new(),
            enchanting_seed: None,
            time_since_rest: 0,
            screens: ScreenOptions::default(),
            seen_credits: false,
            effects: Vec::new(),
            absorption: 0.0,
            taken_from_bds: Vec::new(),
        }
    }
}

/// A record's numbers, `null` (what JSON makes of one that is not finite) as
/// NaN.
fn numbers<'de, D, T, const N: usize>(from: D) -> Result<[T; N], D::Error>
where
    D: Deserializer<'de>,
    T: From<f32>,
    [Option<T>; N]: Deserialize<'de>,
{
    let numbers = <[Option<T>; N]>::deserialize(from)?;
    Ok(numbers.map(|number| number.unwrap_or_else(|| f32::NAN.into())))
}

/// [`numbers`], one.
fn number<'de, D: Deserializer<'de>>(from: D) -> Result<f32, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or(f32::NAN))
}

/// [`numbers`], or none at all.
fn maybe_numbers<'de, D: Deserializer<'de>>(from: D) -> Result<Option<[f64; 3]>, D::Error> {
    let numbers = Option::<[Option<f64>; 3]>::deserialize(from)?;
    Ok(numbers.map(|numbers| numbers.map(|number| number.unwrap_or(f64::NAN))))
}

/// The position of a record that has none.
pub(crate) fn nowhere() -> [f64; 3] {
    [f64::NAN; 3]
}

/// Whether `position` is none a player can be put at: the wire and the
/// simulation keep it as `f32`, which a large `f64` is infinite in.
fn is_nowhere(position: &[f64; 3]) -> bool {
    !position.iter().all(|n| (*n as f32).is_finite())
}

fn default_max_health() -> f32 {
    20.0
}
fn default_saturation() -> f32 {
    5.0
}
/// A player's full air supply: the vanilla player's `minecraft:breathable`
/// `total_supply` of 15 s (`player_life::rules::BreathRules` compiles the
/// same value from the definition).
pub fn default_air() -> i16 {
    300
}

/// The lowest air a player can be saved with: one tick above its
/// `suffocate_time` of -1 s, where the drowning hit resets it to 0.
pub const LOWEST_AIR: i16 = -19;

/// Stable persistence representation, independent of ECS inventory internals.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredItemStack {
    pub item_id: String,
    /// The number of its block's state, 0 for none. The game gives the states other
    /// numbers in every version: [`Self::block_hash`] tells which one it is.
    pub runtime_id: i32,
    /// The hash of the name and states of its block, which stays what it is. Missing on
    /// records without a block and on those saved until this server was 1.26.70, whose
    /// numbers are those of 1.26.51.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_hash: Option<u32>,
    pub count: u8,
    pub damage: i16,
    pub nbt: Option<Vec<u8>>,
}

impl From<&crate::item::ItemStack> for StoredItemStack {
    fn from(item: &crate::item::ItemStack) -> Self {
        Self {
            item_id: item.item_id().to_owned(),
            runtime_id: item.runtime_id,
            block_hash: u32::try_from(item.runtime_id)
                .ok()
                .filter(|state| *state != 0)
                .and_then(|state| BlockRegistry::vanilla().network_hash(state)),
            count: item.count,
            damage: item.damage,
            nbt: item.nbt().map(|data| data.to_vec()),
        }
    }
}

impl StoredItemStack {
    /// The number its block's state has now. A state the block no longer has is that of
    /// the item as it is given out.
    fn block_of_today(&self) -> i32 {
        let blocks = BlockRegistry::vanilla();
        let state = match (self.block_hash, u32::try_from(self.runtime_id)) {
            (Some(hash), _) => BlockNetworkIds::Hashed.from_wire(hash),
            (None, Ok(0) | Err(_)) => return 0,
            (None, Ok(number)) => block_upgrade::numbered_in_1_26_51(number),
        };
        state
            .or_else(|| item_block_state(blocks, &self.item_id))
            .and_then(|state| i32::try_from(state).ok())
            .unwrap_or(0)
    }

    /// Resolve against the frozen snapshot before creating any player state.
    /// Consumes the saved user-data buffer without copying its contents.
    ///
    /// What packs change between two joins costs a player nothing: an item
    /// nobody registers keeps its name ([`ItemRegistry::saved_type`]), and a
    /// stack larger than the item now stacks to stays as large.
    ///
    /// [`ItemRegistry::saved_type`]: crate::registry::ItemRegistry::saved_type
    pub fn restore(
        self,
        items: &crate::registry::ItemRegistry,
    ) -> StorageResult<crate::item::ItemStack> {
        if self.count == 0 || self.item_id.is_empty() {
            return Ok(crate::item::ItemStack::empty());
        }
        let invalid = || {
            let reason = format!("saved item {} has invalid stack fields", self.item_id);
            StorageError::Deserialization(reason)
        };
        if self.damage < 0 || self.runtime_id < 0 {
            return Err(invalid());
        }
        let item = items
            .saved_type(&self.item_id, self.count)
            .ok_or_else(invalid)?;
        // An item nobody registers describes no block.
        let runtime_id = if item.is_only_kept() {
            0
        } else {
            items.saved_block_state(&self.item_id, self.block_of_today())
        };
        let mut stack = crate::item::ItemStack::new(item, self.count)
            .with_runtime_id(runtime_id)
            .with_damage(self.damage);
        if let Some(data) = self.nbt {
            stack = stack.with_nbt(data);
        }
        Ok(stack)
    }
}

impl PlayerData {
    /// Where the player was, if the record says.
    pub fn place(&self) -> Option<[f64; 3]> {
        Some(self.position).filter(|position| !is_nowhere(position))
    }

    /// Replaces every number that is not finite by what a new player has, and
    /// names the fields. No position is not replaced: it is not written, and
    /// the player joins at the spawn point. Applied to every record made and
    /// loaded, so one bad number neither gets stored nor keeps a player out.
    pub fn mend(&mut self) -> Vec<&'static str> {
        let mut mended = Vec::new();
        if self.place().is_none() {
            mended.push("position");
        }
        if !self.rotation.iter().all(|n| n.is_finite()) {
            self.rotation = [0.0; 2];
            mended.push("rotation");
        }
        let max_health = Some(self.max_health)
            .filter(|max| max.is_finite())
            .unwrap_or_else(default_max_health);
        for (field, number, new) in [
            ("max_health", &mut self.max_health, max_health),
            ("health", &mut self.health, max_health),
            ("saturation", &mut self.saturation, default_saturation()),
            ("exhaustion", &mut self.exhaustion, 0.0),
            ("experience_progress", &mut self.experience_progress, 0.0),
            ("absorption", &mut self.absorption, 0.0),
        ] {
            if !number.is_finite() {
                *number = new;
                mended.push(field);
            }
        }
        if self.spawn_point.as_ref().is_some_and(is_nowhere) {
            self.spawn_point = None;
            self.spawn_bed = None;
            mended.push("spawn_point");
        }
        mended
    }

    /// Validate structural state; typed item resolution occurs atomically at spawn.
    /// A record without a position is valid ([`PlayerData::place`]).
    pub fn validate(&self, uuid: Uuid) -> StorageResult<()> {
        if self.uuid != uuid.to_string()
            || !self.rotation.iter().all(|n| n.is_finite())
            || !matches!(self.game_mode, 0 | 1 | 2 | 5 | 6)
            || self.inventory.len() > 36
            || self.ender_chest.len() > crate::entity::components::ENDER_CHEST_SIZE
            || self.ui.len() > crate::entity::components::PLAYER_UI_SIZE
            || self.held_slot > 8
            || !self.health.is_finite()
            || !self.max_health.is_finite()
            || self.max_health <= 0.0
            || !(0.0..=self.max_health).contains(&self.health)
            || !(0..=20).contains(&self.food)
            || self.experience < 0
            || !self.saturation.is_finite()
            || !self.exhaustion.is_finite()
            || !(0.0..=1.0).contains(&self.experience_progress)
            || self
                .spawn_point
                .is_some_and(|point| !point.iter().all(|n| n.is_finite()))
            || crate::dimension::Dimension::try_from(self.spawn_dimension).is_err()
            || matches!(self.unique_id, Some(0 | -1))
            || !(LOWEST_AIR..=default_air()).contains(&self.air)
        {
            return Err(StorageError::Deserialization("invalid player state".into()));
        }
        Ok(())
    }
}

/// Provider for player data persistence.
///
/// Shared across all worlds (player data is global).
#[async_trait]
pub trait PlayerProvider: Send + Sync + 'static {
    /// Load player data.
    ///
    /// Returns `Ok(None)` if the player doesn't exist.
    async fn load(&self, uuid: Uuid) -> StorageResult<Option<PlayerData>>;

    /// Save player data.
    async fn save(&self, uuid: Uuid, data: &PlayerData) -> StorageResult<()>;

    /// [`Self::save`] that a power cut does not undo once it returned, where the
    /// store can do that.
    async fn save_to_disk(&self, uuid: Uuid, data: &PlayerData) -> StorageResult<()> {
        self.save(uuid, data).await
    }

    /// Close the provider.
    async fn close(&self) -> StorageResult<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copy at no number once saved its player as `null`, and the player
    /// could not join again.
    #[test]
    fn a_number_that_is_not_finite_is_never_stored() {
        let uuid = Uuid::from_u128(7);
        let bad = PlayerData {
            uuid: uuid.to_string(),
            position: [0.5, f64::NAN, 0.5],
            rotation: [f32::NAN, 10.0],
            health: f32::INFINITY,
            max_health: f32::NAN,
            saturation: f32::NAN,
            exhaustion: f32::NEG_INFINITY,
            experience_progress: f32::NAN,
            spawn_point: Some([f64::NAN, 70.0, 0.0]),
            spawn_bed: Some([0, 70, 0]),
            ..PlayerData::default()
        };
        // As a server that did not mend it stored it, and loaded again.
        let stored = serde_json::to_string(&bad).unwrap();
        assert!(stored.contains("null"), "{stored}");
        let mut loaded: PlayerData = serde_json::from_str(&stored).unwrap();
        let fields = [
            "position",
            "rotation",
            "max_health",
            "health",
            "saturation",
            "exhaustion",
            "experience_progress",
            "spawn_point",
        ];
        assert_eq!(loaded.mend(), fields);
        loaded.validate(uuid).unwrap();
        assert_eq!(loaded.place(), None);
        assert_eq!((loaded.health, loaded.max_health), (20.0, 20.0));
        assert_eq!((loaded.spawn_point, loaded.spawn_bed), (None, None));

        // Mended, the record has no number to lose, and no position.
        let mut made = bad;
        assert_eq!(made.mend(), fields);
        let stored: serde_json::Value = serde_json::to_value(&made).unwrap();
        for field in fields {
            assert!(
                !stored[field].is_array() || !stored[field].to_string().contains("null"),
                "{field}: {stored}"
            );
        }
        assert!(stored.get("position").is_none(), "{stored}");
        let again: PlayerData = serde_json::from_value(stored).unwrap();
        assert_eq!(again.place(), None);
        again.validate(uuid).unwrap();
    }

    /// Records with a null where a position's number was load without one; a
    /// whole record stays as it is.
    #[test]
    fn a_record_with_no_number_for_a_position_loads_without_one() {
        let uuid = Uuid::from_u128(7);
        let record = |position: &str| {
            let record = format!(
                r#"{{"uuid":"{uuid}","position":{position},"rotation":[0.0,0.0],"dimension":0,"game_mode":0,"health":20.0,"food":20,"experience":0}}"#
            );
            serde_json::from_str::<PlayerData>(&record)
        };
        for position in ["[null,null,null]", "[0.5,null,0.5]", "[0.5,1e300,0.5]"] {
            let mut data = record(position).unwrap();
            assert_eq!(data.mend(), ["position"]);
            assert_eq!(data.place(), None);
            data.validate(uuid).unwrap();
        }
        let mut whole = record("[0.5,17.0,0.5]").unwrap();
        assert!(whole.mend().is_empty());
        assert_eq!(whole.place(), Some([0.5, 17.0, 0.5]));
        // Still an error: not numbers at all.
        assert!(record(r#"["a","b","c"]"#).is_err());
        assert!(record("[0.5,17.0]").is_err());
    }

    #[test]
    fn air_outside_the_supply_is_invalid() {
        let uuid = Uuid::from_u128(7);
        let record = |air| PlayerData {
            uuid: uuid.to_string(),
            air,
            ..PlayerData::default()
        };
        for air in [LOWEST_AIR, 0, default_air()] {
            assert!(record(air).validate(uuid).is_ok(), "{air}");
        }
        for air in [LOWEST_AIR - 1, default_air() + 1] {
            assert!(record(air).validate(uuid).is_err(), "{air}");
        }
        // Records saved before the air supply have full air.
        let old: PlayerData = serde_json::from_str(&format!(
            r#"{{"uuid":"{uuid}","position":[0.5,17.0,0.5],"rotation":[0.0,0.0],"dimension":0,"game_mode":0,"health":20.0,"food":20,"experience":0}}"#
        ))
        .unwrap();
        assert_eq!(old.air, default_air());
    }
}
