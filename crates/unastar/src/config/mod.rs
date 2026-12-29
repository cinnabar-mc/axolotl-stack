//! End-user configuration loading for the Unastar server binary.
//!
//! The server reads a TOML config file (default: `unastar.toml`) and applies:
//! - Network/server settings
//! - World generator/bounds settings
//! - Spawn rules (including optional previous-position spawning)
//!
//! BDS's `server.properties` fills in what the file does not set
//! ([`properties`]).

use crate::command::exec::PermissionLevel;
use crate::protection::GameplayConfig;
use crate::server::ServerConfig;
use crate::server::house_rules::{ChatRestriction, HouseRules};
use crate::world::generator::bedrock::BdsSource;
use crate::world::{WorldBounds, WorldConfig, WorldGenerator};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use thiserror::Error;
use tokio_nethernet::UdpPorts;

mod properties;
#[cfg(test)]
mod tests;

pub use properties::LevelSeed;
use properties::Properties;

/// The crate sample is the source of truth for newly created configuration files.
pub const DEFAULT_CONFIG_TOML: &str = include_str!("../../unastar.toml");

/// Serde's internally tagged unit variants otherwise discard their remaining
/// map, even with `deny_unknown_fields` on the enum. Decode an empty struct
/// explicitly so unit modes reject stray variant options too.
pub(crate) fn deserialize_empty_variant<'de, D>(deserializer: D) -> Result<(), D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Empty {}
    Empty::deserialize(deserializer).map(|_| ())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UnastarConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub java_data_dir: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub java_server_jar: Option<PathBuf>,
    pub server: ServerConfigFile,
    pub world: WorldConfig,
    pub players: PlayerStorageConfig,
    pub gameplay: GameplayConfig,
    pub autosave: AutosaveConfig,
    #[serde(alias = "spawn")]
    pub spawn_rules: Vec<SpawnRule>,
    /// The seed `server.properties` gives a new world, when this file has none
    /// (`crate::server::world_seed`).
    #[serde(skip)]
    pub level_seed: Option<LevelSeed>,
    /// From the command line, never from this file.
    #[serde(skip)]
    pub bench: BenchOptions,
}

/// What a benchmark asks of the server; nothing by default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BenchOptions {
    /// `--bench-out`: the file that gets a line per tick (`crate::server::tick_log`).
    pub out: Option<PathBuf>,
    /// `--bench-seed`: [`ServerConfig::bench_seed`].
    pub seed: Option<u64>,
}

impl Default for UnastarConfig {
    fn default() -> Self {
        Self {
            java_data_dir: None,
            java_server_jar: None,
            server: ServerConfigFile::default(),
            world: WorldConfig::default(),
            players: PlayerStorageConfig::default(),
            gameplay: GameplayConfig::default(),
            autosave: AutosaveConfig::default(),
            spawn_rules: vec![SpawnRule::default()],
            level_seed: None,
            bench: BenchOptions::default(),
        }
    }
}

impl UnastarConfig {
    /// The config at `path`, written first when there is none, with the
    /// `server.properties` of the working directory (where BDS's other files,
    /// such as `permissions.json`, are too).
    #[allow(clippy::result_large_err)]
    pub fn load_or_create(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        Self::load_beside(path, "server.properties")
    }

