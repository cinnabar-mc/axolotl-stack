//! Where BDS starts the structures of the Nether and the End.
//!
//! One start per cell of a grid, drawn from the cell's own random. All 212
//! places `/locate` named at seed 12345 fit
//! (`tests/fixtures/bds_1_26_51_seed_12345_structures.json`).

use unastar_noise::features::random::PieceRandom;
use unastar_noise::structures::locate::ring_around;
use unastar_noise::structures::start::{BiomeRule, Placed};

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

    fn copied(&self) -> Box<dyn PieceRandom> {
        Box::new(Self(self.0.clone()))
    }

    fn next_float(&mut self) -> f32 {
        self.0.next_double() as f32
    }

    fn loot_seed(&mut self) -> i64 {
        self.0.next_non_negative_int().into()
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
        biomes: if structure == "minecraft:bastion_remnant" {
            BiomeRule::Corner
        } else {
            BiomeRule::Start
        },
    })
}

/// The chance of a mineshaft in a chunk, far enough out.
const MINESHAFTS: f64 = 0.004;
/// Chunks from the middle of the world from which on every drawn mineshaft is built.
const MINESHAFTS_THIN_OUT: i32 = 80;

/// The villages' grid. Which of its places have a village, their biome says.
static VILLAGES: Grid = Grid {
    set: "minecraft:villages",
    spacing: 34,
    range: 26,
    salt: 10_387_312,
    triangular: true,
};

/// The outposts' grid. Which of its places have one, their biome says.
static OUTPOSTS: Grid = Grid {
    set: "minecraft:pillager_outposts",
    spacing: 80,
    range: 56,
    salt: 165_745_296,
    triangular: true,
};

/// Temples, igloos and huts have one grid. The biome says which of them it is.
static TEMPLES: Grid = Grid {
    set: "minecraft:desert_pyramids",
    spacing: 32,
    range: 24,
    salt: 14_357_617,
    triangular: false,
};

static TREASURES: Grid = Grid {
    set: "minecraft:buried_treasures",
    spacing: 4,
    range: 2,
    salt: 16_842_397,
    triangular: true,
};

/// The structures of the Overworld BDS builds in code that have a grid: Java's set, its
/// name for them, and the grid. Which of its places have one, their biome says.
const ON_GRIDS: [(&str, &str, &Grid); 5] = [
    (
        "minecraft:pillager_outposts",
        "minecraft:pillager_outpost",
        &OUTPOSTS,
    ),
    (
        "minecraft:desert_pyramids",
        "minecraft:desert_pyramid",
        &TEMPLES,
    ),
    (
        "minecraft:jungle_temples",
        "minecraft:jungle_pyramid",
        &TEMPLES,
    ),
    ("minecraft:swamp_huts", "minecraft:swamp_hut", &TEMPLES),
    (
        "minecraft:buried_treasures",
        "minecraft:buried_treasure",
        &TREASURES,
    ),
];

/// The grid of a structure of the Overworld BDS builds in code.
pub(super) fn overworld_grid(name: &str) -> Option<&'static Grid> {
    let known = ON_GRIDS.iter().find(|(_, structure, _)| *structure == name);
    known.map(|(.., grid)| *grid)
}

/// Chunks per cell of the strongholds' own grid.
const STRONGHOLDS: i32 = 200;
/// How many strongholds lie below the villages around the middle of the world.
const BELOW_VILLAGES: usize = 3;
/// Places tried for each of them. The nine of three seeds took 26 at most.
const TRIES: i32 = 1_000;

/// The strongholds below villages: from the middle of the world out, an eighth of a
/// turn and 4 chunks further with every try, until there is a village within 8
/// chunks; `village` says whether one of the grid's places has one.
///
/// Eight of the nine at seeds 12345, 987654321 and -7 are BDS's. The ninth has a
/// place on its way (chunk (87, -14) of seed -7) whose biome suits ours and not BDS's.
pub(super) fn strongholds_below_villages(
    seed: i64,
    village: &dyn Fn(ChunkPos) -> bool,
) -> Vec<ChunkPos> {
    let turn = std::f64::consts::TAU;
    let mut rng = BedrockRandom::new(super::level_seed(seed));
    let mut angle = turn * rng.next_double();
    let mut distance = 40 + rng.next_int(16);
    let mut found = Vec::new();
    for _ in 0..TRIES {
        if found.len() == BELOW_VILLAGES {
            break;
        }
        let at = |part: f64| (part * f64::from(distance)).floor() as i32;
        let (x, z) = (at(angle.cos()), at(angle.sin()));
        let near = (x - 8..x + 8)
            .flat_map(|x| (z - 8..z + 8).map(move |z| (x, z)))
            .filter(|&(x, z)| VILLAGES.starts(seed, x, z).is_some())
            .map(|(x, z)| ChunkPos::new(x, z))
            .find(|&at| village(at));
        if let Some(at) = near {
            found.push(at);
            angle += turn * 0.3;
            distance += 8;
        } else {
            angle += turn / 8.0;
            distance += 4;
        }
    }
    found
}

