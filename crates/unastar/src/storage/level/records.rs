//! The world database's level-data records, as BDS 1.26.51 writes them
//! (measured with `tools/bds-sweep/level_data.py`). Each is one rooted
//! little-endian NBT compound with an empty name:
//!
//! | Key | Holds |
//! |---|---|
//! | `scoreboard` | `Objectives` (creation order; each with `Scores` in the order they were first set), `Entries` (one per holder with a score: `IdentityType` 1 player `PlayerId`, 2 actor `EntityID`, 3 fake `FakePlayerName`, and its `ScoreboardId`), `DisplayObjectives` (slot `Name`, `ObjectiveName`, `SortOrder` 0 ascending / 1 descending), `LastUniqueID` (the last scoreboard id handed out) and an empty `Criteria` list |
//! | `mobevents` | `events_enabled` and one byte per mob event id |
//! | `tickingarea_<uuid>` | one area: `Dimension`, `IsCircle`, `MinX`/`MinZ`/`MaxX`/`MaxZ` (block coordinates of the first and last chunk), `Name`, `Preload` (written only when set) |
//! | `structuretemplate_<name>` | a structure saved in `disk` mode: `format_version` 2, `size`, `structure` (`block_indices`, `entities`, `palette.default`), `structure_world_origin` |
//! | `portals` | `data.PortalRecords`, one per lit nether portal in the order they were lit: `DimId`, `Span` (its width), `TpX`/`TpY`/`TpZ` (its lowest cell on the west or north side), `Xa` or `Za` 1 for its axis |
//! | `WorldClocks` | `clocks`: `Name`, `Time` (the clock as an int), `IsPaused` |
//! | `schedulerWT` | the wandering trader: `daysSinceLastWTSpawn` (Int), `isSpawningWT` (Byte), `nextWTSpawnCheckTick` (Long) and, once one came, `existingWT` (Long), its unique id |
//! | `VILLAGE_<dimension>_<id>_<part>` | a village, in four parts (`entity::mob::village::saved`) |
//! | `TheEnd` | `data`: `DragonFight` ([`StoredEnd`]) and `LimboEntities` |
//!
//! `unastar_raids` (`entity::mob::raid::record`), `unastar_schedule`
//! (`command::exec::function::saved`), `unastar_lodestones`
//! (`server::game::lodestone`) and `unastar_generators` (`world::made_by`) are ours.
//!
//! Decoders accept exactly the fields BDS writes and fail on anything else:
//! a record unastar does not understand is left alone, never rewritten.

use super::nbt::{self, Compound, CompoundExt, FieldError, NbtError, Tag};

pub const SCOREBOARD_KEY: &[u8] = b"scoreboard";
pub const MOB_EVENTS_KEY: &[u8] = b"mobevents";
pub const WORLD_CLOCKS_KEY: &[u8] = b"WorldClocks";
pub const THE_END_KEY: &[u8] = b"TheEnd";
pub const PORTALS_KEY: &[u8] = b"portals";
/// Ours, not one of BDS: `entity::mob::raid::record`.
pub const RAIDS_KEY: &[u8] = b"unastar_raids";
pub const RAIDS_NETHER_KEY: &[u8] = b"unastar_raids_nether";
pub const RAIDS_END_KEY: &[u8] = b"unastar_raids_the_end";
/// Ours: the scheduled functions (`command::exec::function::saved`).
pub const SCHEDULE_KEY: &[u8] = b"unastar_schedule";
/// Ours: where the numbered lodestones are (`server::game::lodestone`).
pub const LODESTONES_KEY: &[u8] = b"unastar_lodestones";
/// Ours: which generator makes each dimension (`world::made_by`).
pub const GENERATORS_KEY: &[u8] = b"unastar_generators";
/// In all 68 worlds recorded of BDS 1.26.51, one of a server that was killed among
/// them, and never written here: it says that BDS saved the world.
pub const BDS_KEY: &[u8] = b"AutonomousEntities";
pub const TICKING_AREA_PREFIX: &[u8] = b"tickingarea_";
pub const STRUCTURE_PREFIX: &[u8] = b"structuretemplate_";

/// When the next wandering trader may come: `entity::spawning::wanderer`.
pub const TRADER_KEY: &[u8] = b"schedulerWT";
/// Of the villages: `entity::mob::village::saved`.
pub const VILLAGE_PREFIX: &[u8] = b"VILLAGE_";

/// Keys of the single records unastar reads and writes.
pub const SINGLE_KEYS: [&[u8]; 12] = [
    TRADER_KEY,
    SCOREBOARD_KEY,
    MOB_EVENTS_KEY,
    WORLD_CLOCKS_KEY,
    THE_END_KEY,
    PORTALS_KEY,
    RAIDS_KEY,
    RAIDS_NETHER_KEY,
    RAIDS_END_KEY,
    SCHEDULE_KEY,
    LODESTONES_KEY,
    GENERATORS_KEY,
];
/// Key prefixes of the record families unastar reads and writes.
pub const PREFIXES: [&[u8]; 3] = [TICKING_AREA_PREFIX, STRUCTURE_PREFIX, VILLAGE_PREFIX];

