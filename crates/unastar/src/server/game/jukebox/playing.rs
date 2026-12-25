//! Which jukeboxes play, for the mobs that dance to them.
//!
//! BDS says nothing when a disc ends (see the parent module), so a disc plays
//! for its length. The lengths are the Minecraft Wiki's, to the second; no
//! data BDS ships has them.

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
        .filter_map(|(block, jukebox)| {
            let record = jukebox.record.as_ref()?;
            let (_, seconds) = SECONDS.iter().find(|(disc, _)| *disc == record.item_id())?;
            (jukebox.ticks_playing <= seconds * 20).then_some(Playing {
                block: *block,
                started: jukebox.ticks_playing == 1,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every disc a jukebox takes has a length.
    #[test]
    fn every_disc_ends() {
        for (disc, _) in super::super::DESCRIPTIONS {
            assert!(SECONDS.iter().any(|(name, _)| *name == disc), "{disc}");
        }
    }
}