/// The stronghold of a cell of their own grid, if it has one.
pub(super) fn stronghold_of_cell(seed: i64, cell_x: i32, cell_z: i32) -> Option<ChunkPos> {
    let middle = |cell: i32| i64::from(cell * STRONGHOLDS + STRONGHOLDS / 2);
    let mixed = (middle(cell_x).wrapping_mul(784_295_783_249))
        .wrapping_add(middle(cell_z).wrapping_mul(827_828_252_345));
    let mut rng = BedrockRandom::new(
        (mixed as u32)
            .wrapping_add(super::level_seed(seed))
            .wrapping_add(97_858_791),
    );
    let mut place = |cell: i32| cell * STRONGHOLDS + STRONGHOLDS / 4 + rng.next_int(100);
    let at = ChunkPos::new(place(cell_x), place(cell_z));
    (rng.next_double() < 0.25).then_some(at)
}

/// The stronghold nearest to a block column, of those `below_villages` and the grid's.
///
/// BDS's answer to `/locate` for 143 of the 153 questions at three seeds; what it does
/// for the other ten is not known.
pub(super) fn nearest_stronghold(
    seed: i64,
    below_villages: &[ChunkPos],
    from: (i32, i32),
    accept: &mut dyn FnMut(ChunkPos) -> bool,
    go_on: &dyn Fn() -> bool,
) -> Option<ChunkPos> {
    const CELLS: i32 = 40;
    let away = |at: ChunkPos| {
        let (x, z) = (at.x * 16 + 2 - from.0, at.z * 16 + 2 - from.1);
        i64::from(x).pow(2) + i64::from(z).pow(2)
    };
    let mut best: Option<(i64, ChunkPos)> = None;
    let mut consider = |at: ChunkPos, best: &mut Option<(i64, ChunkPos)>| {
        if best.is_none_or(|(least, _)| away(at) < least) && accept(at) {
            *best = Some((away(at), at));
        }
    };
    for &at in below_villages {
        consider(at, &mut best);
    }
    let cell = |block: i32| (block >> 4).div_euclid(STRONGHOLDS);
    for ring in 0..=CELLS {
        // Nothing of this ring of cells is nearer than this.
        let least = i64::from((ring - 1).max(0) * STRONGHOLDS * 16);
        if best.is_some_and(|(away, _)| away < least * least) || !go_on() {
            break;
        }
        for (x, z) in ring_around(cell(from.0), cell(from.1), ring) {
            if let Some(at) = stronghold_of_cell(seed, x, z) {
                consider(at, &mut best);
            }
        }
    }
    best.map(|(_, at)| at)
}

/// What starts in a chunk of the Overworld from Java's structure set `set`.
/// `below_villages` are its [`strongholds_below_villages`], and `suits` says whether the
/// biome in the middle of a chunk has a structure.
pub(super) fn overworld(
    seed: i64,
    below_villages: &[ChunkPos],
    suits: &dyn Fn(&str, ChunkPos) -> bool,
    (set, x, z): (&str, i32, i32),
) -> Option<Placed> {
    let (structure, random) = match set {
        "minecraft:mineshafts" => ("minecraft:mineshaft", mineshaft(seed, x, z)?),
        "minecraft:strongholds" => {
            let at = ChunkPos::new(x, z);
            let cell = |chunk: i32| chunk.div_euclid(STRONGHOLDS);
            let here = below_villages.contains(&at)
                || stronghold_of_cell(seed, cell(x), cell(z)) == Some(at);
            if !here {
                return None;
            }
            let mut rng = blocks_random(seed, x, z);
            rng.0.skip(1);
            ("minecraft:stronghold", rng.0)
        }
        _ => {
            let (_, name, grid) = ON_GRIDS.iter().find(|(of, ..)| *of == set)?;
            let rng = grid.starts(seed, x, z)?;
            if !suits(name, ChunkPos::new(x, z)) {
                return None;
            }
            (*name, rng)
        }
    };
    Some(Placed {
        structure,
        random: Box::new(Pieces(random)),
        quarter_turns: 0,
        first: 0,
        biomes: BiomeRule::Any,
    })
}

