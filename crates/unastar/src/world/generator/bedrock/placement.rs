//! Where BDS starts the structures of the Nether and the End.
//!
//! One start per cell of a grid, drawn from the cell's own random. All 212
//! places `/locate` named at seed 12345 fit
//! (`tests/fixtures/bds_1_26_51_seed_12345_structures.json`).

use unastar_noise::features::random::PieceRandom;
use unastar_noise::structures::start::Placed;

use super::JavaDimension;
use super::rng::BedrockRandom;
use crate::world::ChunkPos;

pub(super) struct Grid {
    /// Java's set of what starts in it.
    pub(super) set: &'static str,
    /// Chunks per cell, and how many of them a start may lie in.
    pub(super) spacing: i32,
    range: i32,
    salt: u32,
    /// The mean of two draws in place of one.
    triangular: bool,
}

static COMPLEXES: Grid = Grid {
    set: "minecraft:nether_complexes",
    spacing: 30,
    range: 26,
    salt: 30_084_232,
    triangular: false,
};
static PORTALS: Grid = Grid {
    set: "minecraft:ruined_portals",
    spacing: 25,
    range: 15,
    salt: 40_552_231,
    triangular: false,
};
static CITIES: Grid = Grid {
    set: "minecraft:end_cities",
    spacing: 20,
    range: 9,
    salt: 10_387_313,
    triangular: true,
};

/// The grid of the structure `name` in `dimension`, and its name there.
pub(super) fn grid_of(
    dimension: JavaDimension,
    name: &str,
) -> Option<(&'static Grid, &'static str)> {
    match (dimension, name) {
        (JavaDimension::Nether, "minecraft:fortress") => Some((&COMPLEXES, "minecraft:fortress")),
        (JavaDimension::Nether, "minecraft:bastion_remnant") => {
            Some((&COMPLEXES, "minecraft:bastion_remnant"))
        }
        (JavaDimension::Nether, "minecraft:ruined_portal_nether") => {
            Some((&PORTALS, "minecraft:ruined_portal_nether"))
        }
        (JavaDimension::End, "minecraft:end_city") => Some((&CITIES, "minecraft:end_city")),
        _ => None,
    }
}

impl Grid {
    /// The chunk drawn in the cell (`cell_x`, `cell_z`).
    pub(super) fn start(&self, seed: i64, cell_x: i32, cell_z: i32) -> ChunkPos {
        let ((x, z), _) = self.draw(seed, cell_x, cell_z);
        ChunkPos::new(cell_x * self.spacing + x, cell_z * self.spacing + z)
    }

    /// The cell's random after the place was drawn, if that is this chunk.
    fn starts(&self, seed: i64, x: i32, z: i32) -> Option<BedrockRandom> {
        let (cell_x, cell_z) = (x.div_euclid(self.spacing), z.div_euclid(self.spacing));
        let (place, rng) = self.draw(seed, cell_x, cell_z);
        let here = (x.rem_euclid(self.spacing), z.rem_euclid(self.spacing));
        (place == here).then_some(rng)
    }

    /// The place drawn in a cell, in chunks from its corner, and the random after it.
    fn draw(&self, seed: i64, cell_x: i32, cell_z: i32) -> ((i32, i32), BedrockRandom) {
        let mixed = i64::from(cell_x)
            .wrapping_mul(341_873_128_712)
            .wrapping_add(i64::from(cell_z).wrapping_mul(132_897_987_541));
        let mut rng = BedrockRandom::new(
            (mixed as u32)
                .wrapping_add(super::level_seed(seed))
                .wrapping_add(self.salt),
        );
        let mut draw = || {
            if self.triangular {
                (rng.next_int(self.range) + rng.next_int(self.range)) / 2
            } else {
                rng.next_int(self.range)
            }
        };
        let place = (draw(), draw());
        (place, rng)
    }
}

/// BDS's random behind the pieces of a structure: the one that chose its place,
/// read on.
struct Pieces(BedrockRandom);

