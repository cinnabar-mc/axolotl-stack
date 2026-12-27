//! Persistence layer for world and player data.
//!
//! Provides trait-based storage with static dispatch:
//! - `WorldProvider` - chunk persistence
//! - `PlayerProvider` - player data persistence
//!
//! Implementations:
//! - LevelDB (default) - Bedrock's key layout and table format; loads worlds BDS
//!   saved and saves sub-chunks as BDS does, block names and states in every
//!   palette (`world::chunk`), so BDS worlds can be served in place
//! - BlazeDB - high-performance with spatial indexing

pub mod bds_players;
mod bds_structures;
pub(crate) mod defined;
pub(crate) mod keys;
mod provider;

// LevelDB implementations
mod leveldb;
mod leveldb_player;
mod leveldb_world;

// BlazeDB implementation
pub mod blazedb;
pub mod cache;
pub mod morton;

// level.dat and the world database's level records
pub mod level;
// The world's maps
pub mod maps;

pub use blazedb::BlazeDBProvider;
pub use keys::*;
#[cfg(test)]
pub(crate) use leveldb::logged_writes;
pub use leveldb_player::LevelDBPlayerProvider;
pub use leveldb_world::LevelDBWorldProvider;
pub use provider::*;
