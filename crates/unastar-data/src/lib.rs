//! Generated game data for Minecraft Bedrock.
//!
//! Native open-data families use datagen/codegen. Pack-derived actor and biome
//! families are generated from the pinned submodules into `OUT_DIR` at build
//! time, embedded, and decoded once at startup. Only their hashes and counts
//! are committed, never EULA-derived per-entry Rust or KDL.

pub mod actor_components;
pub mod actor_definitions;
pub mod actor_identifiers;
pub mod actor_picks;
pub mod actor_wire;
pub mod added;
pub mod armour;
pub mod armour_causes;
pub mod bds_packets;
pub mod biomes;
pub mod block_names;
pub mod block_picks;
pub mod block_updates;
pub mod block_upgrade;
pub mod blocks;
pub mod commands;
pub mod creative;
pub mod dimensions;
pub mod enchantable;
pub mod equipment;
pub mod fire;
pub mod fireworks;
pub mod fuel;
pub mod game_rules;
pub mod give;
pub mod help;
pub mod infested;
pub mod item_blocks;
pub mod item_components;
pub mod item_identity;
pub mod items;
pub mod lang;
pub mod legacy_names;
pub mod light;
pub mod liquids;
pub mod loot;
pub mod map_colors;
pub mod melee;
pub mod motion;
pub mod pack_manifest;
pub mod pack_stack;
pub mod paintings;
pub mod pick_names;
pub mod pistons;
pub mod pmmp;
pub mod recipes;
pub mod redstone;
pub mod shapes;
pub mod source;
pub mod spawn_rules;
pub mod stations;
pub mod structure_names;
pub mod structure_spawns;
pub mod trades;
pub mod types;
pub mod utility_blocks;

pub use pmmp::*;
pub use source::*;
pub use types::*;