impl PieceRandom for Pieces {
    fn next_int_bounded(&mut self, bound: i32) -> i32 {
        self.0.next_int(bound)
    }

    fn next_bool(&mut self) -> bool {
        self.0.next_bool()
    }

    fn next_int(&mut self) -> i32 {
        self.0.next_non_negative_int()
    }

    fn seeded(&self, seed: i32) -> Box<dyn PieceRandom> {
        Box::new(Self(BedrockRandom::new(seed as u32)))
    }
}

/// What starts in a chunk from Java's structure set `set`.
///
/// The end city with a ship at (1032, 1400) of seed 12345 is BDS's in every one
/// of its 39,131 blocks this way. A city's rotation has a random of its own.
/// The fortress at (288, -240) has BDS's 147 pieces, spawners, chests and rubble.
/// A bastion's random goes on with its rotation and its kind, so it starts as
/// BDS's do; the biome at the corner of its chunk decides whether one stands there
/// (all 137 answers of `/locate`). How BDS joins the further pieces is not known:
/// they follow Java.
pub(super) fn structure(seed: i64, set: &str, x: i32, z: i32) -> Option<Placed> {
    let (mut quarter_turns, mut first) = (0, 0);
    let (structure, random) = match set {
        "minecraft:nether_complexes" => {
            let mut rng = COMPLEXES.starts(seed, x, z)?;
            if rng.next_int(6) < 2 {
                ("minecraft:fortress", rng)
            } else {
                quarter_turns = rng.next_int(4) as usize;
                // Housing, hoglin stable, treasure, bridge: counted from the end.
                first = 3 - rng.next_int(4) as usize;
                ("minecraft:bastion_remnant", rng)
            }
        }
        "minecraft:ruined_portals" => (
            "minecraft:ruined_portal_nether",
            PORTALS.starts(seed, x, z)?,
        ),
        "minecraft:end_cities" => {
            let rng = CITIES.starts(seed, x, z)?;
            let rotation = x.wrapping_add(z.wrapping_mul(10_387_313));
            quarter_turns = BedrockRandom::new(rotation as u32).next_int(4) as usize;
            ("minecraft:end_city", rng)
        }
        // The packs place the Nether's fossils.
        _ => return None,
    };
    Some(Placed {
        structure,
        random: Box::new(Pieces(random)),
        quarter_turns,
        first,
        biome_at_corner: structure == "minecraft:bastion_remnant",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_place_bds_names_starts_its_structure() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/bds_1_26_51_seed_12345_structures.json"
        )))
        .unwrap();
        let mut places = 0;
        for (key, set, name) in [
            ("fortress", "nether_complexes", "fortress"),
            ("bastion_remnant", "nether_complexes", "bastion_remnant"),
            ("ruined_portal", "ruined_portals", "ruined_portal_nether"),
            ("end_city", "end_cities", "end_city"),
        ] {
            for place in fixture[key]["found"].as_array().unwrap() {
                let chunk = |axis: usize| place[axis].as_i64().unwrap() as i32 >> 4;
                let start = structure(12345, &format!("minecraft:{set}"), chunk(0), chunk(1));
                let started = start.map(|start| start.structure);
                assert_eq!(
                    started,
                    Some(format!("minecraft:{name}").as_str()),
                    "{place}"
                );
                places += 1;
            }
        }
        assert_eq!(places, 212);
    }

    /// Rotation and kind of the four bastions in
    /// `bds_1_26_51_seed_12345_bastion_*.json`.
    #[test]
    fn the_captured_bastions_have_their_rotation_and_kind() {
        for ((x, z), quarter_turns, first) in [
            ((-35, 1), 3, 0),
            ((24, 60), 2, 1),
            ((-20, -27), 2, 2),
            ((-23, -69), 0, 3),
        ] {
            let start = structure(12345, "minecraft:nether_complexes", x, z).unwrap();
            assert_eq!(start.structure, "minecraft:bastion_remnant");
            assert_eq!((start.quarter_turns, start.first), (quarter_turns, first));
        }
    }
}
