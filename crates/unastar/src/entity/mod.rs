//! Entity system for Unastar.
//!
//! Provides ECS components, systems, and bundles for Minecraft entities.
//! This includes players, mobs, items, projectiles, and other game entities.
//!
//! - [`dragon`]: the ender dragon.
//! - [`effects`]: status effects on mobs and players.
//! - [`definition`]: the generic behaviour-pack definition layer (component
//!   kinds, the definition stack, bound events, families, flags, properties,
//!   attributes and actor metadata).
//! - [`mob`]: behaviour-pack driven living mobs built on that layer.
//! - [`painting`]: pictures on walls.
//! - [`player_life`]: player damage, death and respawn.
//! - [`projectile`]: thrown projectile actors (the egg).
//! - [`riding`]: actors sitting on mobs.
//! - [`vehicle`]: boats and minecarts.

#[cfg(test)]
mod bds_send_range;
pub mod births;
pub mod bundles;
pub mod components;
pub mod cushion;
pub mod definition;
pub mod dragon;
pub mod effects;
pub mod end_crystal;
pub mod evocation_fang;
pub mod geometry;
pub(crate) mod goal_selector;
pub mod guardian_ghost;
pub mod item_drop;
pub mod loose_harm;
pub mod mob;
pub(crate) mod navigation;
pub mod painting;
pub mod player_life;
pub mod projectile;
pub mod riding;
pub mod send_range;
pub(crate) mod solid;
pub mod spawning;
pub mod systems;
pub mod vehicle;
pub mod wire_type;
pub mod xp_orb;

pub use bundles::*;
pub use components::*;
pub use definition::metadata::EntityMetadata;
pub use item_drop::{EntityRandom, PLAYER_EYE_HEIGHT, spawn_item_drop};
