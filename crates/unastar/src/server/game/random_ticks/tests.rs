//! Random tick fields compared with BDS 1.26.51 by distribution
//! (`crates/unastar-data/data/measured/random_ticks/`): each field is laid
//! out in an in-memory superflat sub-chunk, given the same tick speed and
//! read at the same ticks, several times with fixed seeds; at every read
//! the histogram of states is compared with BDS's by a two-sample
//! chi-square test (Bonferroni over the reads, p >= 0.001). The seeds are
//! fixed, so the test is deterministic.

use std::collections::{BTreeMap, HashMap};

use glam::IVec3;
use rand::RngCore;
use serde_json::{Map, Value};

use super::{LitTarget, farmland, near_log, tick_subchunk};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::block_update::UpdateTarget;

fn registry() -> &'static BlockRegistry {
    BlockRegistry::vanilla()
}

fn id(name: &str) -> u32 {
    registry().default_state_id_by_name(name).expect(name)
}

/// The dense part of a [`Field`]: x and z -8..24, y -4..20.
const SPAN: i32 = 32;
const LOW_Y: i32 = -4;
const HEIGHT: i32 = 24;

/// A superflat world: grass at y = 0, dirt below, bedrock at -3; dense
/// storage around the ticked sub-chunk (0..16)^3 so the millions of random
/// picks of a field stay cheap.
pub(in crate::server::game) struct Field {
    dense: Vec<u32>,
    outside: HashMap<IVec3, u32>,
    air: u32,
    /// The light everywhere (15: the open sky the fields were measured under).
    pub(in crate::server::game) light: u8,
}

impl Field {
    pub(in crate::server::game) fn new() -> Self {
        let air = id("minecraft:air");
        let mut dense = vec![air; (SPAN * SPAN * HEIGHT) as usize];
        for x in 0..SPAN {
            for z in 0..SPAN {
                for (y, name) in [
                    (0, "minecraft:grass_block"),
                    (-1, "minecraft:dirt"),
                    (-2, "minecraft:dirt"),
                    (-3, "minecraft:bedrock"),
                ] {
                    dense[Self::index(IVec3::new(x - 8, y, z - 8)).unwrap()] = id(name);
                }
            }
        }
        Self {
            dense,
            outside: HashMap::new(),
            air,
            light: 15,
        }
    }

    fn index(pos: IVec3) -> Option<usize> {
        let (x, y, z) = (pos.x + 8, pos.y - LOW_Y, pos.z + 8);
        ((0..SPAN).contains(&x) && (0..HEIGHT).contains(&y) && (0..SPAN).contains(&z))
            .then(|| ((y * SPAN + z) * SPAN + x) as usize)
    }
}

impl BlockSource for Field {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        Some(match Self::index(pos) {
            Some(index) => self.dense[index],
            None => self.outside.get(&pos).copied().unwrap_or(match pos.y {
                0 => id("minecraft:grass_block"),
                -2..=-1 => id("minecraft:dirt"),
                -3 => id("minecraft:bedrock"),
                _ => self.air,
            }),
        })
    }

    fn registry(&self) -> &BlockRegistry {
        registry()
    }

    fn brightness_at(&self, _pos: IVec3) -> Option<u8> {
        Some(self.light)
    }
}

impl UpdateTarget for Field {
    fn write(&mut self, pos: IVec3, state: u32) {
        match Self::index(pos) {
            Some(index) => self.dense[index] = state,
            None => {
                self.outside.insert(pos, state);
            }
        }
    }

    fn pop(&mut self, pos: IVec3, _state: u32) {
        let air = self.air;
        self.write(pos, air);
    }
}

impl LitTarget for Field {
    #[cfg(feature = "java-data")]
    fn light_at(&self, _pos: IVec3) -> u8 {
        self.light
    }

    fn light_now(&self, _pos: IVec3) -> u8 {
        self.light
    }
}

