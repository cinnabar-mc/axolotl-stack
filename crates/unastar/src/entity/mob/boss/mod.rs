//! Bosses: the health bar of any actor with `minecraft:boss` ([`bar`]) and
//! what the wither does besides thinking ([`wither`]; its goals are
//! `mob::ai::wither`, building one is `server::game::wither`).

pub mod bar;
pub mod wither;