    /// [`Self::load_or_create`] with the `server.properties` at `properties`.
    #[allow(clippy::result_large_err)]
    pub fn load_beside(
        path: impl AsRef<Path>,
        properties: impl AsRef<Path>,
    ) -> Result<Self, ConfigError> {
        let path = path.as_ref().to_path_buf();
        let beside = properties.as_ref();
        let properties = Properties::read(beside)?;
        let mut online_mode_from = path.as_path();

        let contents = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let new = match &properties {
                    Some(properties) => properties.yield_to(DEFAULT_CONFIG_TOML)?,
                    None => DEFAULT_CONFIG_TOML.to_string(),
                };
                std::fs::write(&path, &new).map_err(|source| ConfigError::WriteDefault {
                    path: path.clone(),
                    source,
                })?;
                new
            }
            Err(source) => return Err(ConfigError::Read { path, source }),
        };

        let malformed = |source| ConfigError::Parse {
            path: path.clone(),
            source,
        };
        let mut cfg: Self = toml_edit::de::from_str(&contents).map_err(malformed)?;
        if let Some(properties) = properties {
            let mut document: toml_edit::DocumentMut = contents
                .parse()
                .map_err(|error: toml_edit::TomlError| malformed(error.into()))?;
            let report = properties.apply(&mut document)?;
            report.log();
            if report.takes("online-mode") {
                online_mode_from = beside;
            }
            cfg = toml_edit::de::from_document(document).map_err(malformed)?;
            cfg.level_seed = report.seed;
        }

        cfg.validate().map_err(ConfigError::Validation)?;
        if let Some(warning) = cfg.offline_warning(online_mode_from) {
            tracing::warn!("{warning}");
        }
        Ok(cfg)
    }

    /// What to say at every start that lets anybody in under any name, with the
    /// file that turned the sign-in off.
    fn offline_warning(&self, from: &Path) -> Option<String> {
        (!self.server.online_mode).then(|| {
            format!(
                "{} turns `online_mode` off: nobody has to sign in, so anybody can join under \
                 any player's name and gets what that player has",
                from.display()
            )
        })
    }

    pub fn server_config(&self) -> ServerConfig {
        let defaults = ServerConfig::default();

        ServerConfig {
            bind_address: self.server.bind_address.clone(),
            motd: self.server.motd.clone(),
            max_players: self.server.max_players,
            max_chunk_radius: self.server.max_chunk_radius,
            default_gamemode: self.server.default_gamemode,
            difficulty: self.server.difficulty,
            block_network_ids: self.server.block_network_ids,
            batch_compression: if self.server.compression_level == 0 {
                jolyne::proto::batch::BatchCompression::None
            } else {
                self.server.compression_algorithm.into()
            },
            protection: self.gameplay.resolve(),
            operators: self.server.operators.clone(),
            default_player_permission_level: self.server.default_player_permission_level,
            online_mode: self.server.online_mode,
            allow_list: self.server.allow_list,
            level_name: self.server.level_name.clone(),
            player_idle_timeout: self.server.player_idle_timeout,
            house: HouseRules {
                force_gamemode: self.server.force_gamemode,
                allow_cheats: self.server.allow_cheats,
                chat_restriction: self.server.chat_restriction,
                disable_player_interaction: self.server.disable_player_interaction,
                disable_custom_skins: self.server.disable_custom_skins,
                disable_persona: self.server.disable_persona,
                allow_player_joining: self.server.allow_player_joining,
            },
            simulation_distance: self.server.tick_distance,
            // Use defaults for new fields not in config file yet
            chunk_unload_ticks: defaults.chunk_unload_ticks,
            java_data_dir: self.java_data_dir.clone(),
            java_server_jar: self.java_server_jar.clone(),
            world: self.world,
            bench_seed: self.bench.seed,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        self.validate_with_bds(BdsSource::environment())
    }

    /// Validate with a supplied fallback for `UNASTAR_BDS_DIR`. Pass `None` for the build alone.
    pub fn validate_with_bds(&self, bds_env: Option<BdsSource>) -> Result<(), String> {
        self.world.generator.validate_bedrock(bds_env)?;
        if self.spawn_rules.is_empty() {
            return Err("config requires at least one `[[spawn_rules]]` rule".into());
        }
        let v6 = &self.server.bind_address_v6;
        if !v6.is_empty() && v6.parse::<std::net::SocketAddrV6>().is_err() {
            return Err(format!(
                "`server.bind_address_v6` must be an IPv6 address with a port, like \
                 \"[::]:19133\", or empty; it is `{v6}`"
            ));
        }
        self.server
            .public_address()
            .map_err(|expected| format!("`server.public_address` must be {expected}, or empty"))?;
        self.server
            .udp_ports()
            .map_err(|expected| format!("`server.udp_ports` must be {expected}, or empty"))?;
        if self.server.max_chunk_radius < 1 {
            return Err("`server.max_chunk_radius` must be >= 1".into());
        }
        if !(4..=12).contains(&self.server.tick_distance) {
            return Err("`server.tick_distance` must be 4..=12".into());
        }
        check_level_name(&self.server.level_name)
            .map_err(|expected| format!("`server.level_name` must be {expected}"))?;
        if let Some(entry) = self
            .server
            .operators
            .iter()
            .find(|entry| entry.is_empty() || !entry.bytes().all(|b| b.is_ascii_digit()))
        {
            let kept = if self.server.online_mode {
                "`permissions.json` then keeps its XUID"
            } else {
                "it is an operator until it leaves, because without `online_mode` no login proves \
                 an XUID"
            };
            return Err(format!(
                "`server.operators` lists `{entry}`, which is not an XUID (digits only). Names give \
                 no rights, because somebody else can take one: type `op {entry}` on the server \
                 console while the player is online; {kept}"
            ));
        }
        if self.server.default_player_permission_level == PermissionLevel::Operator {
            return Err(
                "`server.default_player_permission_level` must be \"member\" or \"visitor\": \
                 everybody who joins would be an operator. List operators by XUID in \
                 `server.operators`"
                    .into(),
            );
        }
        self.gameplay.validate()?;
        if !(0..=9).contains(&self.server.compression_level) {
            return Err("`server.compression_level` must be 0..=9".into());
        }
        crate::dimension::Dimension::try_from(self.world.dimension)
            .map_err(|error| format!("`world.dimension`: {error}"))?;
        if self.autosave.saves_per_tick < 1 {
            return Err(
                "`autosave.saves_per_tick` must be >= 1 (set `autosave.interval_seconds = 0` to \
                 turn the periodic save off)"
                    .into(),
            );
        }
        check_bounds("world.bounds", self.world.bounds)?;
        for (name, other) in [
            ("world.nether", self.world.nether),
            ("world.the_end", self.world.the_end),
        ] {
            let Some(other) = other else {
                continue;
            };
            if self.world.dimension != 0 {
                return Err(format!(
                    "`[{name}]` needs `world.dimension = 0`: with {} the server runs only that dimension",
                    self.world.dimension
                ));
            }
            if let Some(bounds) = other.bounds {
                check_bounds(&format!("{name}.bounds"), bounds)?;
            }
            match other.generator {
                Some(generator @ WorldGenerator::Bedrock { .. }) => {
                    generator.validate_bedrock(bds_env)?
                }
                Some(WorldGenerator::RuntimeOverworld { .. }) => {
                    return Err(format!("runtime_overworld cannot generate {name}"));
                }
                Some(WorldGenerator::Java { .. }) => {
                    check_java_templates(&format!("{name}.generator"))?;
                }
                _ => {}
            }
        }
        // A fixed spawn outside the bounds would drop every player into the void.
        if let Some(rule) = self.spawn_rules.iter().find(|rule| {
            rule.location
                .is_some_and(|at| !self.world.bounds.contains_block(at.x, at.z))
        }) {
            let at = rule.location.expect("found by its location");
            return Err(format!(
                "spawn rule `{}` places players at ({}, {}, {}), outside `world.bounds`",
                rule.name, at.x, at.y, at.z
            ));
        }
        if matches!(
            self.world.generator,
            WorldGenerator::RuntimeOverworld { .. }
        ) && self.world.dimension != 0
        {
            return Err("runtime_overworld needs world.dimension = 0".into());
        }
        if matches!(self.world.generator, WorldGenerator::Java { .. }) {
            check_java_templates("world.generator")?;
        }
        Ok(())
    }
}

