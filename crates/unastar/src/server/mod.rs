//! Server core - ECS-based game server.

pub mod autosave;
#[cfg(test)]
mod bds_player_relay;
pub mod bds_players;
pub mod broadcast;
pub mod config;
pub mod connect;
pub mod game;
pub mod house_rules;
mod listeners;
mod packs;
pub mod player_view;
pub mod runtime;
pub mod stop_signal;
pub mod timer;
#[cfg(test)]
pub(crate) mod wire_audit;
mod world_seed;

pub use config::ServerConfig;
pub use connect::{JoinWorld, accept_join_sequence, resolve_spawn_location};
pub use game::{GameServer, PlayerSpawnData};
pub use runtime::UnastarServer;
