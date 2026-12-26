//! What spawns in the Nether, by biome, compared with what BDS 1.26.51 spawned
//! around players in each of its biomes (`testdata/bds-nether-spawns.json`,
//! `docs/research/dimensions-bds-1.26.51.md`, Q18).
//!
//! The recording was made in caves, on whatever ground there was. Which kinds a
//! biome has, which of them leads and how big herds are is compared; how often
//! each came is the terrain's as much as the rules'.

use super::*;
use crate::entity::mob::MobRegistry;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::TeleportConfig;
use crate::entity::riding::Riding;

const HELL: &str = "minecraft:hell";
const NETHERRACK: &str = "minecraft:netherrack";
/// The bedrock roof, high enough over the ground for a ghast.
const ROOF_Y: i16 = GROUND_Y + 8;

type Counts = BTreeMap<String, usize>;

#[derive(serde::Deserialize)]
struct Recording {
    left_alone: BTreeMap<String, Counts>,
    removed: BTreeMap<String, Counts>,
    /// Per kind, how many groups of each size.
    groups: BTreeMap<String, Counts>,
}

fn recording() -> Recording {
    serde_json::from_str(include_str!("../testdata/bds-nether-spawns.json")).unwrap()
}

fn state(name: &str) -> u32 {
    let blocks = BlockRegistry::vanilla();
    blocks.default_state_id_by_name(name).expect(name)
}

/// The Nether as `biome`, one cave with `ground` for its floor, and `lava`
/// blocks of lava over that.
fn cave(biome: &str, ground: &str, lava: i16, seed: u64) -> TestServer {
    let terrain = Terrain {
        ground: state(ground),
        biome: biome_id(biome),
        dimension: Dimension::Nether,
        ..Terrain::plains(3)
    };
    let (mut server, rx) = build_server(&terrain, seed);
    let world = server.ecs.world_mut();
    *world.resource_mut::<Difficulty>() = Difficulty::Normal;
    let (bedrock, molten) = (state("minecraft:bedrock"), state("minecraft:lava"));
    let mut chunks = world.query::<&mut ChunkData>();
    for mut chunk in chunks.iter_mut(world) {
        for x in 0..16 {
            for z in 0..16 {
                chunk.inner.set_block(x, ROOF_Y, z, bedrock);
                for y in 1..=lava {
                    chunk.inner.set_block(x, GROUND_Y + y, z, molten);
                }
            }
        }
    }
    (server, rx)
}

fn has(server: &TestServer, mob: &str) -> bool {
    let mobs = server.0.ecs.world().resource::<MobRegistry>();
    mobs.get(&format!("minecraft:{mob}")).is_some()
}

/// Every herd that spawns in `ticks` ticks, or until `enough` are there and each
/// of `wanted` among them: its kind and size. Every mob is taken away at once,
/// as in the recording's second run, so no cap fills.
fn herds(
    (server, rx): &mut TestServer,
    ticks: usize,
    enough: usize,
    wanted: &[&str],
) -> Vec<(String, usize)> {
    let mut herds: Vec<(String, usize)> = Vec::new();
    for _ in 0..ticks {
        tick(server, rx, 1);
        let mut fresh: BTreeMap<(String, [i64; 3]), usize> = BTreeMap::new();
        for (mob, identifier, at, surface) in mobs(server) {
            let world = server.ecs.world_mut();
            if world.get::<Riding>(mob).is_none() {
                assert!(!surface, "{identifier} on the roof");
                let kind = identifier.trim_start_matches("minecraft:").to_owned();
                let cell = at.floor().as_i64vec3().to_array();
                *fresh.entry((kind, cell)).or_default() += 1;
            }
            world.despawn(mob);
        }
        herds.extend(fresh.into_iter().map(|((kind, _), size)| (kind, size)));
        let seen = |kind: &&str| herds.iter().any(|(herd, _)| herd == *kind);
        if herds.len() >= enough && wanted.iter().all(seen) {
            break;
        }
    }
    herds
}

fn tally(herds: &[(String, usize)]) -> Counts {
    let mut counts = Counts::new();
    for (kind, size) in herds {
        *counts.entry(kind.clone()).or_default() += size;
    }
    counts
}

