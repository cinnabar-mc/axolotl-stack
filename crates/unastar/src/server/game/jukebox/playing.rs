//! Which jukeboxes play, how long each disc does and what a comparator reads.
//!
//! BDS says nothing when a disc ends (see the parent module), but a hopper takes
//! disc 11 a second after its length (`technical/order_rest.json`): every disc
//! ends a second after its length here. The lengths are the Minecraft Wiki's, to
//! the second, and so are the readings; no data BDS ships has them.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::Jukeboxes;

/// Each disc's length in seconds.
const SECONDS: [(&str, u64); 22] = [
    ("minecraft:music_disc_11", 71),
    ("minecraft:music_disc_13", 178),
    ("minecraft:music_disc_5", 178),
    ("minecraft:music_disc_blocks", 345),
    ("minecraft:music_disc_bounce", 234),
    ("minecraft:music_disc_cat", 185),
    ("minecraft:music_disc_chirp", 185),
    ("minecraft:music_disc_creator", 176),
    ("minecraft:music_disc_creator_music_box", 73),
    ("minecraft:music_disc_far", 174),
    ("minecraft:music_disc_lava_chicken", 135),
    ("minecraft:music_disc_mall", 197),
    ("minecraft:music_disc_mellohi", 96),
    ("minecraft:music_disc_otherside", 195),
    ("minecraft:music_disc_pigstep", 148),
    ("minecraft:music_disc_precipice", 299),
    ("minecraft:music_disc_relic", 219),
    ("minecraft:music_disc_stal", 150),
    ("minecraft:music_disc_strad", 188),
    ("minecraft:music_disc_tears", 175),
    ("minecraft:music_disc_wait", 237),
    ("minecraft:music_disc_ward", 251),
];

/// Ticks a disc's end comes after its length.
const REST: u64 = 20;

/// What a comparator reads for each disc.
const SIGNALS: [(&str, u8); 22] = [
    ("minecraft:music_disc_13", 1),
    ("minecraft:music_disc_cat", 2),
    ("minecraft:music_disc_blocks", 3),
    ("minecraft:music_disc_chirp", 4),
    ("minecraft:music_disc_far", 5),
    ("minecraft:music_disc_mall", 6),
    ("minecraft:music_disc_mellohi", 7),
    ("minecraft:music_disc_stal", 8),
    ("minecraft:music_disc_bounce", 8),
    ("minecraft:music_disc_strad", 9),
    ("minecraft:music_disc_lava_chicken", 9),
    ("minecraft:music_disc_ward", 10),
    ("minecraft:music_disc_tears", 10),
    ("minecraft:music_disc_11", 11),
    ("minecraft:music_disc_creator_music_box", 11),
    ("minecraft:music_disc_wait", 12),
    ("minecraft:music_disc_creator", 12),
    ("minecraft:music_disc_pigstep", 13),
    ("minecraft:music_disc_precipice", 13),
    ("minecraft:music_disc_otherside", 14),
    ("minecraft:music_disc_relic", 14),
    ("minecraft:music_disc_5", 15),
];

fn of<T: Copy>(table: &[(&str, T)], item: &str) -> Option<T> {
    let (_, value) = table.iter().find(|(disc, _)| *disc == item)?;
    Some(*value)
}

/// Ticks from when `disc` goes into a jukebox until it has ended.
pub(super) fn length(disc: &str) -> Option<u64> {
    of(&SECONDS, disc).map(|seconds| seconds * 20 + REST)
}

/// What a comparator reads from a jukebox with `disc`.
pub(super) fn signal(disc: &str) -> u8 {
    of(&SIGNALS, disc).unwrap_or(0)
}

/// A jukebox whose disc has not ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Playing {
    pub block: IVec3,
    /// The disc went in this tick.
    pub started: bool,
}

impl Playing {
    pub(crate) fn centre(&self) -> DVec3 {
        self.block.as_dvec3() + DVec3::splat(0.5)
    }
}

/// The jukeboxes that play. Ask after `tick_jukeboxes`, which counts a disc's
/// first tick.
pub(crate) fn playing(world: &World) -> Vec<Playing> {
    let Some(jukeboxes) = world.get_resource::<Jukeboxes>() else {
        return Vec::new();
    };
    jukeboxes
        .live
        .iter()
        .filter(|(_, jukebox)| jukebox.plays())
        .map(|(block, jukebox)| Playing {
            block: *block,
            started: jukebox.ticks_playing == 1,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every disc a jukebox takes has a length and a reading.
    #[test]
    fn every_disc_ends_and_is_read() {
        for (disc, _) in super::super::DESCRIPTIONS {
            assert!(length(disc).is_some(), "{disc}");
            assert!((1..=15).contains(&signal(disc)), "{disc}");
        }
    }
}