/// Refuses a world name that is not the name of one folder; the error says
/// what it may be. The characters are those BDS excludes.
fn check_level_name(name: &str) -> Result<(), &'static str> {
    const EXPECTED: &str = "a folder's name, without any of /\\?*<>|\":;` and control characters";
    let excluded = |c: char| c.is_control() || "/\\?*<>|\":;`".contains(c);
    // Windows drops dots and spaces at the end: two names would be one folder.
    let ends = name.ends_with(['.', ' ']) || name.starts_with(' ');
    if name.is_empty() || name.len() > 200 || ends || name.contains(excluded) {
        return Err(EXPECTED);
    }
    Ok(())
}

/// Refuses a rectangle without a chunk; `name` is its key.
fn check_bounds(name: &str, bounds: WorldBounds) -> Result<(), String> {
    match bounds {
        WorldBounds::Rect {
            min_x,
            max_x,
            min_z,
            max_z,
        } if bounds.is_empty() => Err(format!(
            "`{name}` rect is empty: needs `min_x <= max_x` and `min_z <= max_z` \
             (got x {min_x}..={max_x}, z {min_z}..={max_z})"
        )),
        _ => Ok(()),
    }
}

/// Refuses a Java-style generator somebody asked for (its table is `name`) in
/// a build that cannot make its structures.
fn check_java_templates(name: &str) -> Result<(), String> {
    if cfg!(feature = "java-worldgen") {
        return Ok(());
    }
    Err(java_build_requirement(&format!("`{name}.kind = \"java\"`")))
}