/// Whether `key` is one of the level-data records unastar keeps.
pub fn is_level_record(key: &[u8]) -> bool {
    SINGLE_KEYS.contains(&key) || PREFIXES.iter().any(|prefix| key.starts_with(prefix))
}

/// Why a record cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RecordError {
    #[error(transparent)]
    Nbt(#[from] NbtError),
    #[error(transparent)]
    Field(#[from] FieldError),
    #[error("{0}")]
    Invalid(String),
}

fn invalid(text: impl Into<String>) -> RecordError {
    RecordError::Invalid(text.into())
}

/// Fails unless `compound` has only the named fields.
fn only(compound: &Compound, fields: &[&str]) -> Result<(), RecordError> {
    match compound.keys().find(|key| !fields.contains(&key.as_str())) {
        Some(key) => Err(invalid(format!("unexpected field {key:?}"))),
        None => Ok(()),
    }
}

fn compounds<'a>(items: &'a [Tag], what: &str) -> Result<Vec<&'a Compound>, RecordError> {
    items
        .iter()
        .map(|item| {
            item.as_compound()
                .ok_or_else(|| invalid(format!("{what} entry is not a compound")))
        })
        .collect()
}

fn fields(pairs: Vec<(&str, Tag)>) -> Compound {
    pairs
        .into_iter()
        .map(|(name, tag)| (name.to_owned(), tag))
        .collect()
}

// --- scoreboard ---------------------------------------------------------------

