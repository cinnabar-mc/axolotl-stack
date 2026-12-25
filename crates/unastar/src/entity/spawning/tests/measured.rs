//! Natural spawning around a still player against BDS 1.26.51
//! (`unastar-data/data/measured/mobs/spawning.json`, made by
//! `tools/bds-sweep/backlog_tables.py natural`): which mobs come by
//! themselves onto a platform of one block, how many in 6,000 ticks, how near
//! and in groups of how many. Everything new is taken away at once, there and
//! here, so no cap ever fills.
//!
//! Spawns are drawn by lot and BDS played each platform once, so the count of
//! all mobs may be off by a factor of two and a half, and a kind has to come
//! here only if BDS had it in five groups.

use serde::Deserialize;

use super::*;

/// Platforms known to differ and not mended yet; see
/// `docs/research/differences-found.md`.
const OPEN: &[&str] = &[];

const TICKS: usize = 6000;

#[derive(Deserialize)]
struct Came {
    spawned: usize,
    /// How many came in one tick, the most first.
    groups: Vec<usize>,
    /// The nearest and the farthest, in blocks from the player's feet.
    away: [f64; 2],
}

#[derive(Deserialize)]
struct Platform {
    mobs: BTreeMap<String, Came>,
}

#[derive(Deserialize)]
struct Table {
    platforms: BTreeMap<String, Platform>,
}

/// The ground, the time and whether a roof is over it, by the platform's name.
/// `None` for the one whose mobs stayed.
fn setting(name: &str) -> Option<(&'static str, i64, bool)> {
    Some(match name {
        "grass_block_midnight" => ("minecraft:grass_block", MIDNIGHT, false),
        "grass_block_noon" => ("minecraft:grass_block", NOON, false),
        "sand_midnight" => ("minecraft:sand", MIDNIGHT, false),
        "mycelium_midnight" => ("minecraft:mycelium", MIDNIGHT, false),
        "stone_midnight" => ("minecraft:stone", MIDNIGHT, false),
        "roof" => ("minecraft:grass_block", NOON, true),
        "kept" => return None,
        other => panic!("a platform nobody set up here: {other}"),
    })
}

/// What came here in as many ticks: by kind, the size of each group and the
/// distance of the nearest.
fn played(ground: &str, time: i64, roof: bool) -> BTreeMap<String, (Vec<usize>, f64)> {
    let terrain = Terrain {
        ground: BlockRegistry::vanilla()
            .default_state_id_by_name(ground)
            .expect(ground),
        roof,
        ..Terrain::plains(4)
    };
    let (mut server, mut rx) = monster_server_seeded(&terrain, time, Difficulty::Normal, 501);
    let player = DVec3::new(8.5, f64::from(GROUND_Y + 1), 8.5);
    let mut came: BTreeMap<String, (Vec<usize>, f64)> = BTreeMap::new();
    for _ in 0..TICKS {
        tick(&mut server, &mut rx, 1);
        let mut groups: BTreeMap<String, usize> = BTreeMap::new();
        for (mob, kind, at, _) in mobs(&mut server) {
            let kind = kind.trim_start_matches("minecraft:").to_owned();
            *groups.entry(kind.clone()).or_default() += 1;
            let nearest = &mut came.entry(kind).or_insert((Vec::new(), f64::INFINITY)).1;
            *nearest = nearest.min(at.distance(player));
            server.ecs.world_mut().despawn(mob);
        }
        for (kind, count) in groups {
            came.get_mut(&kind).expect("just entered").0.push(count);
        }
        server.ecs.world_mut().resource_mut::<WorldTime>().ticks = time;
    }
    came
}

#[test]
fn the_same_mobs_come_as_often_and_as_near_as_on_bds() {
    let table: Table = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/spawning.json"
    )))
    .expect("the platforms read");
    let mut wrong: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (name, platform) in &table.platforms {
        let Some((ground, time, roof)) = setting(name) else {
            continue;
        };
        let ours = played(ground, time, roof);
        let mut said = Vec::new();
        let there: usize = platform.mobs.values().map(|came| came.spawned).sum();
        let here: usize = ours.values().flat_map(|(groups, _)| groups).sum();
        if here * 5 + 25 < there * 2 || there * 5 + 25 < here * 2 {
            said.push(format!("{here} mobs here, {there} on BDS"));
        }
        for (kind, came) in &platform.mobs {
            match ours.get(kind) {
                None if came.groups.len() >= 5 => {
                    said.push(format!("no {kind} here, {} on BDS", came.spawned));
                }
                Some((groups, nearest)) => {
                    let most = groups.iter().max().copied().unwrap_or(0);
                    if came.groups.len() >= 5 && most > came.groups[0] * 2 {
                        said.push(format!("{most} {kind} at once, {} on BDS", came.groups[0]));
                    }
                    if came.groups.len() >= 20 && *nearest < came.away[0] - 4.0 {
                        said.push(format!(
                            "a {kind} {nearest:.1} away, {} on BDS",
                            came.away[0]
                        ));
                    }
                }
                None => {}
            }
        }
        for (kind, (groups, _)) in &ours {
            if groups.len() >= 10 && !platform.mobs.contains_key(kind) {
                said.push(format!("{} groups of {kind}, none on BDS", groups.len()));
            }
        }
        if !said.is_empty() {
            wrong.insert(name, said);
        }
    }
    let found: Vec<&str> = wrong.keys().copied().collect();
    assert_eq!(found, OPEN, "{wrong:#?}");
}