/// What a build lacks that has no Java-style structures, for the generator `of`.
pub(crate) fn java_build_requirement(of: &str) -> String {
    format!(
        "the Java-style generator ({of}) needs structure templates \
         and local worldgen data: build with `--features java-worldgen`, \
         UNASTAR_JAVA_DATA_DIR=<data directory> and UNASTAR_JAVA_SERVER_JAR=<path to the Java Edition 1.21.11 server.jar>"
    )
}

/// The compression a client is told to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompressionAlgorithm {
    #[serde(alias = "deflate")]
    Zlib,
    Snappy,
}

impl From<CompressionAlgorithm> for jolyne::proto::batch::BatchCompression {
    fn from(algorithm: CompressionAlgorithm) -> Self {
        match algorithm {
            CompressionAlgorithm::Zlib => Self::Deflate,
            CompressionAlgorithm::Snappy => Self::Snappy,
        }
    }
}

/// What players connect over (BDS `transport`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServerTransport {
    /// UDP at the server's ports. Clients since 1.26.70 do not speak it; tools of ours do.
    RakNet,
    /// WebRTC: HTTP at the server's TCP port, then UDP at a port the players share.
    #[default]
    NetherNet,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfigFile {
    /// Optional base packs and join payloads, overridden by UNASTAR_DATA_DIR.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<PathBuf>,
    pub transport: ServerTransport,
    /// Where the server listens (BDS `server-ip` and `server-port`): over NetherNet that is
    /// HTTP, and the game's UDP ports are on every address of the machine.
    pub bind_address: String,
    /// Where IPv6 players are taken, besides `bind_address` (BDS `server-portv6`); empty
    /// for nowhere.
    pub bind_address_v6: String,
    /// Where players from outside reach the machine, behind a router that passes the ports
    /// on (BDS `server-public-ip`); empty for its own addresses.
    pub public_address: String,
    /// The UDP ports the players share over NetherNet (BDS `server-udp-ports`); empty for
    /// the port of `bind_address`.
    pub udp_ports: String,
    /// Whether clients that look for servers on the local network find this one (BDS
    /// `enable-lan-visibility`): it then listens on the default ports as well.
    pub lan_visibility: bool,
    pub motd: String,
    pub max_players: u32,
    /// No longer used: players receive the view distance they request, up
    /// to `max_chunk_radius` (as BDS caps requests at `view-distance`).
    /// Accepted so older config files still load; a startup warning says it
    /// is ignored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_chunk_radius: Option<i32>,
    /// Largest view distance (chunk radius) granted to a client.
    pub max_chunk_radius: i32,
    /// Default game mode for new players: "survival", "creative", "adventure" or
    /// "spectator". Any other value fails to load.
    pub default_gamemode: crate::entity::components::GameMode,
    /// World difficulty at startup: "peaceful", "easy", "normal" or
    /// "hard" (BDS `server.properties` default: easy). `/difficulty`
    /// changes it while the server runs.
    pub difficulty: crate::world::rules::Difficulty,
    /// Enable Xbox Live authentication (online mode).
    /// Set to false for offline/cracked clients.
    pub online_mode: bool,
    /// Allow legacy/self-signed JWT chains (guest login).
    pub allow_legacy_auth: bool,
    /// Enable encryption handshake.
    pub encryption_enabled: bool,
    /// Require clients to accept advertised resource packs.
    pub require_resource_packs: bool,
    /// The world's name: its folder below `worlds/` (BDS `level-name`).
    pub level_name: String,
    /// Chunks around every player that tick, 4 to 12 (BDS `tick-distance`).
    pub tick_distance: i32,
    /// Minutes after which a player who does nothing is kicked; 0 never (BDS
    /// `player-idle-timeout`).
    pub player_idle_timeout: u32,
    /// Tell clients not to use Vibrant Visuals (BDS
    /// `disable-client-vibrant-visuals`).
    pub disable_client_vibrant_visuals: bool,
    /// Block state numbering on the wire: "hashed" (BDS default) or "sequential".
    pub block_network_ids: crate::registry::block::BlockNetworkIds,
    /// Zero sends uncompressed batches. Levels 1-9 tune Deflate and enable Snappy.
    pub compression_level: u32,
    /// Snappy by default. "zlib" and "deflate" select raw DEFLATE.
    pub compression_algorithm: CompressionAlgorithm,
    /// Bytes from which a batch is compressed (BDS `compression-threshold`).
    pub compression_threshold: u16,
    /// XUIDs of the players granted operator permission (`/tp`, `/summon`)
    /// when they join. Any other entry, a name too, fails to load. Without
    /// `online_mode` no login proves an XUID, so nobody is granted it.
    pub operators: Vec<String>,
    /// What players without a level of their own may do: "member" or "visitor",
    /// who only looks around (BDS `default-player-permission-level`).
    pub default_player_permission_level: PermissionLevel,
    /// Only players in `allowlist.json` may join (BDS `allow-list`);
    /// `/allowlist on|off` changes it while the server runs.
    pub allow_list: bool,
    /// Everybody joins in `default_gamemode`, whatever mode it left in (BDS
    /// `force-gamemode`).
    pub force_gamemode: bool,
    /// Operators may use commands that cheat (BDS `allow-cheats`). Those of the console
    /// always work; `/changesetting` changes it while the server runs.
    pub allow_cheats: bool,
    /// "none", "dropped" (nobody's chat reaches anybody) or "disabled" (only operators
    /// chat) (BDS `chat-restriction`).
    pub chat_restriction: ChatRestriction,
    /// Clients are told to ignore other players when they touch the world (BDS
    /// `disable-player-interaction`; as there, only the client keeps to it).
    pub disable_player_interaction: bool,
    /// Clients are told to show no skins made outside of the game (BDS
    /// `disable-custom-skins`).
    pub disable_custom_skins: bool,
    /// The same for character creator skins (BDS `disable-persona`).
    pub disable_persona: bool,
    /// Whether anybody may join at all (BDS `allow-player-joining`).
    pub allow_player_joining: bool,
}

