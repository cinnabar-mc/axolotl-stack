//! Server status (MOTD) advertised to NetherNet clients.
//!
//! Mirrors gophertunnel's `ServerStatusProvider`: the listener asks the
//! provider for a fresh [`ServerStatus`] every `status_refresh` interval and
//! whenever a player joins or leaves.

#[cfg(any(feature = "discovery", feature = "endpoint"))]
use crate::valentine::{GAME_VERSION, PROTOCOL_VERSION};

/// Game mode shown in the server list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusGameMode {
    /// Survival mode (game type `0`).
    #[default]
    Survival,
    /// Creative mode (game type `1`).
    Creative,
    /// Adventure mode (game type `2`).
    Adventure,
    /// Spectator mode (game type `6`).
    Spectator,
}

impl StatusGameMode {
    #[cfg(any(feature = "discovery", feature = "endpoint"))]
    fn id(self) -> i32 {
        match self {
            Self::Survival => 0,
            Self::Creative => 1,
            Self::Adventure => 2,
            Self::Spectator => 6,
        }
    }
}

/// What the server list shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerStatus {
    /// Primary MOTD line.
    pub server_name: String,
    /// Secondary line (world/level name).
    pub sub_name: String,
    /// Players currently online.
    pub player_count: usize,
    /// Zero is advertised as `player_count + 1` (gophertunnel behaviour).
    pub max_players: usize,
    /// Game mode shown next to the server entry.
    pub game_mode: StatusGameMode,
}

impl ServerStatus {
    #[cfg(any(feature = "discovery", feature = "endpoint"))]
    fn advertised_max(&self) -> usize {
        if self.max_players == 0 {
            self.player_count + 1
        } else {
            self.max_players
        }
    }

    /// What the NetherNet endpoint answers to `GET /v1/join`.
    #[cfg(feature = "endpoint")]
    pub fn endpoint_status(&self) -> tokio_nethernet::endpoint::Status {
        let number = |count: usize| i64::try_from(count).unwrap_or(i64::MAX);
        tokio_nethernet::endpoint::Status {
            server_name: self.server_name.clone(),
            protocol: PROTOCOL_VERSION.into(),
            version: GAME_VERSION.to_string(),
            level_name: self.sub_name.clone(),
            player_count: number(self.player_count),
            max_player_count: number(self.advertised_max()),
            game_type: self.game_mode.id().into(),
        }
    }

    /// NetherNet LAN discovery data.
    #[cfg(feature = "discovery")]
    pub fn lan_server_data(&self) -> tokio_nethernet::discovery::ServerData {
        let mut data = tokio_nethernet::discovery::ServerData::builder()
            .name(self.server_name.clone())
            .level(self.sub_name.clone())
            .players(
                i32::try_from(self.player_count).unwrap_or(i32::MAX),
                i32::try_from(self.advertised_max()).unwrap_or(i32::MAX),
            )
            .game_type(self.game_mode.id())
            .build();
        data.protocol = PROTOCOL_VERSION;
        data.version = GAME_VERSION.to_string();
        data
    }
}

/// Supplies the advertised status.
pub trait StatusProvider: Send + Sync {
    /// `player_count` and `max_players` are the listener's live numbers.
    fn status(&self, player_count: usize, max_players: usize) -> ServerStatus;
}

/// A fixed name and sub-name with live player counts
/// (gophertunnel `NewStatusProvider`).
#[derive(Debug, Clone)]
pub struct StaticStatus {
    /// Primary MOTD line.
    pub server_name: String,
    /// Secondary line (world/level name).
    pub sub_name: String,
    /// Advertised game mode.
    pub game_mode: StatusGameMode,
}

impl StaticStatus {
    /// A status with the given name lines in survival mode.
    pub fn new(server_name: impl Into<String>, sub_name: impl Into<String>) -> Self {
        Self {
            server_name: server_name.into(),
            sub_name: sub_name.into(),
            game_mode: StatusGameMode::Survival,
        }
    }
}

impl StatusProvider for StaticStatus {
    fn status(&self, player_count: usize, max_players: usize) -> ServerStatus {
        ServerStatus {
            server_name: self.server_name.clone(),
            sub_name: self.sub_name.clone(),
            player_count,
            max_players,
            game_mode: self.game_mode,
        }
    }
}

#[cfg(all(test, any(feature = "endpoint", feature = "discovery")))]
mod tests {
    use super::*;

    #[test]
    fn unlimited_max_advertises_one_free_place() {
        assert_eq!(
            StaticStatus::new("Test", "Jolyne")
                .status(3, 0)
                .advertised_max(),
            4
        );
    }

    #[cfg(feature = "discovery")]
    #[test]
    fn lan_server_data_carries_names_counts_and_version() {
        let data = StaticStatus::new("LAN", "World")
            .status(2, 8)
            .lan_server_data();
        assert_eq!(data.server_name, "LAN");
        assert_eq!(data.level_name, "World");
        assert_eq!((data.player_count, data.max_player_count), (2, 8));
        assert_eq!(data.protocol, PROTOCOL_VERSION);
        assert_eq!(data.version, GAME_VERSION);
        let decoded = tokio_nethernet::discovery::ServerData::decode(&data.encode()).unwrap();
        assert_eq!(decoded.server_name, "LAN");
    }
}
