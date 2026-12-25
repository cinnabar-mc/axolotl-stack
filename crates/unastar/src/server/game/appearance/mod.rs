//! What the other players see a player wear: its held item, off hand and
//! armour ([`equipment`]) and its skin ([`skin`]).
//!
//! Viewers are shown the server's inventory and a skin the server checked,
//! never a client's own description of either (decision 0096).

pub mod equipment;
pub mod skin;
