//! What spawns inside structures, held to eight ten-minute runs of BDS 1.26.51
//! (`testdata/bds-structure-herds.json`): kind by kind the columns, the heights, the sizes of
//! the herds and how often a chunk's turn brings one.
//!
//! The structures here are layers of stone through every chunk, each chunk with a piece of its
//! own, and nothing is left to the biomes. What this cannot show: the light inside a real hut,
//! where BDS had no witch at noon and one in two of three turns at midnight.

use super::water::{Spawned, fill, herds, sea};
use super::*;
use crate::world::ChunkPos;
use crate::world::known_structures::{BlockBox, KnownStructure};

#[derive(serde::Deserialize)]
struct Recording {
    turns: f64,
    columns: Vec<Column>,
}

#[derive(serde::Deserialize)]
struct Column {
    kind: String,
    #[serde(default)]
    open: Option<bool>,
    /// By the height of the feet, how many herds of each size came.
    herds: BTreeMap<i32, BTreeMap<usize, f64>>,
}

/// How often each size and, of two heights, the upper one came, and herds for each turn.
#[derive(Debug)]
struct Shares {
    sizes: BTreeMap<usize, f64>,
    upper: f64,
    rate: f64,
}

impl Shares {
    fn of(columns: &[&BTreeMap<i32, BTreeMap<usize, f64>>], turns: f64) -> Self {
        let mut sizes: BTreeMap<usize, f64> = BTreeMap::new();
        let (mut upper, mut in_two, mut all) = (0.0, 0.0, 0.0);
        for herds in columns {
            let at = |sizes: &BTreeMap<usize, f64>| sizes.values().sum::<f64>();
            for by_size in herds.values() {
                all += at(by_size);
                for (size, count) in by_size {
                    *sizes.entry(*size).or_default() += count;
                }
            }
            if herds.len() == 2 {
                upper += herds.values().next_back().map_or(0.0, at);
                in_two += herds.values().map(at).sum::<f64>();
            }
        }
        sizes.values_mut().for_each(|count| *count /= all);
        Self {
            sizes,
            upper: if in_two > 0.0 { upper / in_two } else { 0.0 },
            rate: all / turns,
        }
    }

    fn size(&self, size: usize) -> f64 {
        self.sizes.get(&size).copied().unwrap_or(0.0)
    }
}

fn bds(kind: &str, open: Option<bool>) -> Shares {
    let recording = include_str!("../testdata/bds-structure-herds.json");
    let recording: Recording = serde_json::from_str(recording).unwrap();
    let columns: Vec<_> = recording
        .columns
        .iter()
        .filter(|column| column.kind == kind && column.open == open)
        // Beside the player only the lowest place was far enough from it.
        .filter(|column| open != Some(true) || column.herds.len() == 2)
        .map(|column| &column.herds)
        .collect();
    assert!(!columns.is_empty(), "{kind}, {open:?}");
    let turns = recording.turns * columns.len() as f64;
    Shares::of(&columns, turns)
}

/// Every chunk has a structure `name` of one piece from `heights`.
fn put(world: &mut World, name: &str, heights: std::ops::RangeInclusive<i16>) {
    let mut chunks = world.query::<&mut ChunkData>();
    for mut chunk in chunks.iter_mut(world) {
        let pos = ChunkPos::new(chunk.inner.x, chunk.inner.z);
        let corner = |y: i16| IVec3::new(pos.x * 16, i32::from(y), pos.z * 16);
        let piece = BlockBox {
            min: corner(*heights.start()),
            max: corner(*heights.end()) + IVec3::new(15, 0, 15),
        };
        let known = KnownStructure::of(pos, name, piece, [piece]).unwrap();
        chunk.inner.set_known_structures(vec![known].into());
    }
}

/// The chunk of a herd.
fn chunk_of(herd: &Spawned) -> (i32, i32) {
    let at = herd.feet.floor().as_ivec3();
    (at.x.div_euclid(16), at.z.div_euclid(16))
}

/// The chunks that count: all of each is 24 blocks from the player in the middle one and
/// near enough to it.
fn counts((x, z): (i32, i32)) -> bool {
    (3..=4).contains(&x.abs().max(z.abs()))
}

/// What came in `ticks` ticks in the chunks that count and are `wanted`; all of it of
/// `kind` and in the middle column.
fn came(
    found: &[Spawned],
    kind: &str,
    ticks: usize,
    wanted: impl Fn((i32, i32)) -> bool,
) -> Shares {
    let mut by_height: BTreeMap<i32, BTreeMap<usize, f64>> = BTreeMap::new();
    for herd in found {
        assert_eq!(herd.identifier, kind);
        assert!(in_the_middle(herd.feet), "{}", herd.feet);
        let chunk = chunk_of(herd);
        if counts(chunk) && wanted(chunk) {
            let sizes = by_height.entry(herd.feet.y.round() as i32).or_default();
            *sizes.entry(herd.looks.len()).or_default() += 1.0;
        }
    }
    let around = || (-4..=4).flat_map(|x| (-4..=4).map(move |z| (x, z)));
    let chunks = around().filter(|&at| counts(at) && wanted(at)).count();
    // Eleven turns in 2,000 ticks.
    let turns = (chunks * ticks) as f64 * 11.0 / 2_000.0;
    Shares::of(&[&by_height], turns)
}

