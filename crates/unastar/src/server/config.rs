//! Server configuration.

use crate::command::exec::PermissionLevel;
use crate::entity::components::GameMode;
use crate::protection::Protection;
use crate::server::house_rules::HouseRules;
use crate::world::WorldConfig;
use std::path::PathBuf;

/// Server configuration options.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Bind address (e.g., "0.0.0.0:19132").
    pub bind_address: String,
    /// Server name shown in server list.
    pub motd: String,
    /// Maximum players allowed.
    pub max_players: u32,
    /// Largest chunk radius granted: a client receives the view distance it
    /// requests, up to this.
    pub max_chunk_radius: i32,
    /// Default game mode for new players.
    pub default_gamemode: GameMode,
    /// World difficulty at startup.
    pub difficulty: crate::world::rules::Difficulty,
    /// Block state numbering on the wire (`StartGame.block_network_ids_are_hashes`).
    pub block_network_ids: crate::registry::block::BlockNetworkIds,
    /// Outbound batch codec, which can be off despite the negotiated algorithm.
    pub batch_compression: jolyne::proto::batch::BatchCompression,
    /// What of the register of glitches and anticheat checks is open.
    pub protection: Protection,
    /// XUIDs of the players given operator permission on join.
    pub operators: Vec<String>,
    /// The level of players without one of their own, never operator (BDS
    /// `default-player-permission-level`).
    pub default_player_permission_level: PermissionLevel,
    /// Whether players are authenticated with Xbox Live (`/allowlist on`
    /// refuses without it, like BDS).
    pub online_mode: bool,
    /// Whether only allowlisted players may join (BDS `allow-list`).
    pub allow_list: bool,
    /// The world's name (BDS `level-name`).
    pub level_name: String,
    /// Minutes after which a player who does nothing is kicked; 0 never.
    pub player_idle_timeout: u32,
    /// What the owner forbids or forces.
    pub house: HouseRules,
    /// Simulation distance in chunks (BDS `tick-distance`).
    /// Chunks within this range of ANY player get random ticks and entity updates.
    /// Independent of the view distance a client is granted.
    pub simulation_distance: i32,
    /// Number of ticks to wait before unloading a chunk with no viewers.
    /// Default is 100 (5 seconds at 20 TPS).
    pub chunk_unload_ticks: u32,
    /// Local terrain inputs. Omit both to use the environment.
    pub java_data_dir: Option<PathBuf>,
    pub java_server_jar: Option<PathBuf>,
    /// World configuration (generator, bounds, dimension).
    pub world: WorldConfig,
    /// Starts every random source of the tick from this seed, for benchmarks; from entropy
    /// without one.
    pub bench_seed: Option<u64>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind_address: "127.0.0.1:19132".into(),
            motd: "Unastar Server".into(),
            max_players: 20,
            max_chunk_radius: 16,
            default_gamemode: GameMode::Survival,
            difficulty: crate::world::rules::Difficulty::Easy,
            block_network_ids: crate::registry::block::BlockNetworkIds::Hashed,
            batch_compression: jolyne::config::CompressionConfig::default().algorithm,
            protection: Protection::default(),
            operators: Vec::new(),
            default_player_permission_level: PermissionLevel::Member,
            online_mode: false,
            allow_list: false,
            level_name: "default".into(),
            player_idle_timeout: 0,
            house: HouseRules::default(),
            simulation_distance: 6,  // 2 more than default view
            chunk_unload_ticks: 100, // 5 second grace period
            java_data_dir: None,
            java_server_jar: None,
            world: WorldConfig::default(),
            bench_seed: None,
        }
    }
}
