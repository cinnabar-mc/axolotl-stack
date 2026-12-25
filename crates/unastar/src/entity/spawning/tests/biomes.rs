//! What comes by itself in each biome, by day and by night, against BDS 1.26.51
//! (`unastar-data/data/measured/mobs/biomes.json`, made by
//! `tools/bds-sweep/census_tables.py biomes`).
//!
//! BDS had a floor of one block over each biome for 900 ticks at midnight and
//! 900 at noon. Its floors cross the borders of biomes, so how many came in
//! one says nothing; what share of the groups is of which kind does.

use super::*;

/// `<place>: <kind> …` of what differs and waits; see
/// `docs/research/differences-found.md`.
const OPEN: &[&str] = &[];

const TICKS: usize = 1500;

/// Groups by kind: how many came in each tick any did.
type Groups = BTreeMap<String, Vec<usize>>;

fn played(biome: &str, ground: &str, time: i64) -> Groups {
    let terrain = Terrain {
        ground: BlockRegistry::vanilla()
            .default_state_id_by_name(&format!("minecraft:{ground}"))
            .expect(ground),
        biome: biome_id(&format!("minecraft:{biome}")),
        ..Terrain::plains(4)
    };
    let (mut server, mut rx) = monster_server_seeded(&terrain, time, Difficulty::Normal, 611);
    let mut came = Groups::new();
    for _ in 0..TICKS {
        tick(&mut server, &mut rx, 1);
        let mut now: BTreeMap<String, usize> = BTreeMap::new();
        for (mob, kind, ..) in mobs(&mut server) {
            let kind = kind.trim_start_matches("minecraft:").to_owned();
            *now.entry(kind).or_default() += 1;
            server.ecs.world_mut().despawn(mob);
        }
        for (kind, count) in now {
            came.entry(kind).or_default().push(count);
        }
        server.ecs.world_mut().resource_mut::<WorldTime>().ticks = time;
    }
    came
}

/// The places of one part of the table. Every kind has the share of the groups
/// it has on BDS, within 5.5 deviations and three groups (some 400 shares: a
/// right server fails one in more than 1,000 runs), and no more groups are half
/// as large again as the largest there than BDS's own number of them can hide.
///
/// What this cannot show: where BDS had 8 to 30 groups in all, a kind can come
/// twice as often without a word, for the three groups allowed are as many as
/// it had. Smaller groups than BDS's are not looked for. And how much comes in
/// all is not compared: BDS's floors reached into other biomes, so how much
/// ground its groups had is not known.
fn places_of_part(part: usize) {
    const PARTS: usize = 14;
    let table: BTreeMap<String, BTreeMap<String, Groups>> =
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/measured/mobs/biomes.json"
        )))
        .expect("the biomes read");
    assert!(table["places"].len() >= 60);
    let mut found = Vec::new();
    for (place, bds) in table["places"].iter().skip(part).step_by(PARTS) {
        let [biome, ground, time] = place.split(", ").collect::<Vec<_>>()[..] else {
            panic!("{place}");
        };
        // Water needs a depth, and is asked in `super::water`.
        if ground == "water" {
            continue;
        }
        let ours = played(biome, ground, if time == "noon" { NOON } else { MIDNIGHT });
        let all = |groups: &Groups| groups.values().map(Vec::len).sum::<usize>() as f64;
        let (n, m) = (all(&ours), all(bds));
        if n == 0.0 {
            found.push(format!("{place}: nothing comes here, {m} groups on BDS"));
            continue;
        }
        let kinds: std::collections::BTreeSet<&String> = ours.keys().chain(bds.keys()).collect();
        for kind in kinds {
            let count = |groups: &Groups| groups.get(kind).map_or(0, Vec::len) as f64;
            let (mine, theirs) = (count(&ours), count(bds));
            let whole = (mine + theirs) / (n + m);
            let deviation = (whole * (1.0 - whole) * (1.0 / n + 1.0 / m)).sqrt();
            if (mine / n - theirs / m).abs() > 5.5 * deviation + 3.0 / m {
                found.push(format!(
                    "{place}: {kind} {mine} of {n} groups, BDS {theirs} of {m}"
                ));
            }
            // Of BDS's groups none was larger than its largest: so many of
            // ours may be half as large again as would have shown there but
            // once in 1,000.
            if let (Some(sizes), Some(largest)) = (
                ours.get(kind),
                bds.get(kind).and_then(|sizes| sizes.iter().max()),
            ) {
                let larger = sizes.iter().filter(|size| *size * 2 > largest * 3).count() as f64;
                if larger / mine > 1.0 - 0.001f64.powf(1.0 / theirs) {
                    found.push(format!(
                        "{place}: {larger} of {mine} {kind} groups above BDS's {largest}, of {theirs}"
                    ));
                }
            }
        }
    }
    let new: Vec<_> = found
        .iter()
        .filter(|line| !OPEN.contains(&line.as_str()))
        .collect();
    assert!(new.is_empty(), "differ from BDS: {new:#?}");
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_1_of_14() {
    places_of_part(0);
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_2_of_14() {
    places_of_part(1);
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_3_of_14() {
    places_of_part(2);
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_4_of_14() {
    places_of_part(3);
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_5_of_14() {
    places_of_part(4);
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_6_of_14() {
    places_of_part(5);
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_7_of_14() {
    places_of_part(6);
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_8_of_14() {
    places_of_part(7);
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_9_of_14() {
    places_of_part(8);
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_10_of_14() {
    places_of_part(9);
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_11_of_14() {
    places_of_part(10);
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_12_of_14() {
    places_of_part(11);
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_13_of_14() {
    places_of_part(12);
}

#[test]
fn each_biome_brings_what_it_brings_on_bds_14_of_14() {
    places_of_part(13);
}
