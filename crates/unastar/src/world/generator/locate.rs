//! Finding places in a world without generating them.
//!
//! A [`Finder`] is what a generator knows about any place from its seed alone.
//! [`nearest_biome`] walks on it; the search for structures is each generator's
//! own, because their placement rules are.
//!
//! These searches read noise for thousands of places. They run on their own
//! thread ([`crate::world::search`]), not in a tick, and not on the generation
//! pool either: Java's biome lookup remembers the last answer on a thread, so a
//! search there would change the terrain that thread generates next.

use unastar_noise::structures::locate::ring_around;

use super::{FlatGenerator, VoidGenerator};
use crate::world::chunk::DEFAULT_BIOME_ID;
use crate::world::{ChunkPos, WorldBounds};

/// Blocks between two places looked at for a biome.
///
/// The first of them is 32 blocks west and north of where the search begins, as
/// BDS 1.26.51 answers in its flat world (`command/exec/testdata/
/// bds-command-probe.json`). Further ones follow in square rings, which is ours.
const BIOME_STEP: i32 = 32;
/// Rings of them: as far as Java looks (6,400 blocks).
const BIOME_RINGS: i32 = 200;
/// Blocks between two heights looked at for a biome below the ground.
const CAVE_STEP: usize = 32;
/// Biomes below the ground are looked for below this height.
const CAVE_TOP: i32 = 64;

/// What is asked while a search runs.
pub struct Conditions<'a> {
    /// Whether a chunk with the start of a structure may be the answer.
    pub accept: &'a mut dyn FnMut(ChunkPos) -> bool,
    /// Whether the search should go on.
    pub go_on: &'a dyn Fn() -> bool,
}

/// What a generator knows of a place it has not generated.
pub trait Finder {
    /// Whether this world has any structure called `name`
    /// (`unastar_data::structure_names`; with or without its namespace).
    fn makes(&self, name: &str) -> bool;

    /// The block column of the nearest start of a structure called `name`.
    fn nearest_structure(
        &self,
        name: &str,
        from: (i32, i32),
        conditions: Conditions<'_>,
    ) -> Option<(i32, i32)>;

    /// The native id of the biome at a block.
    fn biome_at(&self, x: i32, y: i32, z: i32) -> u32;

    /// The first free height above the ground.
    fn surface(&self, x: i32, z: i32) -> i32;
}

/// A place with a biome, as `/locate biome` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

/// The nearest place with the biome `id` around the block column `from`, at the
/// surface, or below the ground for a biome that lies there. `heights` are those
/// of the world.
pub fn nearest_biome(
    finder: &dyn Finder,
    id: u32,
    from: (i32, i32),
    (heights, bounds): (std::ops::Range<i32>, WorldBounds),
    go_on: &dyn Fn() -> bool,
) -> Option<Place> {
    let cave = unastar_data::biomes::iter()
        .find(|biome| biome.id == id)?
        .tags
        .iter()
        .any(|tag| tag == "caves");
    // High above the ground every column has the biome of its surface.
    let levels: Vec<i32> = if cave {
        (heights.start + CAVE_STEP as i32 / 2..CAVE_TOP)
            .step_by(CAVE_STEP)
            .collect()
    } else {
        vec![heights.end - 1]
    };
    for ring in 1..=BIOME_RINGS {
        if !go_on() {
            return None;
        }
        for (dx, dz) in ring_around(0, 0, ring) {
            let (x, z) = (
                from.0.saturating_add(dx * BIOME_STEP),
                from.1.saturating_add(dz * BIOME_STEP),
            );
            if !bounds.contains(ChunkPos::new(x >> 4, z >> 4)) {
                continue;
            }
            let found = levels.iter().find(|y| finder.biome_at(x, **y, z) == id);
            if let Some(level) = found {
                let y = if cave { *level } else { finder.surface(x, z) };
                return Some(Place { x, y, z });
            }
        }
    }
    None
}

/// Worlds with one biome and no structures.
macro_rules! plain_finder {
    ($generator:ty) => {
        impl Finder for $generator {
            fn makes(&self, _name: &str) -> bool {
                false
            }

            fn nearest_structure(
                &self,
                _name: &str,
                _from: (i32, i32),
                _conditions: Conditions<'_>,
            ) -> Option<(i32, i32)> {
                None
            }

            fn biome_at(&self, _x: i32, _y: i32, _z: i32) -> u32 {
                DEFAULT_BIOME_ID
            }

            fn surface(&self, _x: i32, _z: i32) -> i32 {
                self.surface_y()
            }
        }
    };
}

plain_finder!(FlatGenerator);
plain_finder!(VoidGenerator);

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Desert beyond x = 300, lush caves under all of it, plains elsewhere.
    struct Halves;

    impl Finder for Halves {
        fn makes(&self, _: &str) -> bool {
            false
        }
        fn nearest_structure(
            &self,
            _: &str,
            _: (i32, i32),
            _: Conditions<'_>,
        ) -> Option<(i32, i32)> {
            None
        }
        fn biome_at(&self, x: i32, y: i32, _: i32) -> u32 {
            let name = match (x > 300, y < 0) {
                (true, true) => "minecraft:lush_caves",
                (true, false) => "minecraft:desert",
                _ => "minecraft:plains",
            };
            unastar_data::biomes::get(name).unwrap().id
        }
        fn surface(&self, x: i32, _: i32) -> i32 {
            x
        }
    }

    fn find(name: &str, bounds: WorldBounds) -> Option<Place> {
        let id = unastar_data::biomes::get(name).unwrap().id;
        nearest_biome(&Halves, id, (0, 0), (-64..320, bounds), &|| true)
    }

    #[test]
    fn a_biome_is_found_at_its_surface_or_in_its_caves() {
        let place = |x, y, z| Some(Place { x, y, z });
        let endless = WorldBounds::Infinite;
        assert_eq!(find("minecraft:plains", endless), place(-32, -32, -32));
        assert_eq!(find("minecraft:desert", endless), place(320, 320, -320));
        assert_eq!(find("minecraft:lush_caves", endless), place(320, -48, -320));
        assert_eq!(find("minecraft:jungle", endless), None);
        let small = WorldBounds::Radius { radius_chunks: 15 };
        assert_eq!(find("minecraft:desert", small), None, "outside the world");
    }

    #[test]
    fn a_biome_search_ends_when_told_to() {
        let asked = Cell::new(0);
        let go_on = || {
            asked.set(asked.get() + 1);
            asked.get() < 5
        };
        let jungle = unastar_data::biomes::get("minecraft:jungle").unwrap().id;
        let all = (-64..320, WorldBounds::Infinite);
        assert_eq!(nearest_biome(&Halves, jungle, (0, 0), all, &go_on), None);
        assert_eq!(asked.get(), 5);
    }
}