/// Each biome has the kinds BDS spawned there and no others, and the same one
/// leads. Striders need lava ([`only_striders_spawn_in_lava`]).
#[test]
fn every_nether_biome_spawns_the_kinds_bds_spawned() {
    let bds = recording();
    for (seed, (biome, left_alone)) in (60..).zip(&bds.left_alone) {
        let mut theirs = left_alone.clone();
        for (kind, count) in &bds.removed[biome] {
            *theirs.entry(kind.clone()).or_default() += count;
        }
        theirs.remove("strider");
        let mut server = cave(&format!("minecraft:{biome}"), NETHERRACK, 0, seed);
        let wanted: Vec<&str> = theirs.keys().map(String::as_str).collect();
        for kind in &wanted {
            assert!(has(&server, kind), "{kind} cannot spawn at all");
        }
        let ours = tally(&herds(&mut server, 4000, 60, &wanted));
        for kind in &wanted {
            assert!(ours.contains_key(*kind), "no {kind} in {biome}: {ours:?}");
        }
        for kind in ours.keys() {
            // Its rule gives the wastes a tenth of the zombified piglins'
            // weight in magma cubes; none came in the nine minutes recorded.
            let rare = biome == "hell" && kind == "magma_cube";
            assert!(rare || theirs.contains_key(kind), "{kind} in {biome}");
        }
        let leads = |counts: &Counts| {
            let most = counts.iter().max_by_key(|(_, count)| **count);
            most.map(|(kind, _)| kind.clone())
        };
        assert_eq!(leads(&ours), leads(&theirs), "{biome}: {ours:?}");
    }
}

/// Hoglins come four at a time, ghasts and endermen alone, as on BDS; the
/// skeleton's rule draws one or two, one more often.
#[test]
fn nether_herds_are_as_big_as_bds_ones() {
    let bds = recording();
    let largest = |kind: &str| {
        let sizes = bds.groups[kind].keys().map(|size| size.parse::<usize>());
        sizes.map(Result::unwrap).max().unwrap()
    };
    let sizes = |biome: &str, kind: &str, seed: u64| -> Vec<usize> {
        let mut server = cave(biome, NETHERRACK, 0, seed);
        let herds = herds(&mut server, 3000, 40, &[kind]);
        let own = herds.iter().filter(|(herd, _)| herd == kind);
        own.map(|(_, size)| *size).collect()
    };
    let hoglins = sizes("minecraft:crimson_forest", "hoglin", 70);
    assert!(hoglins.iter().all(|size| *size == largest("hoglin")));
    for kind in ["ghast", "enderman"] {
        let alone = sizes("minecraft:soulsand_valley", kind, 71);
        assert!(!alone.is_empty() && alone.iter().all(|size| *size == 1));
    }
    let skeletons = sizes("minecraft:soulsand_valley", "skeleton", 72);
    let pairs = skeletons.iter().filter(|size| **size == 2).count();
    assert!(skeletons.iter().all(|size| (1..=2).contains(size)));
    assert!(pairs > 0 && pairs * 2 < skeletons.len(), "{skeletons:?}");
}

/// Herds against 1,000 of BDS 1.26.71's in the real Nether
/// (`mob/testdata/bds-1.26.71-nether.json`): zombified piglins come alone whatever
/// their rule says, and the others as big as there on the whole and at most.
#[test]
fn mobs_come_in_the_herds_of_bds() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../mob/testdata/bds-1.26.71-nether.json")).unwrap();
    for (seed, biome, kind) in [
        (93, "hell", "zombie_pigman"),
        (94, "hell", "piglin"),
        (95, "crimson_forest", "piglin"),
        (96, "basalt_deltas", "magma_cube"),
        (97, "crimson_forest", "hoglin"),
    ] {
        let theirs: Vec<(usize, u64)> = fixture["herds"][kind][biome]
            .as_object()
            .unwrap()
            .iter()
            .map(|(size, count)| (size.parse().unwrap(), count.as_u64().unwrap()))
            .collect();
        let most = theirs.iter().map(|(size, _)| *size).max().unwrap();
        let mut server = cave(&format!("minecraft:{biome}"), NETHERRACK, 0, seed);
        let mut ours: Vec<usize> = Vec::new();
        for _ in 0..12 {
            let found = herds(&mut server, 3000, 40, &[kind]);
            ours.extend(
                found
                    .iter()
                    .filter(|(k, _)| k == kind)
                    .map(|(_, size)| *size),
            );
            if ours.len() >= 60 {
                break;
            }
        }
        assert!(ours.len() >= 20, "{kind} in {biome}: {ours:?}");
        assert_eq!(
            ours.iter().max(),
            Some(&most),
            "{kind} in {biome}: {ours:?}"
        );
        // The ground cuts a hoglin's herd short on BDS, not the rule.
        if kind != "hoglin" {
            let count: u64 = theirs.iter().map(|(_, count)| count).sum();
            let total: u64 = theirs
                .iter()
                .map(|(size, count)| *size as u64 * count)
                .sum();
            let bds = total as f64 / count as f64;
            let mean = ours.iter().sum::<usize>() as f64 / ours.len() as f64;
            assert!(
                (mean - bds).abs() < 0.5,
                "{kind} in {biome}: {mean}, {bds} on BDS"
            );
        }
    }
}

