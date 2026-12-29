//! The world's level data in the ECS: what `level.dat` and the world
//! database's level records hold (`crate::storage::level`, BDS 1.26.51's
//! layout), applied when the server starts and captured by every autosave
//! pass (`crate::server::autosave`) and when it stops.
//!
//! | Saved | ECS state | When the world loads |
//! |---|---|---|
//! | `Time` | [`WorldTime`] | restored |
//! | `currentTick` | [`TickCounter`] (`/time query gametime`, StartGame's level time) | restored |
//! | game rules (lower-case names; `locatorbar` is not saved) | [`GameRules`] | restored |
//! | `Difficulty` | [`Difficulty`] | written, not restored: BDS takes the difficulty from `server.properties` at every start (measured), unastar from its config |
//! | `commandsEnabled` | [`cheats_allowed`](crate::server::house_rules::cheats_allowed) | written, not restored: `server.allow_cheats` in config decides at every start |
//! | `SpawnX/Y/Z` (`SpawnY` 32767: never set) | [`LevelSpawn`], `WorldSpawn` | restored when set |
//! | `rainLevel`, `lightningLevel`, `rainTime`, `lightningTime` | [`Weather`], [`WeatherLevels`] | restored |
//! | `worldStartCount` | — | counted down at every start, as BDS does |
//! | `scoreboard` | [`Scoreboard`] | restored |
//! | `mobevents` | [`MobEvents`] | restored |
//! | `tickingarea_<uuid>` | [`TickingAreas`] | restored, in key order |
//! | `unastar_raids` (ours) | [`Raids`](crate::entity::mob::raid::Raids) | restored; each waits until its village is loaded |
//! | `VILLAGE_<dimension>_<id>_<part>` | [`SavedVillages`] | restored; each is its village again with the first of its villagers that is loaded |
//! | `schedulerWT` | [`TraderVisits`] | restored |
//! | `unastar_schedule` (ours) | [`FunctionSchedule`]: what no player scheduled | restored |
//! | `unastar_generators` (ours) | — | read before the first chunk manager is made (`world::made_by`) |
//! | `unastar_lodestones` (ours) | [`Lodestones`] | restored |
//! | `structuretemplate_<name>` | [`Structures`] (`disk` saves) | restored |
//! | `portals` | [`PortalRecords`] | restored |
//! | `WorldClocks` | [`WorldTime`] | written with the clock; other clocks kept |
//! | maps (`crate::storage::maps`) | [`Maps`] | read when someone sees one; written when it changed |
//! | `TheEnd` | [`dragon::fight::DragonFight`] of the End | kept until the End is entered, whose fight takes it over |
//!
//! Every other `level.dat` field and every other record is kept as it was,
//! so a world BDS saved keeps its settings through unastar.
//!
//! Corrupt data is never replaced: an unreadable `level.dat`, `scoreboard`,
//! `mobevents`, `portals`, `WorldClocks` or `TheEnd` stops the server before it runs, and an
//! unreadable ticking area, trader, structure, village, raid, schedule or lodestone record is skipped with a warning
//! and left on disk (unastar writes and deletes only records it loaded or
//! made).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::IVec3;
use parking_lot::Mutex;
use unastar_data::game_rules::GameRuleValue;

use crate::command::exec::{
    FunctionSchedule, MobEvents, StructureTemplate, Structures, TickingArea, TickingAreas,
};
use crate::dimension::portal::records::PortalRecords;
use crate::dimension::{self, Dimension};
use crate::ecs::resources::TickCounter;
use crate::entity::dragon;
use crate::entity::mob::raid;
use crate::entity::mob::village::saved::{self, SavedVillages};
use crate::entity::spawning::wanderer::TraderVisits;
use crate::registry::BlockRegistry;
use crate::server::game::lodestone::Lodestones;
use crate::server::game::maps::{Maps, UnsavedMaps};
use crate::server::game::types::BlockRegistryResource;
use crate::storage::StorageError;
use crate::storage::level::dat::{LevelDat, LevelDatError, NewWorld, UNSET_SPAWN_Y};
use crate::storage::level::nbt::Tag;
use crate::storage::level::records::{
    self, RecordError, StoredClocks, StoredEnd, StoredMobEvents, StoredPortals, StoredScoreboard,
    StoredStructure, StoredTickingArea,
};
use crate::storage::level::{LevelFileError, LevelFiles, LevelRecordStore, RawRecord};
use crate::world::rules::{Difficulty, GameRules, StartGameWorldState, WorldTime};
use crate::world::scoreboard::{PlayerUniqueId, Scoreboard};
use crate::world::weather::{Weather, WeatherLevels};

