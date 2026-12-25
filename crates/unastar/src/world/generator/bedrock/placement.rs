//! Where BDS starts the structures of the Nether and the End.
//!
//! One start per cell of a grid, drawn from the cell's own random. All 212
//! places `/locate` named at seed 12345 fit
//! (`tests/fixtures/bds_1_26_51_seed_12345_structures.json`).

use super::rng::BedrockRandom;

struct Grid {
    /// Chunks per cell, and how many of them a start may lie in.
    spacing: i32,
    range: i32,
    salt: u32,
    /// The mean of two draws in place of one.
    triangular: bool,
}

const COMPLEXES: Grid = Grid {
    spacing: 30,
    range: 26,
    salt: 30_084_232,
    triangular: false,
};
const PORTALS: Grid = Grid {
    spacing: 25,
    range: 15,
    salt: 40_552_231,
    triangular: false,
};
const CITIES: Grid = Grid {
    spacing: 20,
    range: 9,
    salt: 10_387_313,
    triangular: true,
};

impl Grid {
    /// The cell's random after the place was drawn, if that is this chunk.
    fn starts(&self, seed: i64, x: i32, z: i32) -> Option<BedrockRandom> {
        let (cell_x, cell_z) = (x.div_euclid(self.spacing), z.div_euclid(self.spacing));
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
        let here = (x.rem_euclid(self.spacing), z.rem_euclid(self.spacing));
        (place == here).then_some(rng)
    }
}

/// The structure of Java's set `set` that may start in a chunk.
pub(super) fn structure(seed: i64, set: &str, x: i32, z: i32) -> Option<&'static str> {
    match set {
        "minecraft:nether_complexes" => {
            let mut rng = COMPLEXES.starts(seed, x, z)?;
            Some(if rng.next_int(6) < 2 {
                "minecraft:fortress"
            } else {
                "minecraft:bastion_remnant"
            })
        }
        "minecraft:ruined_portals" => {
            PORTALS.starts(seed, x, z)?;
            Some("minecraft:ruined_portal_nether")
        }
        "minecraft:end_cities" => {
            CITIES.starts(seed, x, z)?;
            Some("minecraft:end_city")
        }
        // The packs place the Nether's fossils.
        _ => None,
    }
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
                assert_eq!(
                    structure(12345, &format!("minecraft:{set}"), chunk(0), chunk(1)),
                    Some(format!("minecraft:{name}").as_str()),
                    "{key} at {place}"
                );
                places += 1;
            }
        }
        assert_eq!(places, 212);
    }
}