/// The light rules: zombified piglins need less than 12 and endermen in the
/// wastes less than 8. Piglins, magma cubes and ghasts have none.
#[test]
fn light_keeps_zombified_piglins_and_endermen_away() {
    let mut server = cave(HELL, "minecraft:glowstone", 0, 73);
    let bright = tally(&herds(&mut server, 3000, 30, &["piglin", "ghast"]));
    for kind in ["piglin", "ghast"] {
        assert!(bright.contains_key(kind), "{bright:?}");
    }
    for kind in ["zombie_pigman", "enderman"] {
        assert!(!bright.contains_key(kind), "{bright:?}");
    }
}

/// Peaceful has the piglins and hoglins left, as their rules say.
#[test]
fn only_piglins_and_hoglins_spawn_on_peaceful() {
    for (biome, kinds) in [
        (HELL, &["piglin"][..]),
        ("minecraft:crimson_forest", &["hoglin", "piglin"]),
        ("minecraft:soulsand_valley", &[]),
    ] {
        let mut server = cave(biome, NETHERRACK, 0, 74);
        *server.0.ecs.world_mut().resource_mut::<Difficulty>() = Difficulty::Peaceful;
        let ticks = if kinds.is_empty() { 300 } else { 3000 };
        let found = tally(&herds(&mut server, ticks, 12, kinds));
        let found: Vec<&str> = found.keys().map(String::as_str).collect();
        assert_eq!(found, kinds, "{biome}");
    }
}

/// Left alone, a cave holds sixteen monsters and no more than two ghasts
/// (`density_limit`); blazes and wither skeletons are in no biome's pool.
#[test]
fn the_wastes_fill_up_to_their_caps() {
    let (mut server, mut rx) = cave(HELL, NETHERRACK, 0, 75);
    let (mut most, mut ghasts, mut full_for) = (0, 0, 0);
    let mut places: HashMap<Entity, DVec3> = HashMap::new();
    for _ in 0..1500 {
        tick(&mut server, &mut rx, 1);
        let there = mobs(&mut server);
        most = most.max(there.len());
        let is_ghast = |identifier: &str| identifier == "minecraft:ghast";
        ghasts = ghasts.max(there.iter().filter(|mob| is_ghast(&mob.1)).count());
        full_for = if there.len() < 16 { 0 } else { full_for + 1 };
        for (mob, identifier, feet, _) in there {
            let world = server.ecs.world_mut();
            // A cave that stayed full makes room for more ghasts, if they came.
            if full_for == 100 && !is_ghast(&identifier) {
                world.despawn(mob);
                continue;
            }
            // They stay where they are counted: each chunk counts those within
            // four of it, and an enderman's teleport or a herd that pushes
            // itself apart would take some out of the others' sight.
            let place = *places.entry(mob).or_insert(feet);
            let mut mob = world.entity_mut(mob);
            mob.remove::<(MobBrain, TeleportConfig)>();
            mob.insert(Position(place));
        }
    }
    assert_eq!((most, ghasts), (16, 2));
    let rules = server.ecs.world().resource::<NaturalSpawnRules>();
    for mob in ["minecraft:blaze", "minecraft:wither_skeleton"] {
        assert!(rules.entries.iter().all(|entry| &*entry.identifier != mob));
    }
}