/// The random after a chunk of the Overworld drew that a mineshaft starts in it.
///
/// Mineshafts have no grid: every chunk draws, whatever its biome. All 123 answers
/// `/locate` gave at seeds 12345, 987654321 and -7 are the first such chunk in square
/// rings around the place asked from, and all 145 chunks with rails in two saved worlds
/// lie by one.
pub(super) fn mineshaft(seed: i64, x: i32, z: i32) -> Option<BedrockRandom> {
    let world = super::level_seed(seed);
    let mut rng = BedrockRandom::new(world);
    let mut mixed = |chunk: i32| (chunk as u32).wrapping_mul(rng.next_u32() >> 1);
    let mixed = mixed(x) ^ mixed(z) ^ world;
    let mut rng = BedrockRandom::new(mixed);
    rng.skip(1);
    let starts =
        rng.next_double() < MINESHAFTS && rng.next_int(MINESHAFTS_THIN_OUT) < x.abs().max(z.abs());
    starts.then_some(rng)
}

/// The random BDS draws the blocks of a chunk's strongholds from.
fn blocks_random(seed: i64, x: i32, z: i32) -> Pieces {
    let seed = super::decorate::population_seed(seed, ChunkPos::new(x, z));
    Pieces(BedrockRandom::new(seed))
}

/// The same as [`unastar_noise::structures::manager::ChunkRandom`].
pub(super) fn chunk_random(seed: i64, x: i32, z: i32) -> Box<dyn PieceRandom> {
    Box::new(blocks_random(seed, x, z))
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

    /// Rotation of 72 towers; kind, rotation and corner of the 220 features beside them.
    #[test]
    fn outposts_are_laid_out_like_those_of_bds() {
        use unastar_noise::structures::kinds::outpost;
        let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/bds_1_26_51_outposts.json"
        )))
        .unwrap();
        let (mut towers, mut features) = (0, 0);
        for saved in fixture["outposts"].as_array().unwrap() {
            let number = |value: &serde_json::Value| value.as_i64().unwrap();
            let chunk = |axis: usize| number(&saved["chunk"][axis]) as i32;
            let rng = OUTPOSTS.starts(number(&saved["seed"]), chunk(0), chunk(1));
            let (quarter_turns, ours) = outpost::draw(&mut Pieces(rng.unwrap()));
            assert_eq!(quarter_turns as i64, number(&saved["turns"]), "{saved}");
            towers += 1;
            for feature in saved["features"].as_array().unwrap() {
                let [kind, turns, x, z] = [0, 1, 2, 4].map(|i| number(&feature[i]));
                let wanted = outpost::Feature {
                    kind: kind as usize,
                    quarter_turns: turns as usize,
                    x: x as i32,
                    z: z as i32,
                };
                assert!(
                    ours.contains(&wanted),
                    "{saved}: {wanted:?} is not in {ours:?}"
                );
                features += 1;
            }
        }
        assert_eq!((towers, features), (72, 220));
    }

    /// All 32 strongholds `/locate` named that do not lie below a village.
    #[test]
    fn strongholds_stand_on_their_grid() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/bds_1_26_51_overworld_structures.json"
        )))
        .unwrap();
        let (mut on_grid, mut others) = (0, 0);
        for seed in [12345, 987_654_321, -7] {
            let rows = fixture[seed.to_string()]["stronghold"].as_array().unwrap();
            let places: std::collections::BTreeSet<_> = (rows.iter())
                .map(|row| [2, 3].map(|i| row[i].as_i64().unwrap() as i32 >> 4))
                .collect();
            for [x, z] in places {
                let cell = |chunk: i32| chunk.div_euclid(STRONGHOLDS);
                if stronghold_of_cell(seed, cell(x), cell(z)) == Some(ChunkPos::new(x, z)) {
                    on_grid += 1;
                } else {
                    assert!(
                        VILLAGES.starts(seed, x, z).is_some(),
                        "seed {seed}: {x}, {z}"
                    );
                    others += 1;
                }
            }
        }
        assert_eq!((on_grid, others), (32, 9));
    }

    /// Every question for a mineshaft at three seeds: BDS names the first that starts
    /// in the square rings of chunks around the place, by x and then by z.
    #[test]
    fn mineshafts_start_where_bds_names_them() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/bds_1_26_51_overworld_structures.json"
        )))
        .unwrap();
        let mut asked = 0;
        for seed in [12345, 987_654_321, -7] {
            for row in fixture[seed.to_string()]["mineshaft"].as_array().unwrap() {
                let at = |i: usize| row[i].as_i64().unwrap() as i32;
                let (x, z) = (at(0) >> 4, at(1) >> 4);
                let first = (0..60)
                    .flat_map(|ring| ring_around(x, z, ring))
                    .find(|&(x, z)| mineshaft(seed, x, z).is_some());
                assert_eq!(
                    first,
                    Some((at(2) >> 4, at(3) >> 4)),
                    "seed {seed}, from {x}, {z}"
                );
                asked += 1;
            }
        }
        assert_eq!(asked, 123);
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