/// The world spawn a command set or the level data holds, if any.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LevelSpawn(pub Option<IVec3>);

/// Why the level data cannot be loaded or saved.
#[derive(Debug, thiserror::Error)]
pub enum LevelDataError {
    #[error(transparent)]
    File(#[from] LevelFileError),
    #[error(transparent)]
    Dat(#[from] LevelDatError),
    #[error("level records: {0}")]
    Storage(#[from] StorageError),
    #[error("level record {key}: {error}")]
    Record { key: String, error: RecordError },
    #[error("level data: {0}")]
    Invalid(String),
    #[error("writing level.dat: {0}")]
    Write(#[from] std::io::Error),
}

fn key_text(key: &[u8]) -> String {
    String::from_utf8_lossy(key).into_owned()
}

/// Where the world's level data lives, and what was loaded from it.
#[derive(Resource)]
pub struct LevelStorage {
    files: LevelFiles,
    records: Arc<dyn LevelRecordStore>,
    dat: LevelDat,
    clocks: StoredClocks,
    /// The dragon fight as it was loaded, or as [`copy_closing`] found it.
    end: Option<StoredEnd>,
    /// The portals' record as [`copy_closing`] found it, for the next
    /// [`capture`]; the inner `None`: there are no portals.
    portals: Option<Option<Vec<u8>>>,
    /// Every dimension's raids as [`copy_closing`] found them, likewise.
    closing_raids: Option<BTreeMap<Dimension, Vec<u8>>>,
    /// The [`village_records`] as [`copy_closing`] found them, likewise.
    closing_villages: Option<Vec<RawRecord>>,
    /// The [`server_records`] as [`copy_closing`] found them, likewise.
    closing_records: Option<Vec<RawRecord>>,
    /// Those of them that are unreadable: neither written nor deleted.
    unreadable: BTreeSet<Vec<u8>>,
    /// The portals, ticking area, structure, village and raid records unastar loaded or
    /// wrote; one that has nothing left to hold is deleted at the next save (and again, if
    /// that save fails: [`restore_deletes`]).
    owned: BTreeSet<Vec<u8>>,
    /// The raids' records of the dimensions whose raids are not in their world
    /// yet ([`raid::record::adopt`]).
    raids: BTreeMap<Dimension, Vec<u8>>,
    /// The villages of the dimensions that have not taken theirs over yet
    /// ([`saved::adopt`]).
    villages: BTreeMap<Dimension, SavedVillages>,
    /// The dimensions whose raids' record is unreadable: it is neither written
    /// nor deleted.
    raids_unreadable: BTreeSet<Dimension>,
    written: WrittenRecords,
}

/// The record of `dimension`'s raids.
const fn raids_key(dimension: Dimension) -> &'static [u8] {
    match dimension {
        Dimension::Overworld => records::RAIDS_KEY,
        Dimension::Nether => records::RAIDS_NETHER_KEY,
        Dimension::TheEnd => records::RAIDS_END_KEY,
    }
}

/// The dimension whose raids the record `key` has.
fn raids_of(key: &[u8]) -> Option<Dimension> {
    Dimension::ALL
        .into_iter()
        .find(|dimension| raids_key(*dimension) == key)
}

impl LevelStorage {
    /// Takes the saved raids of `dimension`, whose world has them from now on.
    pub fn take_raids(&mut self, dimension: Dimension) -> Option<Vec<u8>> {
        self.raids.remove(&dimension)
    }

    /// Takes the saved villages of `dimension`, likewise.
    pub fn take_villages(&mut self, dimension: Dimension) -> Option<SavedVillages> {
        self.villages.remove(&dimension)
    }

    fn leave_unreadable(&mut self, key: Vec<u8>) {
        tracing::warn!(
            key = %key_text(&key),
            "A level record is unreadable; leaving it as it is and saving none"
        );
        self.unreadable.insert(key);
    }

    /// The dragon fight, if the world has a record of it.
    pub fn end(&self) -> Option<&StoredEnd> {
        self.end.as_ref()
    }
}

/// Takes over the dragon fight, the portals, the raids, the scheduled functions
/// and the lodestones for the next [`capture`]. For the tick in which a save copies the last chunks: a record from
/// a later one could know of a death, a portal or a raider that the chunks do not.
pub fn copy_closing(world: &mut World) {
    let end = dragon::fight::record(world);
    let portals = portals_record(world);
    let raids = raids_records(world);
    let villages = village_records(world);
    let ours = server_records(world);
    if let Some(mut storage) = world.get_resource_mut::<LevelStorage>() {
        if end.is_some() {
            storage.end = end;
        }
        storage.portals = Some(portals);
        storage.closing_raids = Some(raids);
        storage.closing_villages = Some(villages);
        storage.closing_records = Some(ours);
    }
}

/// The records of the raids of every dimension. Every world has its own; a
/// dimension that has not taken its over keeps the record it has.
fn raids_records(world: &mut World) -> BTreeMap<Dimension, Vec<u8>> {
    let mut raids = world
        .get_resource::<LevelStorage>()
        .map(|storage| storage.raids.clone())
        .unwrap_or_default();
    for dimension in dimension::opened(world) {
        dimension::within(world, dimension, |world| {
            if world.contains_resource::<raid::Raids>() {
                raids.remove(&dimension);
                raids.extend(raid::record::save(world).map(|record| (dimension, record)));
            }
        });
    }
    raids
}

/// The records of the villages of every dimension, as [`raids_records`].
fn village_records(world: &mut World) -> Vec<RawRecord> {
    let mut out = Vec::new();
    for dimension in dimension::opened(world) {
        dimension::within(world, dimension, |world| {
            out.extend(saved::save(world).into_iter().flatten());
        });
    }
    if let Some(mut storage) = world.get_resource_mut::<LevelStorage>() {
        let waiting = storage.villages.values_mut();
        out.extend(waiting.flat_map(SavedVillages::records));
    }
    out
}

/// The records the server has one of: what is scheduled, where the lodestones are, and
/// when the overworld's next trader may come.
fn server_records(world: &World) -> Vec<RawRecord> {
    let schedule = world
        .get_resource::<FunctionSchedule>()
        .and_then(FunctionSchedule::to_record)
        .map(|record| (records::SCHEDULE_KEY.to_vec(), record));
    let lodestones = world
        .get_resource::<Lodestones>()
        .and_then(Lodestones::to_record)
        .map(|record| (records::LODESTONES_KEY.to_vec(), record));
    let visits = world
        .get_resource::<TraderVisits>()
        .filter(|_| Dimension::of(world) == Dimension::Overworld)
        // BDS has no record before its first look (`bds_1_26_51_level_data.json`).
        .filter(|visits| **visits != TraderVisits::default())
        .map(|visits| (records::TRADER_KEY.to_vec(), visits.to_record()));
    let ours = schedule.into_iter().chain(lodestones);
    ours.chain(visits).collect()
}

fn portals_record(world: &World) -> Option<Vec<u8>> {
    world
        .get_resource::<PortalRecords>()
        .filter(|portals| !portals.is_empty())
        .map(|portals| portals.to_stored().encode())
}

/// What this server last wrote of each level record, as a hash: a save
/// leaves out the ones that are the same again.
type WrittenRecords = Arc<Mutex<HashMap<Vec<u8>, u64>>>;

/// What a world's level data holds, decoded and checked.
pub struct LoadedLevel {
    storage: LevelStorage,
    time: i64,
    current_tick: u64,
    rules: GameRules,
    spawn: Option<IVec3>,
    /// The rain and lightning levels.
    levels: (f32, f32),
    weather: Weather,
    scoreboard: Option<StoredScoreboard>,
    mob_events: Option<StoredMobEvents>,
    portals: PortalRecords,
    schedule: FunctionSchedule,
    lodestones: Lodestones,
    visits: Option<TraderVisits>,
    areas: Vec<(String, StoredTickingArea)>,
    structures: Vec<(String, StoredStructure)>,
}

/// What a new world's level.dat says, from the configuration: BDS's flat
/// generator (2) for the flat and void worlds, its infinite one (1) with the
/// seed for generated terrain; the default game mode and difficulty.
pub fn new_world(config: &crate::server::ServerConfig) -> NewWorld {
    use crate::entity::components::GameMode;
    use crate::world::WorldGenerator;
    let (generator, seed) = match config.world.generator {
        WorldGenerator::SuperFlat
        | WorldGenerator::RaisedFlat
        | WorldGenerator::VoidSpawnPlatform { .. } => (2, 0),
        WorldGenerator::Java { seed }
        | WorldGenerator::RuntimeOverworld { seed }
        | WorldGenerator::Bedrock { seed, .. } => (1, seed),
    };
    NewWorld {
        level_name: config.level_name.clone(),
        seed,
        generator,
        game_type: match config.default_gamemode {
            GameMode::Survival => 0,
            GameMode::Creative => 1,
            GameMode::Adventure => 2,
            GameMode::Spectator => 6,
        },
        difficulty: config.difficulty.wire() as i32,
        commands_enabled: config.house.allow_cheats,
        raised: config.world.generator == WorldGenerator::RaisedFlat,
    }
}

/// Reads and checks the world's level data: its level.dat (a fresh one
/// from `new_world` when there is none) and its level records.
pub async fn open(
    files: LevelFiles,
    records: Arc<dyn LevelRecordStore>,
    new_world: &NewWorld,
) -> Result<LoadedLevel, LevelDataError> {
    let dat = files.read()?;
    let raw = records.load_level_records().await?;
    decode(files, records, dat, raw, new_world)
}

/// The world spawn that was set, which takes the place of the one its terrain has.
pub fn saved_spawn(dat: &LevelDat) -> Result<Option<IVec3>, LevelDataError> {
    let spawn = (dat.int("SpawnX")?, dat.int("SpawnY")?, dat.int("SpawnZ")?);
    Ok(match spawn {
        (Some(x), Some(y), Some(z)) if y != UNSET_SPAWN_Y => Some(IVec3::new(x, y, z)),
        _ => None,
    })
}

fn decode(
    files: LevelFiles,
    records: Arc<dyn LevelRecordStore>,
    dat: Option<LevelDat>,
    raw: Vec<RawRecord>,
    new_world: &NewWorld,
) -> Result<LoadedLevel, LevelDataError> {
    let new = dat.is_none();
    let mut dat = dat.unwrap_or_else(|| LevelDat::fresh(new_world));
    if new_world.raised {
        dat.raise_flat_layers();
    }
    let time = dat.long("Time")?.unwrap_or(0);
    if !(WorldTime::MIN..=WorldTime::MAX).contains(&time) {
        return Err(LevelDataError::Invalid(format!(
            "Time {time} is outside the clock's range"
        )));
    }
    let current_tick = dat.long("currentTick")?.unwrap_or(0);
    let current_tick = u64::try_from(current_tick)
        .map_err(|_| LevelDataError::Invalid(format!("currentTick {current_tick} is negative")))?;
    let rules = read_rules(&dat)?;
    let spawn = saved_spawn(&dat)?;
    let level = |name: &str| -> Result<f32, LevelDataError> {
        let value = dat.float(name)?.unwrap_or(0.0);
        if !(0.0..=1.0).contains(&value) {
            return Err(LevelDataError::Invalid(format!(
                "{name} {value} is not in 0..=1"
            )));
        }
        Ok(value)
    };
    let levels = (level("rainLevel")?, level("lightningLevel")?);
    // The countdowns of `LevelDat::fresh` are one measured world's: a new
    // world draws its own.
    let countdown = |name: &str| -> Result<i32, LevelDataError> {
        Ok(if new { 0 } else { dat.int(name)?.unwrap_or(0) })
    };
    let weather = saved_weather(levels, countdown("rainTime")?, countdown("lightningTime")?);
    // BDS counts this down by one at every start (4294967294 after the
    // first start, 4294967293 after the second, measured).
    let starts = dat.long("worldStartCount")?.unwrap_or(i64::from(u32::MAX));
    dat.set("worldStartCount", Tag::Long((starts - 1).max(0)));

    let mut loaded = LoadedLevel {
        storage: LevelStorage {
            files,
            records,
            dat,
            clocks: StoredClocks::default(),
            end: None,
            portals: None,
            closing_raids: None,
            closing_villages: None,
            closing_records: None,
            unreadable: BTreeSet::new(),
            owned: BTreeSet::new(),
            raids: BTreeMap::new(),
            villages: BTreeMap::new(),
            raids_unreadable: BTreeSet::new(),
            written: WrittenRecords::default(),
        },
        time,
        current_tick,
        rules,
        spawn,
        levels,
        weather,
        scoreboard: None,
        mob_events: None,
        portals: PortalRecords::default(),
        schedule: FunctionSchedule::default(),
        lodestones: Lodestones::default(),
        visits: None,
        areas: Vec::new(),
        structures: Vec::new(),
    };
    let single = |key: &[u8], error: RecordError| LevelDataError::Record {
        key: key_text(key),
        error,
    };
    let is_village = |(key, _): &RawRecord| key.starts_with(records::VILLAGE_PREFIX);
    let (villages, raw): (Vec<_>, Vec<_>) = raw.into_iter().partition(is_village);
    loaded.storage.villages = saved::read(&villages);
    for villages in loaded.storage.villages.values_mut() {
        let keys = villages.records().into_iter().map(|(key, _)| key);
        loaded.storage.owned.extend(keys);
    }
    for (key, value) in raw {
        match key.as_slice() {
            records::SCOREBOARD_KEY => {
                loaded.scoreboard =
                    Some(StoredScoreboard::decode(&value).map_err(|e| single(&key, e))?);
            }
            records::MOB_EVENTS_KEY => {
                loaded.mob_events =
                    Some(StoredMobEvents::decode(&value).map_err(|e| single(&key, e))?);
            }
            _ if let Some(dimension) = raids_of(&key) => {
                if raid::record::load(&value, current_tick).is_some() {
                    loaded.storage.owned.insert(key);
                    loaded.storage.raids.insert(dimension, value);
                } else {
                    loaded.storage.raids_unreadable.insert(dimension);
                    tracing::warn!(
                        key = %key_text(&key),
                        "The raids' record is unreadable; leaving it as it is and saving no raids"
                    );
                }
            }
            records::PORTALS_KEY => {
                loaded.portals = StoredPortals::decode(&value)
                    .and_then(|stored| PortalRecords::from_stored(&stored))
                    .map_err(|e| single(&key, e))?;
                loaded.storage.owned.insert(key);
            }
            records::SCHEDULE_KEY => match FunctionSchedule::from_record(&value) {
                Some(schedule) => {
                    loaded.schedule = schedule;
                    loaded.storage.owned.insert(key);
                }
                None => loaded.storage.leave_unreadable(key),
            },
            records::TRADER_KEY => match TraderVisits::from_record(&value) {
                Some(visits) => {
                    loaded.visits = Some(visits);
                    loaded.storage.owned.insert(key);
                }
                None => loaded.storage.leave_unreadable(key),
            },
            records::LODESTONES_KEY => match Lodestones::from_record(&value) {
                Some(lodestones) => {
                    loaded.lodestones = lodestones;
                    loaded.storage.owned.insert(key);
                }
                None => loaded.storage.leave_unreadable(key),
            },
            records::WORLD_CLOCKS_KEY => {
                loaded.storage.clocks =
                    StoredClocks::decode(&value).map_err(|e| single(&key, e))?;
            }
            records::THE_END_KEY => {
                loaded.storage.end = Some(StoredEnd::decode(&value).map_err(|e| single(&key, e))?);
            }
            _ if key.starts_with(records::TICKING_AREA_PREFIX) => {
                let uuid = key_text(&key[records::TICKING_AREA_PREFIX.len()..]);
                match StoredTickingArea::decode(&value) {
                    Ok(area) => {
                        loaded.storage.owned.insert(key);
                        loaded.areas.push((uuid, area));
                    }
                    Err(error) => tracing::warn!(
                        key = %key_text(&key),
                        %error,
                        "Ticking area record is unreadable; leaving it as it is"
                    ),
                }
            }
            _ if key.starts_with(records::STRUCTURE_PREFIX) => {
                let name = key_text(&key[records::STRUCTURE_PREFIX.len()..]);
                match StoredStructure::decode(&value) {
                    Ok(structure) => {
                        loaded.storage.owned.insert(key);
                        loaded.structures.push((name, structure));
                    }
                    Err(error) => tracing::warn!(
                        key = %key_text(&key),
                        %error,
                        "Structure record is unreadable; leaving it as it is"
                    ),
                }
            }
            _ => {}
        }
    }
    if let Some(board) = &loaded.scoreboard {
        // Checked now so a scoreboard that cannot be used stops the start.
        Scoreboard::from_stored(board.clone()).map_err(|error| LevelDataError::Record {
            key: key_text(records::SCOREBOARD_KEY),
            error: RecordError::Invalid(error),
        })?;
    }
    Ok(loaded)
}

/// Game rules from their lower-case level.dat names; a rule BDS does not
/// save (`locatorbar`) keeps its default.
fn read_rules(dat: &LevelDat) -> Result<GameRules, LevelDataError> {
    let mut rules = GameRules::default();
    for rule in unastar_data::game_rules::vanilla() {
        let key = rule.name.to_ascii_lowercase();
        let value = match rule.value {
            GameRuleValue::Bool(_) => match dat.byte(&key)? {
                None => continue,
                Some(0) => GameRuleValue::Bool(false),
                Some(1) => GameRuleValue::Bool(true),
                Some(other) => {
                    return Err(LevelDataError::Invalid(format!(
                        "game rule {key} is {other}, not 0 or 1"
                    )));
                }
            },
            GameRuleValue::Int(_) => match dat.int(&key)? {
                None => continue,
                Some(value) => GameRuleValue::Int(value),
            },
            GameRuleValue::Float(_) => match dat.float(&key)? {
                None => continue,
                Some(value) => GameRuleValue::Float(value),
            },
        };
        rules
            .set_value(&rule.name, value)
            .expect("a rule takes a value of its own type");
    }
    Ok(rules)
}

/// The weather saved levels and countdowns stand for: thunder while lightning
/// remains, rain while rain does. [INFERENCE] BDS saves no weather state
/// besides them; the measured thunderstorm (both levels 1) reloaded as
/// thunder. Our own saves are written to be read so
/// ([`WeatherLevels::saved`]).
fn saved_weather((rain, lightning): (f32, f32), rain_time: i32, thunder_time: i32) -> Weather {
    Weather {
        raining: rain > 0.0,
        thundering: lightning > 0.0,
        rain_time,
        thunder_time,
    }
}

impl LoadedLevel {
    /// Puts the level data into the world. Fails, before changing anything,
    /// on a structure whose blocks are not in the palette.
    pub fn apply(self, world: &mut World) -> Result<(), LevelDataError> {
        let blocks = world
            .get_resource::<BlockRegistryResource>()
            .map(|blocks| Arc::clone(&blocks.0));
        let blocks = blocks.as_deref().unwrap_or(BlockRegistry::vanilla());
        let mut structures = BTreeMap::new();
        let mut owned = self.storage.owned;
        for (name, stored) in &self.structures {
            match StructureTemplate::from_stored(stored, blocks) {
                Ok(template) => {
                    structures.insert(name.clone(), template);
                }
                Err(error) => {
                    tracing::warn!(
                        structure = %name,
                        %error,
                        "Saved structure cannot be loaded; leaving its record as it is"
                    );
                    owned.remove(&StoredStructure::key(name));
                }
            }
        }
        let scoreboard = self
            .scoreboard
            .map(|stored| Scoreboard::from_stored(stored).expect("checked when decoded"));

        world.insert_resource(WorldTime {
            ticks: self.time,
            paused: self.storage.clocks.paused(),
        });
        world
            .get_resource_or_insert_with(TickCounter::default)
            .current = self.current_tick;
        world.insert_resource(self.rules);
        world.insert_resource(LevelSpawn(self.spawn));
        if let Some(block) = self.spawn {
            world.insert_resource(crate::entity::player_life::respawn::WorldSpawn(
                standing_in(block),
            ));
        }
        world.insert_resource(self.weather);
        world.insert_resource(WeatherLevels::restored(
            self.levels.0,
            self.levels.1,
            self.current_tick,
            self.weather,
        ));
        if let Some(board) = scoreboard {
            world.insert_resource(board);
        }
        if let Some(events) = self.mob_events {
            world.insert_resource(MobEvents {
                enabled: events.events_enabled,
                pillager_patrols: events.pillager_patrols,
                wandering_trader: events.wandering_trader,
                ender_dragon: events.ender_dragon,
            });
        }
        world.insert_resource(self.portals);
        world.insert_resource(self.schedule);
        world.insert_resource(self.lodestones);
        if let Some(visits) = self.visits {
            world.insert_resource(visits);
        }
        world.insert_resource(TickingAreas::from_stored(
            self.areas
                .iter()
                .map(|(uuid, area)| TickingArea::from_stored(uuid, area))
                .collect(),
        ));
        world.insert_resource(Structures {
            templates: structures,
        });
        if let Some(store) = self.storage.records.clone().maps() {
            world.get_resource_or_init::<Maps>().keep_in(store);
        }
        publish(world);
        world.insert_resource(LevelStorage {
            owned,
            ..self.storage
        });
        // The other dimensions take theirs when they are opened, or with the
        // first villager there.
        raid::record::adopt(world);
        saved::adopt(world);
        Ok(())
    }
}

/// A player standing in the middle of `block`, in the `Position`
/// convention (as `/setworldspawn` places the world spawn).
pub fn standing_in(block: IVec3) -> glam::DVec3 {
    block.as_dvec3() + glam::DVec3::new(0.5, crate::entity::PLAYER_EYE_HEIGHT, 0.5)
}

/// Hands the loaded clock, rules and spawn to the joins that build
/// StartGame off the game thread.
fn publish(world: &World) {
    if let Some(state) = world.get_resource::<StartGameWorldState>() {
        state.publish(
            *world.resource::<WorldTime>(),
            *world.resource::<Difficulty>(),
            world.resource::<GameRules>(),
        );
        state.set_world_spawn(world.resource::<LevelSpawn>().0);
        state.set_level_tick(world.resource::<TickCounter>().current);
    }
}

/// What a save writes, taken from the world in one go.
pub struct LevelSave {
    files: LevelFiles,
    records: Arc<dyn LevelRecordStore>,
    dat: LevelDat,
    level_name: String,
    puts: Vec<RawRecord>,
    /// The `disk` structures by record key, encoded only when the save is
    /// written: a large one takes longer than a tick has.
    structures: Vec<(Vec<u8>, StructureTemplate)>,
    deletes: Vec<Vec<u8>>,
    written: WrittenRecords,
    /// Encoded and written apart from the records, a few at a time.
    maps: UnsavedMaps,
}

/// Takes the level data from the world for a save; `None` when the world
/// has no level storage (persistence off).
pub fn capture(world: &mut World) -> Option<LevelSave> {
    let tick = world.get_resource::<TickCounter>().map_or(0, |t| t.current);
    let time = *world.resource::<WorldTime>();
    let difficulty = *world.resource::<Difficulty>();
    let cheats_allowed = crate::server::house_rules::cheats_allowed(world);
    let rules = world.resource::<GameRules>().clone();
    let spawn = world
        .get_resource::<LevelSpawn>()
        .copied()
        .unwrap_or_default();
    let weather = world.get_resource::<Weather>().copied().unwrap_or_default();
    let levels = world
        .get_resource::<WeatherLevels>()
        .copied()
        .unwrap_or_default();
    let board = world.get_resource::<Scoreboard>().cloned();
    let events = world
        .get_resource::<MobEvents>()
        .copied()
        .unwrap_or_default();
    let areas = world
        .get_resource::<TickingAreas>()
        .cloned()
        .unwrap_or_default();
    let portals = portals_record(world);
    let structures = world
        .get_resource::<Structures>()
        .cloned()
        .unwrap_or_default();
    let stored_board = board.map(|board| {
        board.to_stored(|actor| {
            let actor = actor.get(world)?;
            if let Some(id) = actor.get::<PlayerUniqueId>() {
                return Some(records::StoredIdentity::Player(id.0));
            }
            actor
                .get::<crate::entity::mob::persistence::MobUniqueId>()
                .map(|id| records::StoredIdentity::Entity(id.0))
        })
    });
    let maps = world
        .get_resource::<Maps>()
        .map(Maps::unsaved)
        .unwrap_or_default();
    let closing = world
        .get_resource_mut::<LevelStorage>()
        .and_then(|mut storage| storage.closing_raids.take());
    let mut raids = closing.unwrap_or_else(|| raids_records(world));
    let closing = world
        .get_resource_mut::<LevelStorage>()
        .and_then(|mut storage| storage.closing_villages.take());
    let villages = closing.unwrap_or_else(|| village_records(world));
    let ours = server_records(world);
    let mut storage = world.get_resource_mut::<LevelStorage>()?;
    let ours = storage.closing_records.take().unwrap_or(ours);
    let portals = storage.portals.take().unwrap_or(portals);

    let dat = &mut storage.dat;
    dat.set("Time", Tag::Long(time.ticks));
    dat.set(
        "currentTick",
        Tag::Long(i64::try_from(tick).unwrap_or(i64::MAX)),
    );
    dat.set("Difficulty", Tag::Int(difficulty.wire() as i32));
    dat.set("commandsEnabled", Tag::Byte(i8::from(cheats_allowed)));
    for (rule, value) in rules.iter() {
        let key = rule.name.to_ascii_lowercase();
        if !dat.root.contains_key(&key) {
            continue;
        }
        let tag = match value {
            GameRuleValue::Bool(on) => Tag::Byte(i8::from(on)),
            GameRuleValue::Int(v) => Tag::Int(v),
            GameRuleValue::Float(v) => Tag::Float(v),
        };
        dat.set(&key, tag);
    }
    if let Some(block) = spawn.0 {
        dat.set("SpawnX", Tag::Int(block.x));
        dat.set("SpawnY", Tag::Int(block.y));
        dat.set("SpawnZ", Tag::Int(block.z));
    }
    let (rain, lightning) = levels.saved(tick);
    dat.set("rainLevel", Tag::Float(rain));
    dat.set("lightningLevel", Tag::Float(lightning));
    dat.set("rainTime", Tag::Int(weather.rain_time));
    dat.set("lightningTime", Tag::Int(weather.thunder_time));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    dat.set("LastPlayed", Tag::Long(now));
    let level_name = match dat.root.get("LevelName") {
        Some(Tag::String(name)) => name.clone(),
        _ => "default".into(),
    };
    let dat = dat.clone();

    let mut puts = Vec::new();
    storage.clocks.set_overworld(time.wire(), time.paused);
    puts.push((records::WORLD_CLOCKS_KEY.to_vec(), storage.clocks.encode()));
    if let Some(end) = &storage.end {
        puts.push((records::THE_END_KEY.to_vec(), end.encode()));
    }
    if let Some(board) = stored_board {
        puts.push((records::SCOREBOARD_KEY.to_vec(), board.encode()));
    }
    puts.push((
        records::MOB_EVENTS_KEY.to_vec(),
        StoredMobEvents {
            events_enabled: events.enabled,
            ender_dragon: events.ender_dragon,
            pillager_patrols: events.pillager_patrols,
            wandering_trader: events.wandering_trader,
        }
        .encode(),
    ));
    let mut owned = BTreeSet::new();
    raids.retain(|dimension, _| !storage.raids_unreadable.contains(dimension));
    for (dimension, record) in raids {
        let key = raids_key(dimension).to_vec();
        owned.insert(key.clone());
        puts.push((key, record));
    }
    for (key, record) in villages {
        owned.insert(key.clone());
        puts.push((key, record));
    }
    for (key, record) in ours {
        if !storage.unreadable.contains(&key) {
            owned.insert(key.clone());
            puts.push((key, record));
        }
    }
    if let Some(portals) = portals {
        owned.insert(records::PORTALS_KEY.to_vec());
        puts.push((records::PORTALS_KEY.to_vec(), portals));
    }
    for area in areas.areas() {
        let (uuid, stored) = area.to_stored();
        let key = StoredTickingArea::key(&uuid);
        owned.insert(key.clone());
        puts.push((key, stored.encode()));
    }
    let structures: Vec<_> = structures
        .templates
        .into_iter()
        .filter(|(_, template)| template.disk)
        .map(|(name, template)| (StoredStructure::key(&name), template))
        .collect();
    owned.extend(structures.iter().map(|(key, _)| key.clone()));
    let deletes = storage.owned.difference(&owned).cloned().collect();
    storage.owned = owned;
    Some(LevelSave {
        files: storage.files.clone(),
        records: storage.records.clone(),
        dat,
        level_name,
        puts,
        structures,
        deletes,
        written: storage.written.clone(),
        maps,
    })
}

/// Takes back the deletions of a [`LevelSave`] that could not be written, so
/// the next [`capture`] deletes those records again.
pub fn restore_deletes(world: &mut World, deletes: Vec<Vec<u8>>) {
    if let Some(mut storage) = world.get_resource_mut::<LevelStorage>() {
        storage.owned.extend(deletes);
    }
}

impl LevelSave {
    /// The records this save deletes (see [`restore_deletes`]).
    pub fn deletes(&self) -> &[Vec<u8>] {
        &self.deletes
    }

    /// Writes level.dat (the previous one becomes `level.dat_old`) and the
    /// level records that changed since the last save. level.dat always did:
    /// it holds the clock.
    pub async fn write(self) -> Result<(), LevelDataError> {
        let (files, dat, name) = (self.files, self.dat, self.level_name);
        let (mut puts, structures) = (self.puts, self.structures);
        let puts = tokio::task::spawn_blocking(move || {
            files.write(&dat, &name)?;
            let blocks = BlockRegistry::vanilla();
            puts.extend(
                structures
                    .into_iter()
                    .map(|(key, template)| (key, template.to_stored(blocks).encode())),
            );
            Ok::<_, std::io::Error>(puts)
        })
        .await
        .map_err(|e| LevelDataError::Invalid(format!("join error: {e}")))??;
        let mut changed = HashMap::new();
        let puts: Vec<RawRecord> = {
            let written = self.written.lock();
            puts.into_iter()
                .filter(|(key, value)| {
                    let hash = BuildHasherDefault::<DefaultHasher>::default().hash_one(value);
                    let same = written.get(key) == Some(&hash);
                    if !same {
                        changed.insert(key.clone(), hash);
                    }
                    !same
                })
                .collect()
        };
        if !(puts.is_empty() && self.deletes.is_empty()) {
            self.records
                .save_level_records(puts, self.deletes.clone())
                .await?;
            let mut written = self.written.lock();
            written.retain(|key, _| !self.deletes.contains(key));
            written.extend(changed);
        }
        // A save of the maps that fails leaves the records written.
        self.maps.write().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