/// Leaves and farmland beside a chunk that is not loaded wait: a log or water may be in
/// it. With all of it loaded they decay and dry.
#[test]
fn nothing_dies_for_what_is_not_loaded() {
    struct Edge {
        blocks: HashMap<IVec3, u32>,
        /// Nothing is loaded from this x on.
        ends: i32,
    }
    impl BlockSource for Edge {
        fn block_at(&self, pos: IVec3) -> Option<u32> {
            let there = self.blocks.get(&pos).copied();
            (pos.x < self.ends).then(|| there.unwrap_or_else(|| id("minecraft:air")))
        }
        fn registry(&self) -> &BlockRegistry {
            registry()
        }
    }
    impl UpdateTarget for Edge {
        fn write(&mut self, pos: IVec3, state: u32) {
            self.blocks.insert(pos, state);
        }
        fn pop(&mut self, pos: IVec3, _state: u32) {
            self.blocks.remove(&pos);
        }
    }
    impl LitTarget for Edge {
        #[cfg(feature = "java-data")]
        fn light_at(&self, _pos: IVec3) -> u8 {
            15
        }
        fn light_now(&self, _pos: IVec3) -> u8 {
            15
        }
    }
    // Moist farmland that sees no water: it dries unless there may be some.
    let soil = registry().get_by_name("minecraft:farmland").unwrap();
    let moist = |amount| {
        let amount = StateValue::Int(amount);
        soil.with_state_value(soil.default_state_id, "moisturized_amount", amount)
    };
    for (ends, left) in [(5, 2), (4, 3)] {
        let mut field = Edge {
            blocks: HashMap::from([(IVec3::ZERO, moist(3).unwrap())]),
            ends,
        };
        farmland(&mut field, IVec3::ZERO, moist(3).unwrap());
        assert_eq!(field.block_at(IVec3::ZERO), moist(left), "{ends}");
    }

    let leaves = id("minecraft:oak_leaves");
    let row = |ends| Edge {
        blocks: (0..3).map(|x| (IVec3::X * x, leaves)).collect(),
        ends,
    };
    assert_eq!(near_log(&row(100), IVec3::ZERO), Some(false));
    assert_eq!(near_log(&row(3), IVec3::ZERO), None);
    let mut with_log = row(3);
    let log = id("minecraft:oak_log");
    with_log.blocks.insert(IVec3::NEG_X, log);
    assert_eq!(near_log(&with_log, IVec3::ZERO), Some(true));
}