/// Who a scoreboard entry belongs to (`IdentityType`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StoredIdentity {
    /// 1: a player, by the player's actor unique id.
    Player(i64),
    /// 2: another actor, by its actor unique id.
    Entity(i64),
    /// 3: a name with no actor behind it.
    Fake(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredObjective {
    pub name: String,
    pub display_name: String,
    pub criteria: String,
    /// `(ScoreboardId, Score)` in stored order.
    pub scores: Vec<(i64, i32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredDisplay {
    /// `list`, `sidebar` or `belowname`.
    pub slot: String,
    pub objective: String,
    /// 0 ascending, 1 descending.
    pub sort_order: i8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StoredScoreboard {
    pub objectives: Vec<StoredObjective>,
    /// `(ScoreboardId, identity)`; BDS writes the holders that have a score.
    pub entries: Vec<(i64, StoredIdentity)>,
    pub displays: Vec<StoredDisplay>,
    pub last_unique_id: i64,
}

impl StoredScoreboard {
    pub fn decode(bytes: &[u8]) -> Result<Self, RecordError> {
        let root = nbt::read_record(bytes)?;
        only(
            &root,
            &[
                "Criteria",
                "DisplayObjectives",
                "Entries",
                "LastUniqueID",
                "Objectives",
            ],
        )?;
        if !root.list("Criteria")?.is_empty() {
            return Err(invalid("scoreboard Criteria is not empty"));
        }
        let mut board = Self {
            last_unique_id: root.long("LastUniqueID")?,
            ..Self::default()
        };
        for entry in compounds(root.list("Entries")?, "Entries")? {
            let id = entry.long("ScoreboardId")?;
            let identity = match entry.byte("IdentityType")? {
                1 => {
                    only(entry, &["IdentityType", "PlayerId", "ScoreboardId"])?;
                    StoredIdentity::Player(entry.long("PlayerId")?)
                }
                2 => {
                    only(entry, &["EntityID", "IdentityType", "ScoreboardId"])?;
                    StoredIdentity::Entity(entry.long("EntityID")?)
                }
                3 => {
                    only(entry, &["FakePlayerName", "IdentityType", "ScoreboardId"])?;
                    StoredIdentity::Fake(entry.string("FakePlayerName")?.to_owned())
                }
                other => return Err(invalid(format!("unknown IdentityType {other}"))),
            };
            if board.entries.iter().any(|(known, _)| *known == id) {
                return Err(invalid(format!("ScoreboardId {id} is listed twice")));
            }
            board.entries.push((id, identity));
        }
        for objective in compounds(root.list("Objectives")?, "Objectives")? {
            only(objective, &["Criteria", "DisplayName", "Name", "Scores"])?;
            let mut scores = Vec::new();
            for score in compounds(objective.list("Scores")?, "Scores")? {
                only(score, &["Score", "ScoreboardId"])?;
                let id = score.long("ScoreboardId")?;
                if !board.entries.iter().any(|(known, _)| *known == id) {
                    return Err(invalid(format!(
                        "a score names ScoreboardId {id}, no entry"
                    )));
                }
                scores.push((id, score.int("Score")?));
            }
            board.objectives.push(StoredObjective {
                name: objective.string("Name")?.to_owned(),
                display_name: objective.string("DisplayName")?.to_owned(),
                criteria: objective.string("Criteria")?.to_owned(),
                scores,
            });
        }
        for display in compounds(root.list("DisplayObjectives")?, "DisplayObjectives")? {
            only(display, &["Name", "ObjectiveName", "SortOrder"])?;
            board.displays.push(StoredDisplay {
                slot: display.string("Name")?.to_owned(),
                objective: display.string("ObjectiveName")?.to_owned(),
                sort_order: display.byte("SortOrder")?,
            });
        }
        Ok(board)
    }

    pub fn encode(&self) -> Vec<u8> {
        let entries = self
            .entries
            .iter()
            .map(|(id, identity)| {
                let mut entry = match identity {
                    StoredIdentity::Player(player) => fields(vec![
                        ("IdentityType", Tag::Byte(1)),
                        ("PlayerId", Tag::Long(*player)),
                    ]),
                    StoredIdentity::Entity(actor) => fields(vec![
                        ("IdentityType", Tag::Byte(2)),
                        ("EntityID", Tag::Long(*actor)),
                    ]),
                    StoredIdentity::Fake(name) => fields(vec![
                        ("IdentityType", Tag::Byte(3)),
                        ("FakePlayerName", Tag::String(name.clone())),
                    ]),
                };
                entry.insert("ScoreboardId".into(), Tag::Long(*id));
                Tag::Compound(entry)
            })
            .collect();
        let objectives = self
            .objectives
            .iter()
            .map(|objective| {
                Tag::Compound(fields(vec![
                    ("Criteria", Tag::String(objective.criteria.clone())),
                    ("DisplayName", Tag::String(objective.display_name.clone())),
                    ("Name", Tag::String(objective.name.clone())),
                    (
                        "Scores",
                        Tag::list(
                            objective
                                .scores
                                .iter()
                                .map(|(id, score)| {
                                    Tag::Compound(fields(vec![
                                        ("Score", Tag::Int(*score)),
                                        ("ScoreboardId", Tag::Long(*id)),
                                    ]))
                                })
                                .collect(),
                        ),
                    ),
                ]))
            })
            .collect();
        let displays = self
            .displays
            .iter()
            .map(|display| {
                Tag::Compound(fields(vec![
                    ("Name", Tag::String(display.slot.clone())),
                    ("ObjectiveName", Tag::String(display.objective.clone())),
                    ("SortOrder", Tag::Byte(display.sort_order)),
                ]))
            })
            .collect();
        nbt::write_record(&fields(vec![
            ("Criteria", Tag::list(Vec::new())),
            ("DisplayObjectives", Tag::list(displays)),
            ("Entries", Tag::list(entries)),
            ("LastUniqueID", Tag::Long(self.last_unique_id)),
            ("Objectives", Tag::list(objectives)),
        ]))
    }
}

// --- mob events ---------------------------------------------------------------

/// The `mobevents` switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredMobEvents {
    pub events_enabled: bool,
    pub ender_dragon: bool,
    pub pillager_patrols: bool,
    pub wandering_trader: bool,
}

const MOB_EVENT_FIELDS: [&str; 4] = [
    "events_enabled",
    "minecraft:ender_dragon_event",
    "minecraft:pillager_patrols_event",
    "minecraft:wandering_trader_event",
];

impl StoredMobEvents {
    pub fn decode(bytes: &[u8]) -> Result<Self, RecordError> {
        let root = nbt::read_record(bytes)?;
        only(&root, &MOB_EVENT_FIELDS)?;
        let switch = |name: &str| -> Result<bool, RecordError> {
            match root.byte(name)? {
                0 => Ok(false),
                1 => Ok(true),
                other => Err(invalid(format!("{name} is {other}, not 0 or 1"))),
            }
        };
        Ok(Self {
            events_enabled: switch(MOB_EVENT_FIELDS[0])?,
            ender_dragon: switch(MOB_EVENT_FIELDS[1])?,
            pillager_patrols: switch(MOB_EVENT_FIELDS[2])?,
            wandering_trader: switch(MOB_EVENT_FIELDS[3])?,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let values = [
            self.events_enabled,
            self.ender_dragon,
            self.pillager_patrols,
            self.wandering_trader,
        ];
        nbt::write_record(
            &MOB_EVENT_FIELDS
                .iter()
                .zip(values)
                .map(|(name, on)| ((*name).to_owned(), Tag::Byte(i8::from(on))))
                .collect(),
        )
    }
}

// --- the dragon fight ---------------------------------------------------------

/// The `TheEnd` record: how the ender dragon's fight stands
/// (`crate::entity::dragon::fight`).
#[derive(Debug, Clone, PartialEq)]
pub struct StoredEnd {
    /// `DragonFightVersion`: 0 in a new world, 1 once BDS loaded the record.
    pub version: i8,
    /// `DragonUUID`: the unique id of the last dragon, also after its death.
    pub dragon: i64,
    /// `DragonSpawned`: somebody has been in the End.
    pub spawned: bool,
    /// `DragonKilled`: the exit portal is open.
    pub killed: bool,
    /// `PreviouslyKilled`: the egg and the experience of the first dragon are given.
    pub killed_before: bool,
    /// `IsRespawning`: four crystals are bringing a dragon back.
    pub respawning: bool,
    /// `ExitPortalLocation`; not there before the first arrival.
    pub exit_portal: Option<[i32; 3]>,
    /// `Gateways`: the numbers of the unopened ones, the next one last.
    pub gateways: Vec<i32>,
    /// `LimboEntities`, kept as they were.
    pub limbo: Vec<Tag>,
}

impl Default for StoredEnd {
    fn default() -> Self {
        Self {
            version: 0,
            dragon: Self::NO_DRAGON,
            spawned: false,
            killed: false,
            killed_before: false,
            respawning: false,
            exit_portal: None,
            gateways: Vec::new(),
            limbo: Vec::new(),
        }
    }
}

const END_FIELDS: [&str; 8] = [
    "DragonFightVersion",
    "DragonKilled",
    "DragonSpawned",
    "DragonUUID",
    "ExitPortalLocation",
    "Gateways",
    "IsRespawning",
    "PreviouslyKilled",
];

impl StoredEnd {
    /// `DragonUUID` before the first dragon.
    pub const NO_DRAGON: i64 = -1;
    const VERSIONS: std::ops::RangeInclusive<i8> = 0..=1;
    const GATEWAYS: std::ops::Range<i32> = 0..20;

    pub fn decode(bytes: &[u8]) -> Result<Self, RecordError> {
        let root = nbt::read_record(bytes)?;
        only(&root, &["data"])?;
        let data = root.compound("data")?;
        only(data, &["DragonFight", "LimboEntities"])?;
        let fight = data.compound("DragonFight")?;
        only(fight, &END_FIELDS)?;
        let version = fight.byte("DragonFightVersion")?;
        if !Self::VERSIONS.contains(&version) {
            return Err(invalid(format!("DragonFightVersion is {version}")));
        }
        let flag = |name: &str| -> Result<bool, RecordError> {
            match fight.byte(name)? {
                0 => Ok(false),
                1 => Ok(true),
                other => Err(invalid(format!("{name} is {other}, not 0 or 1"))),
            }
        };
        let ints = |name: &str| -> Result<Vec<i32>, RecordError> {
            let int = |tag: &Tag| match tag {
                Tag::Int(value) => Ok(*value),
                _ => Err(invalid(format!("{name} is not a list of ints"))),
            };
            fight.list(name)?.iter().map(int).collect()
        };
        let exit_portal = if fight.contains_key("ExitPortalLocation") {
            let place: [i32; 3] = ints("ExitPortalLocation")?
                .try_into()
                .map_err(|_| invalid("ExitPortalLocation is not three ints"))?;
            Some(place)
        } else {
            None
        };
        let gateways = ints("Gateways")?;
        for (index, number) in gateways.iter().enumerate() {
            if !Self::GATEWAYS.contains(number) || gateways[..index].contains(number) {
                return Err(invalid(format!(
                    "gateway {number} is none, or listed twice"
                )));
            }
        }
        Ok(Self {
            version,
            dragon: fight.long("DragonUUID")?,
            spawned: flag("DragonSpawned")?,
            killed: flag("DragonKilled")?,
            killed_before: flag("PreviouslyKilled")?,
            respawning: flag("IsRespawning")?,
            exit_portal,
            gateways,
            limbo: data.list("LimboEntities")?.to_vec(),
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let flag = |on: bool| Tag::Byte(i8::from(on));
        let ints = |values: &[i32]| Tag::list(values.iter().copied().map(Tag::Int).collect());
        let mut fight = fields(vec![
            ("DragonFightVersion", Tag::Byte(self.version)),
            ("DragonKilled", flag(self.killed)),
            ("DragonSpawned", flag(self.spawned)),
            ("DragonUUID", Tag::Long(self.dragon)),
            ("Gateways", ints(&self.gateways)),
            ("IsRespawning", flag(self.respawning)),
            ("PreviouslyKilled", flag(self.killed_before)),
        ]);
        if let Some(place) = &self.exit_portal {
            fight.insert("ExitPortalLocation".into(), ints(place));
        }
        let data = fields(vec![
            ("DragonFight", Tag::Compound(fight)),
            ("LimboEntities", Tag::list(self.limbo.clone())),
        ]);
        nbt::write_record(&fields(vec![("data", Tag::Compound(data))]))
    }
}

// --- ticking areas ------------------------------------------------------------

/// One `tickingarea_<uuid>` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredTickingArea {
    pub dimension: i32,
    pub circle: bool,
    /// Block coordinates of the first chunk's corner.
    pub min: (i32, i32),
    /// Block coordinates of the last chunk's corner.
    pub max: (i32, i32),
    pub name: String,
    pub preload: bool,
}

impl StoredTickingArea {
    pub fn key(uuid: &str) -> Vec<u8> {
        [TICKING_AREA_PREFIX, uuid.as_bytes()].concat()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, RecordError> {
        let root = nbt::read_record(bytes)?;
        only(
            &root,
            &[
                "Dimension",
                "IsCircle",
                "MaxX",
                "MaxZ",
                "MinX",
                "MinZ",
                "Name",
                "Preload",
            ],
        )?;
        let flag = |name: &str, value: i8| match value {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(invalid(format!("{name} is {other}, not 0 or 1"))),
        };
        let area = Self {
            dimension: root.int("Dimension")?,
            circle: flag("IsCircle", root.byte("IsCircle")?)?,
            min: (root.int("MinX")?, root.int("MinZ")?),
            max: (root.int("MaxX")?, root.int("MaxZ")?),
            name: root.string("Name")?.to_owned(),
            preload: match root.opt_byte("Preload")? {
                None => false,
                Some(value) => flag("Preload", value)?,
            },
        };
        let chunk_aligned = [area.min.0, area.min.1, area.max.0, area.max.1]
            .iter()
            .all(|v| v.rem_euclid(16) == 0);
        if !chunk_aligned || area.min.0 > area.max.0 || area.min.1 > area.max.1 {
            return Err(invalid(format!(
                "ticking area {:?} bounds {:?} to {:?} are not chunk corners in order",
                area.name, area.min, area.max
            )));
        }
        if area.circle
            && (area.max.0 - area.min.0 != area.max.1 - area.min.1
                || (area.max.0 - area.min.0) % 32 != 0)
        {
            return Err(invalid(format!(
                "circle ticking area {:?} is not square around a chunk",
                area.name
            )));
        }
        Ok(area)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut root = fields(vec![
            ("Dimension", Tag::Int(self.dimension)),
            ("IsCircle", Tag::Byte(i8::from(self.circle))),
            ("MaxX", Tag::Int(self.max.0)),
            ("MaxZ", Tag::Int(self.max.1)),
            ("MinX", Tag::Int(self.min.0)),
            ("MinZ", Tag::Int(self.min.1)),
            ("Name", Tag::String(self.name.clone())),
        ]);
        if self.preload {
            root.insert("Preload".into(), Tag::Byte(1));
        }
        nbt::write_record(&root)
    }
}

// --- structures ---------------------------------------------------------------

/// The block-state `version` BDS 1.26.51 writes in structure palettes.
pub const BLOCK_STATE_VERSION: i32 = 18_168_865;

/// One palette entry: a block name and its states.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredBlockState {
    pub name: String,
    pub states: Compound,
    /// Of a block from before 1.13 that nobody knows: its data value, saved as `val` beside
    /// empty states.
    pub data: Option<i16>,
    pub version: i32,
}

/// One `structuretemplate_<name>` record.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredStructure {
    pub size: [i32; 3],
    /// Where the structure was saved from.
    pub origin: [i32; 3],
    /// Palette indices per layer (z fastest, then y, then x); -1 is no
    /// block. BDS writes one layer.
    pub layers: Vec<Vec<i32>>,
    pub palette: Vec<StoredBlockState>,
    /// Saved actors (unastar saves none).
    pub entities: Vec<Tag>,
    /// Block entity data by block index (unastar saves none).
    pub block_position_data: Compound,
}

fn three_ints(root: &Compound, name: &str) -> Result<[i32; 3], RecordError> {
    let items = root.list(name)?;
    match items {
        [Tag::Int(x), Tag::Int(y), Tag::Int(z)] => Ok([*x, *y, *z]),
        _ => Err(invalid(format!("{name} is not three Ints"))),
    }
}

impl StoredStructure {
    pub fn key(name: &str) -> Vec<u8> {
        [STRUCTURE_PREFIX, name.as_bytes()].concat()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, RecordError> {
        let root = nbt::read_record(bytes)?;
        only(
            &root,
            &[
                "format_version",
                "size",
                "structure",
                "structure_world_origin",
            ],
        )?;
        let version = root.int("format_version")?;
        if !(1..=2).contains(&version) {
            return Err(invalid(format!("structure format_version {version}")));
        }
        let size = three_ints(&root, "size")?;
        if size.iter().any(|axis| *axis <= 0) {
            return Err(invalid(format!("structure size {size:?}")));
        }
        let volume = size.iter().map(|axis| *axis as usize).product::<usize>();
        let structure = root.compound("structure")?;
        only(structure, &["block_indices", "entities", "palette"])?;
        let palette = structure.compound("palette")?;
        only(palette, &["default"])?;
        let default = palette.compound("default")?;
        only(default, &["block_palette", "block_position_data"])?;
        let mut states = Vec::new();
        for entry in compounds(default.list("block_palette")?, "block_palette")? {
            only(entry, &["name", "states", "val", "version"])?;
            let data = match entry.get("val") {
                None => None,
                Some(Tag::Short(data)) => Some(*data),
                Some(_) => return Err(invalid("val is not a Short")),
            };
            states.push(StoredBlockState {
                name: entry.string("name")?.to_owned(),
                states: entry.compound("states")?.clone(),
                data,
                version: entry.int("version")?,
            });
        }
        let mut layers = Vec::new();
        for layer in structure.list("block_indices")? {
            let Tag::IntArray(indices) = layer else {
                return Err(invalid("a block_indices layer is not an Int array"));
            };
            if indices.len() != volume {
                return Err(invalid(format!(
                    "a layer has {} indices for a structure of {volume} blocks",
                    indices.len()
                )));
            }
            if let Some(bad) = indices
                .iter()
                .find(|index| **index < -1 || **index >= states.len() as i32)
            {
                return Err(invalid(format!(
                    "block index {bad} is outside the palette of {}",
                    states.len()
                )));
            }
            layers.push(indices.clone());
        }
        if layers.is_empty() || layers.len() > 2 {
            return Err(invalid(format!("structure has {} layers", layers.len())));
        }
        Ok(Self {
            size,
            origin: three_ints(&root, "structure_world_origin")?,
            layers,
            palette: states,
            entities: structure.list("entities")?.to_vec(),
            block_position_data: default.compound("block_position_data")?.clone(),
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let ints = |values: [i32; 3]| Tag::list(values.iter().copied().map(Tag::Int).collect());
        let palette = self
            .palette
            .iter()
            .map(|state| {
                let mut entry = vec![
                    ("name", Tag::String(state.name.clone())),
                    ("states", Tag::Compound(state.states.clone())),
                    ("version", Tag::Int(state.version)),
                ];
                entry.extend(state.data.map(|data| ("val", Tag::Short(data))));
                Tag::Compound(fields(entry))
            })
            .collect();
        let default = fields(vec![
            ("block_palette", Tag::list(palette)),
            (
                "block_position_data",
                Tag::Compound(self.block_position_data.clone()),
            ),
        ]);
        let structure = fields(vec![
            (
                "block_indices",
                Tag::list(self.layers.iter().cloned().map(Tag::IntArray).collect()),
            ),
            ("entities", Tag::list(self.entities.clone())),
            (
                "palette",
                Tag::Compound(fields(vec![("default", Tag::Compound(default))])),
            ),
        ]);
        nbt::write_record(&fields(vec![
            ("format_version", Tag::Int(2)),
            ("size", ints(self.size)),
            ("structure", Tag::Compound(structure)),
            ("structure_world_origin", ints(self.origin)),
        ]))
    }
}

// --- world clocks -------------------------------------------------------------

/// The overworld clock's name in `WorldClocks`.
pub const OVERWORLD_CLOCK: &str = "minecraft:overworld";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredClock {
    pub name: String,
    pub time: i32,
    pub paused: bool,
}

/// One lit nether portal of the `portals` record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredPortal {
    pub dimension: i32,
    /// Its width.
    pub span: i8,
    pub corner: [i32; 3],
    /// It runs along x, not along z.
    pub along_x: bool,
}

/// The farthest a stored portal may be from the origin along an axis.
const MAX_PORTAL_COORDINATE: u32 = 1 << 30;

/// The `portals` record.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StoredPortals(pub Vec<StoredPortal>);

impl StoredPortals {
    pub fn decode(bytes: &[u8]) -> Result<Self, RecordError> {
        let root = nbt::read_record(bytes)?;
        only(&root, &["data"])?;
        let data = root.compound("data")?;
        only(data, &["PortalRecords"])?;
        let mut portals = Vec::new();
        for portal in compounds(data.list("PortalRecords")?, "PortalRecords")? {
            only(portal, &["DimId", "Span", "TpX", "TpY", "TpZ", "Xa", "Za"])?;
            let dimension = portal.int("DimId")?;
            if !(0..=1).contains(&dimension) {
                return Err(invalid(format!("DimId {dimension} has no nether portals")));
            }
            let span = portal.byte("Span")?;
            if !(2..=21).contains(&span) {
                return Err(invalid(format!("Span {span} is not in 2..=21")));
            }
            let corner = [portal.int("TpX")?, portal.int("TpY")?, portal.int("TpZ")?];
            // Far beyond any world, but distances to it must not overflow.
            if corner
                .iter()
                .any(|at| at.unsigned_abs() > MAX_PORTAL_COORDINATE)
            {
                return Err(invalid(format!("a portal at {corner:?}")));
            }
            portals.push(StoredPortal {
                dimension,
                span,
                corner,
                along_x: match (portal.byte("Xa")?, portal.byte("Za")?) {
                    (1, 0) => true,
                    (0, 1) => false,
                    axes => return Err(invalid(format!("Xa and Za are {axes:?}"))),
                },
            });
        }
        Ok(Self(portals))
    }

    pub fn encode(&self) -> Vec<u8> {
        let portals = self
            .0
            .iter()
            .map(|portal| {
                let [x, y, z] = portal.corner;
                Tag::Compound(fields(vec![
                    ("DimId", Tag::Int(portal.dimension)),
                    ("Span", Tag::Byte(portal.span)),
                    ("TpX", Tag::Int(x)),
                    ("TpY", Tag::Int(y)),
                    ("TpZ", Tag::Int(z)),
                    ("Xa", Tag::Byte(i8::from(portal.along_x))),
                    ("Za", Tag::Byte(i8::from(!portal.along_x))),
                ]))
            })
            .collect();
        let data = fields(vec![("PortalRecords", Tag::list(portals))]);
        nbt::write_record(&fields(vec![("data", Tag::Compound(data))]))
    }
}

/// The `WorldClocks` record.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StoredClocks(pub Vec<StoredClock>);

impl StoredClocks {
    pub fn decode(bytes: &[u8]) -> Result<Self, RecordError> {
        let root = nbt::read_record(bytes)?;
        only(&root, &["clocks"])?;
        let mut clocks = Vec::new();
        for clock in compounds(root.list("clocks")?, "clocks")? {
            only(clock, &["IsPaused", "Name", "Time"])?;
            clocks.push(StoredClock {
                name: clock.string("Name")?.to_owned(),
                time: clock.int("Time")?,
                paused: match clock.byte("IsPaused")? {
                    0 => false,
                    1 => true,
                    other => return Err(invalid(format!("IsPaused is {other}"))),
                },
            });
        }
        Ok(Self(clocks))
    }

    pub fn encode(&self) -> Vec<u8> {
        let clocks = self
            .0
            .iter()
            .map(|clock| {
                Tag::Compound(fields(vec![
                    ("IsPaused", Tag::Byte(i8::from(clock.paused))),
                    ("Name", Tag::String(clock.name.clone())),
                    ("Time", Tag::Int(clock.time)),
                ]))
            })
            .collect();
        nbt::write_record(&fields(vec![("clocks", Tag::list(clocks))]))
    }

    /// The overworld clock's time, if the record has that clock.
    pub fn overworld(&self) -> Option<i32> {
        self.0
            .iter()
            .find(|clock| clock.name == OVERWORLD_CLOCK)
            .map(|clock| clock.time)
    }

    /// Whether the overworld clock stands.
    pub fn paused(&self) -> bool {
        let clock = self.0.iter().find(|clock| clock.name == OVERWORLD_CLOCK);
        clock.is_some_and(|clock| clock.paused)
    }

    /// Sets the overworld clock, adding it if missing.
    pub fn set_overworld(&mut self, time: i32, paused: bool) {
        match self
            .0
            .iter_mut()
            .find(|clock| clock.name == OVERWORLD_CLOCK)
        {
            Some(clock) => (clock.time, clock.paused) = (time, paused),
            None => self.0.push(StoredClock {
                name: OVERWORLD_CLOCK.into(),
                time,
                paused,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_round_trip() {
        let board = StoredScoreboard {
            objectives: vec![StoredObjective {
                name: "obj1".into(),
                display_name: "Objective One".into(),
                criteria: "dummy".into(),
                scores: vec![(2, -7), (1, 5)],
            }],
            entries: vec![
                (1, StoredIdentity::Fake("FakeA".into())),
                (2, StoredIdentity::Player(-8_589_934_590)),
                (3, StoredIdentity::Entity(-8_589_934_591)),
            ],
            displays: vec![StoredDisplay {
                slot: "sidebar".into(),
                objective: "obj1".into(),
                sort_order: 0,
            }],
            last_unique_id: 4,
        };
        assert_eq!(StoredScoreboard::decode(&board.encode()).unwrap(), board);

        let events = StoredMobEvents {
            events_enabled: false,
            ender_dragon: true,
            pillager_patrols: false,
            wandering_trader: true,
        };
        assert_eq!(StoredMobEvents::decode(&events.encode()).unwrap(), events);

        let area = StoredTickingArea {
            dimension: 0,
            circle: true,
            min: (64, 64),
            max: (128, 128),
            name: "circlearea".into(),
            preload: false,
        };
        assert_eq!(StoredTickingArea::decode(&area.encode()).unwrap(), area);

        let mut clocks = StoredClocks::default();
        clocks.set_overworld(4321, true);
        assert_eq!(StoredClocks::decode(&clocks.encode()).unwrap(), clocks);
        assert_eq!((clocks.overworld(), clocks.paused()), (Some(4321), true));
    }

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
            .collect()
    }

    /// The records of a BDS world at five stages of its fight decode to how it stood,
    /// and encode to the same bytes.
    #[test]
    fn the_records_of_bds_ends_round_trip() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../entity/dragon/testdata/bds-1.26.51-end-records.json"
        ))
        .unwrap();
        let stored = |stage: &str| {
            let bytes = hex(fixture[stage].as_str().unwrap());
            let end = StoredEnd::decode(&bytes).unwrap();
            assert_eq!(end.encode(), bytes, "{stage}");
            end
        };
        let before = stored("before");
        assert_eq!(before.gateways.len(), 20);
        let unstarted = StoredEnd {
            gateways: before.gateways.clone(),
            ..StoredEnd::default()
        };
        assert_eq!(before, unstarted);
        let during = stored("during");
        assert_ne!(during.dragon, StoredEnd::NO_DRAGON);
        let begun = StoredEnd {
            version: 1,
            dragon: during.dragon,
            spawned: true,
            exit_portal: Some([0, 66, 0]),
            ..before
        };
        assert_eq!(during, begun);
        assert_eq!(stored("dying"), during, "not dead before the end of it");
        let after = stored("after");
        let won = StoredEnd {
            killed: true,
            killed_before: true,
            gateways: during.gateways[..19].to_vec(),
            ..during
        };
        assert_eq!(after, won);
        let respawning = StoredEnd {
            respawning: true,
            ..after
        };
        assert_eq!(stored("respawn"), respawning);
    }

    #[test]
    fn an_end_nobody_knows_is_refused() {
        let good = StoredEnd {
            gateways: vec![3, 4],
            exit_portal: Some([0, 66, 0]),
            ..StoredEnd::default()
        };
        assert_eq!(StoredEnd::decode(&good.encode()).unwrap(), good);
        let bad = [
            StoredEnd {
                version: 2,
                ..good.clone()
            },
            StoredEnd {
                gateways: vec![20],
                ..good.clone()
            },
            StoredEnd {
                gateways: vec![3, 3],
                ..good.clone()
            },
        ];
        for end in bad {
            assert!(StoredEnd::decode(&end.encode()).is_err(), "{end:?}");
        }
        let mut root = nbt::read_record(&good.encode()).unwrap();
        let Some(Tag::Compound(data)) = root.get_mut("data") else {
            panic!("no data");
        };
        data.insert("Portals".into(), Tag::Byte(1));
        assert!(StoredEnd::decode(&nbt::write_record(&root)).is_err());
    }

    #[test]
    fn a_portal_out_of_every_world_is_refused() {
        for (at, reads) in [(30_000_000, true), (i32::MAX, false), (i32::MIN, false)] {
            let portals = StoredPortals(vec![StoredPortal {
                dimension: 1,
                span: 2,
                corner: [at, 70, 0],
                along_x: true,
            }]);
            let read = StoredPortals::decode(&portals.encode());
            assert_eq!(read.ok(), reads.then_some(portals), "at {at}");
        }
    }

    #[test]
    fn scores_must_name_an_entry() {
        let board = StoredScoreboard {
            objectives: vec![StoredObjective {
                name: "o".into(),
                display_name: "o".into(),
                criteria: "dummy".into(),
                scores: vec![(9, 1)],
            }],
            ..StoredScoreboard::default()
        };
        assert!(StoredScoreboard::decode(&board.encode()).is_err());
    }

    #[test]
    fn ticking_areas_must_cover_whole_chunks() {
        let mut area = StoredTickingArea {
            dimension: 0,
            circle: false,
            min: (0, 0),
            max: (17, 16),
            name: "a".into(),
            preload: true,
        };
        assert!(StoredTickingArea::decode(&area.encode()).is_err());
        area.max = (-16, 16);
        assert!(StoredTickingArea::decode(&area.encode()).is_err());
    }

    #[test]
    fn level_record_keys() {
        assert!(is_level_record(b"scoreboard"));
        assert!(is_level_record(b"TheEnd"));
        assert!(is_level_record(
            b"tickingarea_3152dda7-059c-4842-a31a-c9ce8ef3a036"
        ));
        assert!(is_level_record(b"structuretemplate_mystructure:s1"));
        assert!(is_level_record(b"schedulerWT"));
        assert!(!is_level_record(b"AutonomousEntities"));
        assert!(!is_level_record(b"player_server_e0d44980"));
    }
}