impl ServerConfigFile {
    pub(crate) fn public_address(&self) -> Result<Option<IpAddr>, &'static str> {
        let text = &self.public_address;
        (!text.is_empty()).then(|| raw_ip(text)).transpose()
    }

    pub(crate) fn udp_ports(&self) -> Result<Option<UdpPorts>, &'static str> {
        let text = &self.udp_ports;
        (!text.is_empty()).then(|| text.parse()).transpose()
    }
}

/// An address without a port or a name; an IPv6 one may be in brackets.
fn raw_ip(text: &str) -> Result<IpAddr, &'static str> {
    let bare = text
        .strip_prefix('[')
        .and_then(|text| text.strip_suffix(']'));
    match (text.parse(), bare.map(str::parse::<std::net::Ipv6Addr>)) {
        (Ok(ip), _) => Ok(ip),
        (_, Some(Ok(ip))) => Ok(ip.into()),
        _ => Err("an IPv4 or IPv6 address without a port"),
    }
}

impl Default for ServerConfigFile {
    fn default() -> Self {
        Self {
            data_dir: None,
            transport: ServerTransport::default(),
            bind_address: "127.0.0.1:19132".into(),
            bind_address_v6: "[::1]:19133".into(),
            public_address: String::new(),
            udp_ports: String::new(),
            lan_visibility: true,
            motd: "Unastar Server".into(),
            max_players: 20,
            default_chunk_radius: None,
            max_chunk_radius: 16,
            default_gamemode: crate::entity::components::GameMode::Survival,
            difficulty: crate::world::rules::Difficulty::Easy,
            online_mode: true,
            allow_legacy_auth: true,
            encryption_enabled: true,
            require_resource_packs: false,
            level_name: "default".into(),
            tick_distance: 6,
            player_idle_timeout: 0,
            disable_client_vibrant_visuals: false,
            block_network_ids: crate::registry::block::BlockNetworkIds::Hashed,
            compression_level: 4,
            compression_algorithm: CompressionAlgorithm::Snappy,
            compression_threshold: 1,
            operators: Vec::new(),
            default_player_permission_level: PermissionLevel::Member,
            allow_list: false,
            force_gamemode: false,
            allow_cheats: true,
            chat_restriction: ChatRestriction::None,
            disable_player_interaction: false,
            disable_custom_skins: false,
            disable_persona: false,
            allow_player_joining: true,
        }
    }
}

/// Saving while the server runs (`crate::server::autosave`). Both values are
/// unastar's own, not BDS's (docs/decisions/0073-autosave-in-budgeted-passes.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AutosaveConfig {
    /// Seconds (of 20 ticks) between the end of one save pass and the start
    /// of the next; 0 turns the periodic save off.
    pub interval_seconds: u32,
    /// Chunks copied for saving per tick at most, except for the last tick of
    /// a pass.
    pub saves_per_tick: u32,
}