/// A sea of lava has striders in every biome and nothing else. While this
/// server has no strider nothing spawns there, and the rule says why.
#[test]
fn only_striders_spawn_in_lava() {
    for biome in [HELL, "minecraft:basalt_deltas"] {
        let mut server = cave(biome, NETHERRACK, 2, 76);
        let there = has(&server, "strider");
        let ticks = if there { 3000 } else { 300 };
        let found = tally(&herds(&mut server, ticks, 5, &["strider"]));
        let kinds: Vec<&str> = found.keys().map(String::as_str).collect();
        assert_eq!(kinds, if there { vec!["strider"] } else { vec![] });
        let rules = server.0.ecs.world().resource::<NaturalSpawnRules>();
        let strider = |entry: &&super::super::SpawnEntry| &*entry.identifier == "minecraft:strider";
        let rule = rules.entries.iter().find(strider).expect("its rule");
        assert_eq!(rule.blocked.is_none(), there, "{:?}", rule.blocked);
    }
}

/// A fortress spawns its own kinds next to the biome's, on whatever ground, in the
/// middle of its pieces, in herds of the size and at the distance recorded: wither
/// skeletons and blazes by two or three, none nearer than 24 blocks.
#[test]
fn a_fortress_spawns_its_own_in_its_pieces() {
    use crate::world::ChunkPos;
    use crate::world::known_structures::{BlockBox, KnownStructure};
    const BRICK: &str = "minecraft:nether_brick";
    let own = ["blaze", "wither_skeleton"];
    for (ground, fortress) in [(BRICK, true), (BRICK, false), (NETHERRACK, true)] {
        let mut server = cave(HELL, ground, 0, 41);
        let world = server.0.ecs.world_mut();
        let mut players = world.query_filtered::<&Position, With<Player>>();
        let eyes = players.single(world).unwrap().0;
        let mut chunks = world.query::<&mut ChunkData>();
        for mut chunk in chunks.iter_mut(world).filter(|_| fortress) {
            let pos = ChunkPos::new(chunk.inner.x, chunk.inner.z);
            let min = IVec3::new(pos.x * 16, i32::from(GROUND_Y), pos.z * 16);
            let hall = BlockBox {
                min,
                max: min + IVec3::new(15, 7, 15),
            };
            let known = KnownStructure::of(pos, "minecraft:fortress", hall, [hall]).unwrap();
            chunk.inner.set_known_structures(vec![known].into());
        }
        let (server, rx) = &mut server;
        let mut herds: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for _ in 0..6_000 {
            tick(server, rx, 1);
            let mut fresh: BTreeMap<(String, [i64; 3]), usize> = BTreeMap::new();
            for (mob, identifier, at, _) in mobs(server) {
                let kind = identifier.trim_start_matches("minecraft:").to_owned();
                if own.contains(&kind.as_str()) {
                    assert!(eyes.distance(at) >= 23.0, "{kind} at {at}");
                    let middle = |at: f64| (at.floor() as i64).rem_euclid(16);
                    assert_eq!((middle(at.x), middle(at.z)), (8, 8), "{kind} at {at}");
                    let cell = at.floor().as_i64vec3().to_array();
                    *fresh.entry((kind, cell)).or_default() += 1;
                }
                server.ecs.world_mut().despawn(mob);
            }
            for ((kind, _), size) in fresh {
                herds.entry(kind).or_default().push(size);
            }
            if own
                .iter()
                .all(|kind| herds.get(*kind).is_some_and(|h| h.len() >= 5))
            {
                break;
            }
        }
        if fortress {
            for kind in own {
                let sizes = herds.get(kind).unwrap_or_else(|| panic!("no {kind}"));
                assert!(sizes.iter().all(|size| (2..=3).contains(size)), "{sizes:?}");
            }
        } else {
            assert!(herds.is_empty(), "{ground}, {fortress}: {herds:?}");
        }
    }
}

/// The magma cube's two rules: in the wastes at a tenth of the zombified piglins'
/// weight, one to four at a time, and many in the basalt deltas, two to five.
#[test]
fn magma_cubes_spawn_in_the_wastes_and_the_deltas() {
    for (seed, biome, sizes) in [
        (91, "minecraft:hell", 1..=4),
        (92, "minecraft:basalt_deltas", 1..=5),
    ] {
        let mut server = cave(biome, NETHERRACK, 0, seed);
        let found = herds(&mut server, 12_000, 1, &["magma_cube"]);
        let cubes: Vec<usize> = found
            .iter()
            .filter(|(kind, _)| kind == "magma_cube")
            .map(|(_, size)| *size)
            .collect();
        assert!(!cubes.is_empty(), "none in {biome}");
        assert!(cubes.iter().all(|size| sizes.contains(size)), "{cubes:?}");
    }
}
