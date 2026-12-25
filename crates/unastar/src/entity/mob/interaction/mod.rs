//! Players acting on mobs: packet ingress and dispatch ([`actions`]) and
//! item interactions ([`interact`]: dyeing, spawn eggs, feeding, authored
//! `minecraft:interact` rows; [`naming`]: names).

pub mod actions;
#[cfg(test)]
mod bds_mooshroom;
pub mod interact;
pub mod naming;