impl Default for AutosaveConfig {
    fn default() -> Self {
        Self {
            interval_seconds: 60,
            saves_per_tick: 4,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlayerStorageConfig {
    /// Directory for player data files.
    pub data_dir: PathBuf,
    /// Save player position on disconnect (legacy TOML files).
    pub save_previous_position: bool,
    /// Enable LevelDB-based player persistence.
    pub leveldb_enabled: bool,
    /// Ignored: a player who leaves is always saved, with the next autosave
    /// pass (docs/decisions/0073-autosave-in-budgeted-passes.md).
    pub save_on_disconnect: bool,
}

impl Default for PlayerStorageConfig {
    fn default() -> Self {
        Self {
            data_dir: PathBuf::from("playerdata"),
            save_previous_position: true,
            leveldb_enabled: true,
            save_on_disconnect: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpawnLocation {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub yaw: f32,
    pub pitch: f32,
}

impl SpawnLocation {
    /// Whether every number is one a player can be put at.
    pub fn is_finite(&self) -> bool {
        [self.x, self.y, self.z, self.yaw, self.pitch]
            .iter()
            .all(|n| n.is_finite())
    }
}

impl Default for SpawnLocation {
    fn default() -> Self {
        Self {
            x: 0.5,
            y: 17.0,
            z: 0.5,
            yaw: 0.0,
            pitch: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpawnRule {
    pub name: String,
    pub always_at_location: bool,
    pub previous_position: bool,
    pub location: Option<SpawnLocation>,
}

impl Default for SpawnRule {
    /// Previous position when known, otherwise the generator's spawn (no fixed location).
    fn default() -> Self {
        Self {
            name: "main".into(),
            always_at_location: false,
            previous_position: true,
            location: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlayerDataStore {
    root: PathBuf,
}

impl PlayerDataStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn file_path(&self, uuid: &str) -> PathBuf {
        self.root.join(format!("{uuid}.toml"))
    }

    pub async fn load_last_position(
        &self,
        uuid: &str,
    ) -> Result<Option<PlayerLastPosition>, PlayerDataError> {
        let path = self.file_path(uuid);

        let contents = match tokio::fs::read_to_string(&path).await {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(PlayerDataError::Read { path, source }),
        };

        let state: PlayerLastPosition =
            toml_edit::de::from_str(&contents).map_err(|source| PlayerDataError::Parse {
                path: path.clone(),
                source,
            })?;

        Ok(Some(state))
    }

    pub async fn save_last_position(
        &self,
        uuid: &str,
        state: &PlayerLastPosition,
    ) -> Result<(), PlayerDataError> {
        tokio::fs::create_dir_all(&self.root)
            .await
            .map_err(|source| PlayerDataError::CreateDir {
                path: self.root.clone(),
                source,
            })?;

        let path = self.file_path(uuid);
        let contents =
            toml_edit::ser::to_string_pretty(state).map_err(PlayerDataError::Serialize)?;

        // Replaced in one step: a crash leaves the old file or the new one. Not
        // synced: the tick waits for it when a player leaves, and a join does
        // without a file it cannot read.
        let target = path.clone();
        tokio::task::spawn_blocking(move || {
            crate::storage::level::replace_file_unsynced(&target, contents.as_bytes())
        })
        .await
        .map_err(std::io::Error::other)
        .and_then(|written| written)
        .map_err(|source| PlayerDataError::Write { path, source })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerLastPosition {
    pub dimension: i32,
    pub location: SpawnLocation,
}

impl From<&crate::storage::PlayerData> for PlayerLastPosition {
    fn from(data: &crate::storage::PlayerData) -> Self {
        Self {
            dimension: data.dimension,
            location: SpawnLocation {
                x: data.position[0] as f32,
                y: data.position[1] as f32,
                z: data.position[2] as f32,
                yaw: data.rotation[0],
                pitch: data.rotation[1],
            },
        }
    }
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file `{path}`: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to write default config file `{path}`: {source}")]
    WriteDefault {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse config file `{path}`: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: toml_edit::de::Error,
    },
    /// A value of `server.properties` its key cannot have.
    #[error("`{path}`: `{key}` must be {expected}, not `{value}`")]
    Property {
        path: PathBuf,
        key: String,
        value: String,
        expected: &'static str,
    },
    #[error("{0}")]
    Validation(String),
}

#[derive(Debug, Error)]
pub enum PlayerDataError {
    #[error("failed to create directory `{path}`: {source}")]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to read `{path}`: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse `{path}`: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: toml_edit::de::Error,
    },
    #[error("failed to serialize player data: {0}")]
    Serialize(#[from] toml_edit::ser::Error),
    #[error("failed to write `{path}`: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}
