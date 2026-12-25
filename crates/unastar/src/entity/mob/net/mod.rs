//! What clients see of mobs: replication to viewers ([`network`]), level
//! sounds and events ([`sound`]) and the ambient sound event name
//! ([`ambient`]), and small signs ([`flair`]).

pub mod ambient;
#[cfg(test)]
mod bds_replication;
pub mod flair;
pub mod network;
pub mod sound;