fn rows(family: &str) -> Vec<Value> {
    let path = format!(
        "{}/../unastar-data/data/measured/random_ticks/{family}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut value: Value = serde_json::from_str(&text).expect(&path);
    match value["rows"].take() {
        Value::Array(rows) => rows,
        other => panic!("{path}: rows {other:?}"),
    }
}

fn state(block: &str, states: &Value) -> u32 {
    let name = format!("minecraft:{block}");
    let entry = registry().get_by_name(&name).expect(&name);
    let mut out = entry.default_state_id;
    for (property, value) in states.as_object().expect("states") {
        let value = match value {
            Value::Bool(b) => StateValue::Byte(u8::from(*b)),
            Value::Number(n) => StateValue::Int(n.as_i64().unwrap() as i32),
            Value::String(s) => StateValue::Str(Box::leak(s.clone().into_boxed_str())),
            other => panic!("{name} {property} {other:?}"),
        };
        // The sweep's requested states may name properties the block does
        // not have (`dirt_type` on dirt); BDS ignored them.
        out = entry.with_state_value(out, property, value).unwrap_or(out);
    }
    out
}

/// The fixture label (`[block, states]` as JSON text) of a state.
fn label(state: u32) -> String {
    let entry = registry().get_by_runtime_id(state).unwrap();
    let mut states = Map::new();
    for property in entry.data.properties {
        let value = match entry.state_value(state, property.name).unwrap() {
            StateValue::Byte(b) => Value::Bool(b != 0),
            StateValue::Int(i) => Value::from(i),
            StateValue::Str(s) => Value::from(s),
        };
        states.insert(property.name.to_string(), value);
    }
    let name = entry
        .string_id
        .strip_prefix("minecraft:")
        .unwrap_or(&entry.string_id);
    serde_json::to_string(&Value::Array(vec![
        Value::from(name),
        Value::Object(states),
    ]))
    .unwrap()
}

fn offset(value: &Value) -> IVec3 {
    let v = value.as_array().unwrap();
    IVec3::new(
        v[0].as_i64().unwrap() as i32,
        v[1].as_i64().unwrap() as i32,
        v[2].as_i64().unwrap() as i32,
    )
}

/// The upper regularised gamma function Q(a, x) (Numerical Recipes).
fn gamma_q(a: f64, x: f64) -> f64 {
    fn ln_gamma(x: f64) -> f64 {
        const C: [f64; 6] = [
            76.180_091_729_471_46,
            -86.505_320_329_416_77,
            24.014_098_240_830_91,
            -1.231_739_572_450_155,
            0.001_208_650_973_866_179,
            -0.000_005_395_239_384_953,
        ];
        let tmp = x + 5.5 - (x + 0.5) * (x + 5.5).ln();
        let mut ser = 1.000_000_000_190_015;
        for (j, c) in C.iter().enumerate() {
            ser += c / (x + 1.0 + j as f64);
        }
        -tmp + (2.506_628_274_631_000_5 * ser / x).ln()
    }
    if x <= 0.0 {
        return 1.0;
    }
    let gln = ln_gamma(a);
    if x < a + 1.0 {
        let (mut ap, mut sum) = (a, 1.0 / a);
        let mut del = sum;
        for _ in 0..1000 {
            ap += 1.0;
            del *= x / ap;
            sum += del;
            if del.abs() < sum.abs() * 1e-12 {
                break;
            }
        }
        1.0 - sum * (-x + a * x.ln() - gln).exp()
    } else {
        let mut b = x + 1.0 - a;
        let mut c = 1.0 / 1e-300;
        let mut d = 1.0 / b;
        let mut h = d;
        for i in 1..1000 {
            let an = -(i as f64) * (i as f64 - a);
            b += 2.0;
            d = an * d + b;
            if d.abs() < 1e-300 {
                d = 1e-300;
            }
            c = b + an / c;
            if c.abs() < 1e-300 {
                c = 1e-300;
            }
            d = 1.0 / d;
            let del = d * c;
            h *= del;
            if (del - 1.0).abs() < 1e-12 {
                break;
            }
        }
        (-x + a * x.ln() - gln).exp() * h
    }
}

/// p-value of a two-sample chi-square test of homogeneity between `a` and
/// `b` (categories with an expected count under 5 pooled); `None` when
/// fewer than two categories are left.
fn homogeneity(a: &BTreeMap<String, f64>, b: &BTreeMap<String, f64>) -> Option<f64> {
    let total_a: f64 = a.values().sum();
    let total_b: f64 = b.values().sum();
    let mut keys: Vec<&String> = a.keys().chain(b.keys()).collect();
    keys.sort();
    keys.dedup();
    let share_a = total_a / (total_a + total_b);
    let mut cells: Vec<(f64, f64)> = Vec::new();
    let mut pooled = (0.0, 0.0);
    for key in keys {
        let (x, y) = (
            a.get(key).copied().unwrap_or(0.0),
            b.get(key).copied().unwrap_or(0.0),
        );
        if (x + y) * share_a < 5.0 {
            pooled.0 += x;
            pooled.1 += y;
        } else {
            cells.push((x, y));
        }
    }
    if pooled.0 + pooled.1 > 0.0 {
        cells.push(pooled);
    }
    if cells.len() < 2 {
        return None;
    }
    let mut statistic = 0.0;
    for (x, y) in &cells {
        let n = x + y;
        let (ex, ey) = (n * share_a, n * (1.0 - share_a));
        if ex > 0.0 {
            statistic += (x - ex).powi(2) / ex;
        }
        if ey > 0.0 {
            statistic += (y - ey).powi(2) / ey;
        }
    }
    let dof = (cells.len() - 1) as f64;
    Some(gamma_q(dof / 2.0, statistic / 2.0))
}

/// Replicates of each field unastar runs.
const REPLICATES: u64 = 4;

/// A small fast generator (SplitMix64) for the millions of picks a field
/// takes; seeded, so the test is deterministic.
pub(in crate::server::game) struct Mix(pub(in crate::server::game) u64);

impl RngCore for Mix {
    fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn fill_bytes(&mut self, dest: &mut [u8]) {
        for chunk in dest.chunks_mut(8) {
            let bytes = self.next_u64().to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand::Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}

/// Run one row's field `REPLICATES` times; the per-read histograms.
fn run(row: &Value, seed: u64) -> Vec<BTreeMap<String, f64>> {
    let replicates = run_replicates(row, seed, REPLICATES);
    let mut out = vec![BTreeMap::new(); replicates[0].len()];
    for replicate in replicates {
        for (sum, histogram) in out.iter_mut().zip(replicate) {
            for (key, count) in histogram {
                *sum.entry(key).or_insert(0.0) += count;
            }
        }
    }
    out
}

/// Run one row's field `replicates` times; each replicate's per-read
/// histograms.
fn run_replicates(row: &Value, seed: u64, replicates: u64) -> Vec<Vec<BTreeMap<String, f64>>> {
    let speed = row[1].as_u64().unwrap() as u32;
    let every = row[2].as_u64().unwrap();
    let build = row[3].as_array().unwrap();
    let watch: Vec<IVec3> = row[4].as_array().unwrap().iter().map(offset).collect();
    let reads = row[5].as_array().unwrap().len();
    // Centre the field in the sub-chunk (0..16)^3, the floor at y = 0.
    let offsets: Vec<IVec3> = build
        .iter()
        .map(|b| offset(&b[0]))
        .chain(watch.iter().copied())
        .collect();
    let (min_x, max_x) = (
        offsets.iter().map(|o| o.x).min().unwrap(),
        offsets.iter().map(|o| o.x).max().unwrap(),
    );
    let (min_z, max_z) = (
        offsets.iter().map(|o| o.z).min().unwrap(),
        offsets.iter().map(|o| o.z).max().unwrap(),
    );
    let shift = IVec3::new(
        (16 - (max_x - min_x + 1)) / 2 - min_x,
        1,
        (16 - (max_z - min_z + 1)) / 2 - min_z,
    );
    let mut out = Vec::new();
    for replicate in 0..replicates {
        let mut field = Field::new();
        for entry in build {
            field.write(
                offset(&entry[0]) + shift,
                state(entry[1].as_str().unwrap(), &entry[2]),
            );
        }
        let mut rng = Mix(seed * 1000 + replicate);
        let mut histograms = vec![BTreeMap::new(); reads];
        for histogram in histograms.iter_mut() {
            for _ in 0..every {
                tick_subchunk(&mut field, IVec3::ZERO, speed, &mut rng);
            }
            for pos in &watch {
                *histogram
                    .entry(label(field.block_at(*pos + shift).unwrap()))
                    .or_insert(0.0) += 1.0;
            }
        }
        out.push(histograms);
    }
    out
}

/// The BDS histograms of a row.
fn measured(row: &Value) -> Vec<BTreeMap<String, f64>> {
    row[5]
        .as_array()
        .unwrap()
        .iter()
        .map(|read| {
            read.as_array()
                .unwrap()
                .iter()
                .map(|entry| {
                    (
                        serde_json::to_string(&entry[0]).unwrap(),
                        entry[1].as_f64().unwrap(),
                    )
                })
                .collect()
        })
        .collect()
}

/// Fields whose cells depend on each other (grass spreading from cell to
/// cell): one BDS field is one draw of the whole field, so each count BDS
/// read must lie within 4 standard deviations (at least 3 cells) of the
/// mean of 16 unastar fields.
fn check_spreading_family(family: &str) {
    let mut failures = Vec::new();
    for (index, row) in rows(family).iter().enumerate() {
        let name = row[0].to_string();
        let theirs = measured(row);
        let ours = run_replicates(row, index as u64 + 1, 16);
        for (read, bds) in theirs.iter().enumerate() {
            let mut keys: Vec<&String> = bds
                .keys()
                .chain(ours.iter().flat_map(|r| r[read].keys()))
                .collect();
            keys.sort();
            keys.dedup();
            for key in keys {
                let counts: Vec<f64> = ours
                    .iter()
                    .map(|r| r[read].get(key).copied().unwrap_or(0.0))
                    .collect();
                let mean = counts.iter().sum::<f64>() / counts.len() as f64;
                let sd = (counts.iter().map(|c| (c - mean).powi(2)).sum::<f64>()
                    / (counts.len() - 1) as f64)
                    .sqrt();
                let got = bds.get(key).copied().unwrap_or(0.0);
                if (got - mean).abs() > (4.0 * sd).max(3.0) {
                    failures.push(format!(
                        "{name} read {}: {key}: BDS {got}, unastar {mean:.1} +- {sd:.1}",
                        read + 1
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{family}:\n{}", failures.join("\n"));
}

/// Replay every field of `family`.
fn check_family(family: &str) {
    let mut failures = Vec::new();
    for (index, row) in rows(family).iter().enumerate() {
        let name = row[0].to_string();
        let ours = run(row, index as u64 + 1);
        let theirs = measured(row);
        let tested: Vec<(usize, f64)> = theirs
            .iter()
            .zip(&ours)
            .enumerate()
            .filter_map(|(read, (a, b))| homogeneity(a, b).map(|p| (read + 1, p)))
            .collect();
        let Some(&(worst_read, worst)) = tested.iter().min_by(|x, y| x.1.total_cmp(&y.1)) else {
            continue;
        };
        if worst * (tested.len() as f64) < 0.001 {
            failures.push(format!(
                "{name}: read {worst_read}: p = {worst:.2e} over {} reads\n  BDS     {:?}\n  unastar {:?}",
                tested.len(),
                theirs[worst_read - 1],
                ours[worst_read - 1]
                    .iter()
                    .map(|(k, v)| (k.clone(), v / REPLICATES as f64))
                    .collect::<BTreeMap<_, _>>()
            ));
        }
    }
    assert!(failures.is_empty(), "{family}:\n{}", failures.join("\n"));
}

#[test]
fn crops_grow_like_bds() {
    check_family("random_crops");
}

#[test]
fn sugar_cane_and_cacti_grow_like_bds() {
    check_family("random_cane");
}

/// Farmland dries cell by cell, but the dirt it leaves turns to grass from
/// the floor around it, cell to cell.
#[test]
fn bare_farmland_dries_like_bds() {
    check_spreading_family("random_farmland");
}

#[test]
fn grass_spreads_like_bds() {
    check_spreading_family("random_grass");
}

#[test]
fn leaves_decay_like_bds() {
    check_family("random_leaves");
    check_family("random_leaves_logs");
}

#[test]
fn copper_oxidises_like_bds() {
    check_family("random_copper");
    check_family("random_copper_more");
}

#[test]
fn chi_square_detects_a_different_distribution() {
    let a: BTreeMap<String, f64> = [("x".to_string(), 50.0), ("y".to_string(), 50.0)].into();
    let same: BTreeMap<String, f64> = [("x".to_string(), 300.0), ("y".to_string(), 300.0)].into();
    let other: BTreeMap<String, f64> = [("x".to_string(), 500.0), ("y".to_string(), 100.0)].into();
    assert!(homogeneity(&a, &same).unwrap() > 0.5);
    assert!(homogeneity(&a, &other).unwrap() < 1e-6);
}

/// Counts the draws a sub-chunk's random ticks take.
struct Counting(Mix, u64);

impl RngCore for Counting {
    fn next_u32(&mut self) -> u32 {
        self.1 += 1;
        self.0.next_u32()
    }

    fn next_u64(&mut self) -> u64 {
        self.1 += 1;
        self.0.next_u64()
    }

    fn fill_bytes(&mut self, dest: &mut [u8]) {
        self.0.fill_bytes(dest);
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand::Error> {
        self.0.try_fill_bytes(dest)
    }
}

/// Bare farmland dries by one a random tick: what a field of 256 lost in ten
/// times 100 ticks at speed 40, by the height of its chunk's highest block, is
/// BDS's within the noise of two sessions.
#[test]
fn a_chunk_gets_as_many_random_ticks_as_on_bds() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/random_ticks.json"
    ))
    .unwrap();
    let cases = fixture["cases"].as_object().unwrap();
    assert_eq!(cases.len(), 12);
    for (name, case) in cases {
        let top: u32 = name
            .trim_start_matches("top")
            .split('_')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let sections = top + 1;
        // Per tick and block at speed 1.
        let rate = f64::from(super::picks(sections)) / f64::from(sections * 4096);
        let ours = rate * 40.0 * 100.0 * 256.0;
        for session in 0..2 {
            let rows = case["rows"].as_array().unwrap().iter();
            let rows = rows.chain(case["only"][session].as_array().unwrap());
            let lost: Vec<f64> = rows.map(|row| row[2][0].as_f64().unwrap()).collect();
            assert_eq!(lost.len(), 10, "{name}");
            let mean = lost.iter().sum::<f64>() / 10.0;
            // Four standard errors of the mean of ten counts.
            let noise = 4.0 * (ours / 10.0).sqrt();
            assert!((mean - ours).abs() < noise, "{name}: {mean} for {ours}");
        }
    }
}

/// Picks reach every sub-chunk of a column alike.
#[test]
fn random_ticks_spread_evenly_over_the_height() {
    struct Picked(Field, std::cell::RefCell<[u32; 5]>);
    impl BlockSource for Picked {
        fn block_at(&self, pos: IVec3) -> Option<u32> {
            self.1.borrow_mut()[(pos.y / 16) as usize] += 1;
            self.0.block_at(IVec3::new(0, 100, 0))
        }
        fn registry(&self) -> &BlockRegistry {
            self.0.registry()
        }
    }
    impl UpdateTarget for Picked {
        fn write(&mut self, _pos: IVec3, _state: u32) {}
        fn pop(&mut self, _pos: IVec3, _state: u32) {}
    }
    impl LitTarget for Picked {
        #[cfg(feature = "java-data")]
        fn light_at(&self, pos: IVec3) -> u8 {
            self.0.light_at(pos)
        }
        fn light_now(&self, pos: IVec3) -> u8 {
            self.0.light_now(pos)
        }
    }
    let mut world = Picked(Field::new(), Default::default());
    let mut rng = Mix(9);
    for _ in 0..1000 {
        super::tick_column(&mut world, IVec3::ZERO, 5, 10, &mut rng);
    }
    let picked = world.1.into_inner();
    assert_eq!(picked.iter().sum::<u32>(), 1000 * 10 * super::picks(5));
    for count in picked {
        assert!((22_800..=25_200).contains(&count), "{picked:?}");
    }
}

/// A huge `randomtickspeed` is capped at one pick per cell of the sub-chunk
/// (a safety cap; BDS's handling is not measured).
#[test]
fn a_huge_tick_speed_picks_each_sub_chunk_at_most_once_per_cell() {
    let mut field = Field::new();
    let mut rng = Counting(Mix(7), 0);
    // An all-air sub-chunk: every pick is one draw.
    tick_subchunk(&mut field, IVec3::new(0, 32, 0), u32::MAX, &mut rng);
    assert_eq!(rng.1, 16 * 16 * 16);
}

/// A block registry the rules were not built for.
struct Foreign(Field);

impl BlockSource for Foreign {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        self.0.block_at(pos)
    }

    fn registry(&self) -> &BlockRegistry {
        static EMPTY: std::sync::LazyLock<BlockRegistry> =
            std::sync::LazyLock::new(BlockRegistry::new);
        &EMPTY
    }
}

impl UpdateTarget for Foreign {
    fn write(&mut self, pos: IVec3, state: u32) {
        self.0.write(pos, state);
    }

    fn pop(&mut self, pos: IVec3, state: u32) {
        self.0.pop(pos, state);
    }
}

impl LitTarget for Foreign {
    #[cfg(feature = "java-data")]
    fn light_at(&self, pos: IVec3) -> u8 {
        self.0.light_at(pos)
    }

    fn light_now(&self, pos: IVec3) -> u8 {
        self.0.light_now(pos)
    }
}

/// Random ticks do nothing in a world whose registry has not the vanilla blocks
/// (the same runtime id may be another block there).
#[test]
fn random_ticks_skip_a_registry_that_is_not_vanilla() {
    let wheat = id("minecraft:wheat");
    let planted = || {
        let mut field = Field::new();
        for x in 0..16 {
            for z in 0..16 {
                field.write(IVec3::new(x, 0, z), id("minecraft:farmland"));
                field.write(IVec3::new(x, 1, z), wheat);
            }
        }
        field
    };
    let untouched = |field: &Field| {
        (0..16).all(|x| (0..16).all(|z| field.block_at(IVec3::new(x, 1, z)) == Some(wheat)))
    };
    // The same ticks grow wheat under the vanilla registry.
    let mut vanilla = planted();
    let mut rng = Mix(3);
    for _ in 0..200 {
        tick_subchunk(&mut vanilla, IVec3::ZERO, 64, &mut rng);
    }
    assert!(!untouched(&vanilla));
    let mut foreign = Foreign(planted());
    let mut rng = Mix(3);
    for _ in 0..200 {
        tick_subchunk(&mut foreign, IVec3::ZERO, 64, &mut rng);
    }
    assert!(untouched(&foreign.0));
}

/// A pack's block comes after the vanilla ones and turns nothing off: wheat grows
/// beside it.
#[test]
fn wheat_grows_on_a_server_with_a_block_of_a_pack() {
    use crate::registry::addons::tests::with_marble;
    use crate::server::game::capture_replay::Replay;
    use crate::world::rules::GameRules;
    let mut h = Replay::with_addons(with_marble(false));
    let blocks = &h
        .world()
        .resource::<super::super::types::BlockRegistryResource>()
        .0;
    assert!(blocks.has_added() && blocks.has_vanilla());
    assert!(!BlockRegistry::new().has_vanilla());
    let wheat = id("minecraft:wheat");
    let crop = IVec3::new(3, -59, 1);
    let set = crate::server::game::blocks::set_block;
    set(h.world(), crop - IVec3::Y, id("minecraft:farmland"), false);
    set(h.world(), crop, wheat, false);
    // A light of its own, whatever the hour.
    set(h.world(), crop + IVec3::X, id("minecraft:glowstone"), false);
    let speed = unastar_data::game_rules::GameRuleValue::Int(4096);
    let mut rules = h.world().resource_mut::<GameRules>();
    rules.set_value("randomtickspeed", speed).unwrap();
    // One tick in about 25 grows it.
    let grew = (0..1_000).any(|_| {
        h.tick();
        h.world().block_at(crop) != Some(wheat)
    });
    assert!(grew);
    let now = h.world().block_at(crop).unwrap();
    let block = BlockRegistry::vanilla().get_by_runtime_id(now).unwrap();
    assert_eq!(block.string_id, "minecraft:wheat", "it grew, and stands");
}

/// How many cells of the ticked sub-chunk hold `state`.
fn count(field: &Field, state: u32) -> usize {
    (0..16 * 16 * 16)
        .filter(|i| field.block_at(IVec3::new(i & 15, i >> 8, i >> 4 & 15)) == Some(state))
        .count()
}

/// Crops stay as planted and grass stays where it is below their light, and
/// go on at it.
#[test]
fn crops_grow_and_grass_spreads_only_in_light() {
    let (wheat, grass) = (id("minecraft:wheat"), id("minecraft:grass_block"));
    // A wheat field over half the floor, bare dirt over the other half.
    let after = |light: u8| {
        let mut field = Field::new();
        field.light = light;
        for x in 0..16 {
            for z in 0..16 {
                if x < 8 {
                    field.write(IVec3::new(x, 0, z), id("minecraft:farmland"));
                    field.write(IVec3::new(x, 1, z), wheat);
                } else if x > 8 {
                    field.write(IVec3::new(x, 0, z), id("minecraft:dirt"));
                }
            }
        }
        let planted = (count(&field, wheat), count(&field, grass));
        let mut rng = Mix(11);
        for _ in 0..200 {
            tick_subchunk(&mut field, IVec3::ZERO, 128, &mut rng);
        }
        (planted, (count(&field, wheat), count(&field, grass)))
    };
    let (planted, dark) = after(super::CROP_MIN_LIGHT.min(super::GRASS_SPREAD_MIN_LIGHT) - 1);
    assert_eq!(dark, planted, "nothing grows in the dark");
    let (planted, lit) = after(super::CROP_MIN_LIGHT.max(super::GRASS_SPREAD_MIN_LIGHT));
    assert!(lit.0 < planted.0, "wheat grew: {lit:?} of {planted:?}");
    assert!(lit.1 > planted.1, "grass spread: {lit:?} of {planted:?}");
}

/// In the live world wheat in a sealed dark room does not grow until a torch
/// stands beside it.
#[test]
fn wheat_in_a_dark_room_grows_by_torchlight() {
    use crate::server::game::{GameServer, ServerConfig};
    use crate::storage::ChunkColumn;
    use crate::world::ecs::manager::chunk_entity_components;
    use crate::world::ecs::{ChunkManager, ChunkPosition};

    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(0),
        ..ServerConfig::default()
    });
    let crop = IVec3::new(8, 65, 8);
    let mut chunk = crate::world::Chunk::new(0, 0);
    for x in 5..=11 {
        for y in 62..=68 {
            for z in 5..=11 {
                chunk.set_block(x, y, z, id("minecraft:stone"));
            }
        }
    }
    for (x, y, z, name) in [
        (8, 64, 8, "minecraft:farmland"),
        (8, 65, 8, "minecraft:wheat"),
        (9, 65, 8, "minecraft:air"),
    ] {
        chunk.set_block(x, y, z, id(name));
    }
    let world = server.ecs.world_mut();
    let position = ChunkPosition::new(0, 0);
    let (components, _) = chunk_entity_components(position, ChunkColumn::new(chunk), true);
    let entity = world.spawn(components).id();
    world
        .resource_mut::<ChunkManager>()
        .insert(position, entity);

    let grow = |world: &mut bevy_ecs::prelude::World| {
        let mut rng = Mix(5);
        for _ in 0..200 {
            let state = world.block_at(crop).expect("a loaded chunk");
            super::random_tick(&mut super::Live(world), crop, state, &mut rng);
        }
        world.block_at(crop).expect("a loaded chunk")
    };
    assert_eq!(grow(world), id("minecraft:wheat"), "no light, no growth");
    let torch = state(
        "torch",
        &serde_json::json!({"torch_facing_direction": "top"}),
    );
    crate::server::game::blocks::write_block(world, crop + IVec3::X, torch, false);
    assert_eq!(crate::world::light::brightness(world, crop), 13);
    assert_ne!(grow(world), id("minecraft:wheat"), "grown by torchlight");
}

/// Lit redstone ore goes dark at its first random tick; dark ore stays as it is.
#[test]
fn lit_redstone_ore_goes_dark() {
    let at = IVec3::new(8, 1, 8);
    for ore in ["redstone_ore", "deepslate_redstone_ore"] {
        let mut field = Field::new();
        field.write(at, id(&format!("minecraft:lit_{ore}")));
        let dark = id(&format!("minecraft:{ore}"));
        for _ in 0..2 {
            let state = field.block_at(at).unwrap();
            super::random_tick(&mut field, at, state, &mut Mix(1));
            assert_eq!(field.block_at(at), Some(dark));
        }
    }
}

/// The random ticks of a game tick with every pick looked up, whatever is there.
fn tick_with_every_pick(world: &mut bevy_ecs::prelude::World, speed: u32, sections: u32) {
    use super::{Live, RandomTickRandom, picks};
    use crate::server::game::blocks::together::together;
    use crate::world::ecs::by_itself;

    world.resource_scope(|world, mut rng: bevy_ecs::prelude::Mut<RandomTickRandom>| {
        by_itself(world, |world| {
            together(world, |world| {
                let mut live = Live(world);
                for _ in 0..speed * picks(sections) {
                    let bits = rng.0.next_u32();
                    let height = ((bits >> 4) & 15) + ((bits >> 12) << 4);
                    let pos = IVec3::new(
                        (bits & 15) as i32,
                        -64 + (height % (sections * 16)) as i32,
                        ((bits >> 8) & 15) as i32,
                    );
                    if let Some(state) = live.block_at(pos) {
                        super::random_tick(&mut live, pos, state, &mut rng.0);
                    }
                }
            });
        });
    });
}

/// A chunk with stone below, a field on top and cane that grows over y 48 into a sub-chunk of
/// air, with blocks that tick in the one above that.
fn planted() -> crate::command::exec::test_support::Harness {
    use crate::world::ecs::{ChunkManager, ChunkStateFlags};

    let mut h = crate::command::exec::test_support::Harness::new();
    let world = h.world();
    crate::server::game::seeding::seed_dimension(world, 3);
    let chunk = world.resource::<ChunkManager>().get_by_coords(0, 0);
    let mut flags = ChunkStateFlags::default();
    flags.set_ticking(true);
    world.entity_mut(chunk.unwrap()).insert(flags);
    let mut set = |x: i32, y: i32, z: i32, name: &str| {
        let pos = IVec3::new(x, y, z);
        let state = id(&format!("minecraft:{name}"));
        crate::server::game::blocks::write_block(world, pos, state, false);
    };
    for x in 0..16 {
        for z in 0..16 {
            for y in 28..32 {
                set(x, y, z, "stone");
            }
            let ground = match (x, z) {
                (4..=7, 4..=7) => "farmland",
                (12.., _) => "dirt",
                _ => "grass_block",
            };
            set(x, 45, z, ground);
        }
    }
    for z in 4..=7 {
        for x in 4..=7 {
            set(x, 46, z, "wheat");
        }
        set(8, 46, z, "water");
        set(9, 46, z, "sand");
        set(9, 47, z, "reeds");
    }
    for (x, name) in [
        (0, "copper_block"),
        (2, "lit_redstone_ore"),
        (14, "oak_leaves"),
    ] {
        for y in 64..66 {
            set(x, y, 12, name);
        }
    }
    h
}

/// Sub-chunks with nothing that ticks are passed over, and nothing comes out otherwise:
/// the same blocks at every tick, and the same numbers left to draw.
#[test]
fn passing_over_quiet_subchunks_changes_nothing() {
    use super::{RandomTickRandom, TickedLayers, tick_chunk};

    // Cane grows at its sixteenth random tick.
    const SPEED: u32 = 600;
    let mut ours = planted();
    let mut every = planted();
    let blocks = |h: &mut crate::command::exec::test_support::Harness| -> Vec<u32> {
        let world = h.world();
        let cells = (28 * 256..80 * 256).map(|at| IVec3::new(at & 15, at >> 8, at >> 4 & 15));
        cells.map(|pos| world.block_at(pos).unwrap()).collect()
    };
    // Whether the sub-chunk from y 48 on is known to hold a block that ticks.
    let lively = |h: &mut crate::command::exec::test_support::Harness| {
        h.world().resource::<TickedLayers>().0[&(0, 0)].lively >> 7 & 1 == 1
    };
    let start = blocks(&mut ours);
    assert_eq!(start, blocks(&mut every));
    let mut changes = 0;
    let mut last = start.clone();
    for tick in 0..150 {
        for h in [&mut ours, &mut every] {
            super::begin(h.world());
        }
        // Up to the leaves at y 65.
        let sections = (65 + 64) / 16 + 1;
        tick_chunk(ours.world(), (0, 0), SPEED);
        tick_with_every_pick(every.world(), SPEED, sections);
        let now = blocks(&mut ours);
        assert!(now == blocks(&mut every), "other blocks in tick {tick}");
        assert!(tick > 0 || !lively(&mut ours), "only air so far");
        changes += usize::from(now != last);
        last = now;
    }
    assert!(changes > 20, "blocks changed in {changes} ticks only");
    // The second block over the border grew from the first, which had to tick there.
    let row = |blocks: &[u32], y: usize| blocks[(y - 28) * 256..(y - 27) * 256].to_vec();
    for y in [48, 49] {
        assert_ne!(row(&start, y), row(&last, y), "nothing grew at y {y}");
    }
    assert!(lively(&mut ours));
    let next = |h: &mut crate::command::exec::test_support::Harness| {
        h.world().resource_mut::<RandomTickRandom>().0.next_u32()
    };
    assert_eq!(next(&mut ours), next(&mut every));
}

/// What a chunk has that ticks is worked out when it changed, and forgotten with it.
#[test]
fn a_chunk_is_looked_through_only_when_it_changed() {
    use super::{TickedLayers, tick_chunk};
    use crate::world::ecs::{ChunkData, ChunkManager};

    let mut h = crate::command::exec::test_support::Harness::new();
    let world = h.world();
    super::begin(world);
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .unwrap();
    world
        .entity_mut(chunk)
        .insert(crate::world::ecs::ChunkStateFlags::default());
    let set = |world: &mut bevy_ecs::prelude::World, y: i32, name: &str| {
        let pos = IVec3::new(1, y, 1);
        crate::server::game::blocks::write_block(world, pos, id(name), false);
    };
    let layers = |world: &bevy_ecs::prelude::World| {
        let layers = world.resource::<TickedLayers>().0.get(&(0, 0)).copied();
        layers.map(|layers| (layers.of, layers.sections, layers.lively))
    };
    set(world, 40, "minecraft:stone");
    tick_chunk(world, (0, 0), 1);
    let (of, sections, lively) = layers(world).unwrap();
    assert_eq!((sections, lively), (7, 0), "nothing ticks in stone");
    tick_chunk(world, (0, 0), 1);
    assert_eq!(layers(world).unwrap().0, of);
    set(world, 70, "minecraft:wheat");
    tick_chunk(world, (0, 0), 1);
    assert_eq!(
        layers(world).map(|(_, sections, lively)| (sections, lively)),
        Some((9, 1 << 8))
    );
    let away = world.entity_mut(chunk).take::<ChunkData>();
    assert!(away.is_some() && layers(world).is_none());
}