fn near(what: &str, ours: f64, bds: f64, bound: f64) {
    assert!(
        (ours - bds).abs() <= bound,
        "{what}: {ours:.3} here, {bds:.3} on BDS"
    );
}

/// Guardians come in herds of two to four where the water has a roof, nearly every turn.
/// Under the open sky they come eight times less often and nearly always alone, more often
/// at the top of the water than on the floor; under a roof it is the other way round.
#[test]
fn guardians_come_as_on_bds() {
    const TICKS: usize = 8_000;
    const GUARDIAN: &str = "minecraft:guardian";
    let (mut server, mut rx) = sea("minecraft:deep_ocean", 5, 20, 71);
    let world = server.ecs.world_mut();
    *world.resource_mut::<Difficulty>() = Difficulty::Normal;
    world.resource_mut::<NaturalSpawnRules>().pools.clear();
    put(world, "minecraft:monument", GROUND_Y..=GROUND_Y + 18);
    let roofed = |(x, z): (i32, i32)| (x + z).rem_euclid(2) == 0;
    let mut chunks = world.query::<&mut ChunkData>();
    for mut chunk in chunks.iter_mut(world) {
        if roofed((chunk.inner.x, chunk.inner.z)) {
            for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
                chunk.inner.set_block(x, GROUND_Y + 22, z, *blocks::STONE);
            }
        }
    }
    let found = herds(&mut server, &mut rx, TICKS);

    let (ours, theirs) = (
        came(&found, GUARDIAN, TICKS, roofed),
        bds(GUARDIAN, Some(false)),
    );
    near("herds a turn under a roof", ours.rate, theirs.rate, 0.12);
    near("alone under a roof", ours.size(1), theirs.size(1), 0.03);
    for size in 2..=4 {
        let what = format!("herds of {size}");
        near(&what, ours.size(size), theirs.size(size), 0.05);
    }
    near("at the top under a roof", ours.upper, theirs.upper, 0.07);
    assert!(ours.sizes.keys().all(|size| *size <= 4), "{ours:?}");

    let (ours, theirs) = (
        came(&found, GUARDIAN, TICKS, |at| !roofed(at)),
        bds(GUARDIAN, Some(true)),
    );
    near("herds a turn under the sky", ours.rate, theirs.rate, 0.05);
    near("alone under the sky", ours.size(1), theirs.size(1), 0.08);
    near("at the top under the sky", ours.upper, theirs.upper, 0.14);
}

/// Pillagers come on the top floor of their tower alone, though it has others, by day and
/// night, about one time in seven by two.
#[test]
fn pillagers_come_as_on_bds() {
    // Fewer than the patrols of pillagers wait.
    const TICKS: usize = 4_000;
    const PILLAGER: &str = "minecraft:pillager";
    for (time, seed) in [(MIDNIGHT, 72), (NOON, 73)] {
        let (mut server, mut rx) =
            monster_server_seeded(&Terrain::plains(5), time, Difficulty::Easy, seed);
        let world = server.ecs.world_mut();
        world.resource_mut::<NaturalSpawnRules>().pools.clear();
        // Three floors and a roof, whose top is not in the tower's box.
        for floor in [5, 9, 14] {
            fill(world, GROUND_Y + floor..=GROUND_Y + floor, *blocks::STONE);
        }
        put(
            world,
            "minecraft:pillager_outpost",
            GROUND_Y + 1..=GROUND_Y + 14,
        );
        let found = herds(&mut server, &mut rx, TICKS);
        let top = f64::from(GROUND_Y + 10);
        assert!(found.iter().all(|herd| herd.feet.y == top));
        let (ours, theirs) = (came(&found, PILLAGER, TICKS, |_| true), bds(PILLAGER, None));
        near("herds a turn", ours.rate, theirs.rate, 0.25);
        near("by two", ours.size(2), theirs.size(2), 0.05);
        assert!(ours.sizes.keys().all(|size| *size <= 2), "{ours:?}");
    }
}

/// Witches come one by one under the roof of their hut and never on it, though its top is in
/// the hut's box.
#[test]
fn witches_come_as_on_bds() {
    const TICKS: usize = 3_000;
    const WITCH: &str = "minecraft:witch";
    let (mut server, mut rx) =
        monster_server_seeded(&Terrain::plains(5), MIDNIGHT, Difficulty::Easy, 74);
    let world = server.ecs.world_mut();
    world.resource_mut::<NaturalSpawnRules>().pools.clear();
    // The player stands under the floor.
    for layer in [4, 8] {
        fill(world, GROUND_Y + layer..=GROUND_Y + layer, *blocks::STONE);
    }
    put(world, "minecraft:swamp_hut", GROUND_Y + 1..=GROUND_Y + 9);
    let found = herds(&mut server, &mut rx, TICKS);
    let floor = f64::from(GROUND_Y + 5);
    assert!(found.iter().all(|herd| herd.feet.y == floor));
    let (ours, theirs) = (came(&found, WITCH, TICKS, |_| true), bds(WITCH, None));
    assert_eq!((ours.size(1), theirs.size(1)), (1.0, 1.0));
    // Not compared: BDS's one in two of three turns (the module's text).
    near("herds a turn", ours.rate, 1.0, 0.15);
}
