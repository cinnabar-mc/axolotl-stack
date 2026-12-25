//! Fish and squids spawning in water by their rules: their biomes, the
//! water and depth they need, their herds and their caps.

use super::*;
use crate::entity::definition::metadata::EntityMetadata;

const WATER_MOBS: [&str; 6] = [
    "minecraft:cod",
    "minecraft:salmon",
    "minecraft:tropicalfish",
    "minecraft:pufferfish",
    "minecraft:squid",
    "minecraft:glow_squid",
];

/// A peaceful sea of `biome`, `depth` blocks of water over the ground layer.
fn sea(
    biome: &str,
    radius: i32,
    depth: i16,
    seed: u64,
) -> (GameServer, mpsc::Receiver<jolyne::valentine::McpePacket>) {
    let terrain = Terrain {
        ground: *blocks::STONE,
        biome: biome_id(biome),
        ..Terrain::plains(radius)
    };
    let (mut server, rx) = build_server(&terrain, seed);
    let world = server.ecs.world_mut();
    *world.resource_mut::<Difficulty>() = Difficulty::Peaceful;
    fill(world, GROUND_Y + 1..=GROUND_Y + depth, *blocks::WATER);
    (server, rx)
}

/// Set whole layers of every chunk.
fn fill(world: &mut World, layers: std::ops::RangeInclusive<i16>, state: u32) {
    let mut chunks = world.query::<&mut ChunkData>();
    for mut chunk in chunks.iter_mut(world) {
        for y in layers.clone() {
            for x in 0..16 {
                for z in 0..16 {
                    chunk.inner.set_block(x, y, z, state);
                }
            }
        }
    }
}

/// A herd as it spawned: its kind, feet and what each member looks like.
struct Spawned {
    identifier: String,
    feet: DVec3,
    surface: bool,
    looks: Vec<String>,
}

fn look(world: &World, mob: Entity) -> String {
    use jolyne::valentine::actor_data_i_ds as ids;
    let metadata = world.get::<EntityMetadata>(mob).unwrap();
    [
        ids::VARIANT,
        ids::MARK_VARIANT,
        ids::COLOR_INDEX,
        ids::COLOR_2_INDEX,
    ]
    .iter()
    .map(|&key| format!("{:?} ", metadata.get(key)))
    .collect()
}

/// Every herd that spawns in `ticks` ticks. Each is removed again at once,
/// so the caps never fill.
fn herds(
    server: &mut GameServer,
    rx: &mut mpsc::Receiver<jolyne::valentine::McpePacket>,
    ticks: usize,
) -> Vec<Spawned> {
    let mut out: Vec<Spawned> = Vec::new();
    for _ in 0..ticks {
        tick(server, rx, 1);
        let fresh = mobs(server);
        let first = out.len();
        for (mob, identifier, feet, surface) in fresh {
            let world = server.ecs.world_mut();
            let looks = look(world, mob);
            world.despawn(mob);
            match out[first..]
                .iter_mut()
                .find(|herd| herd.identifier == identifier && herd.feet == feet)
            {
                Some(herd) => herd.looks.push(looks),
                None => out.push(Spawned {
                    identifier,
                    feet,
                    surface,
                    looks: vec![looks],
                }),
            }
        }
    }
    out
}

fn kinds(herds: &[Spawned]) -> std::collections::BTreeSet<&str> {
    herds.iter().map(|herd| &*herd.identifier).collect()
}

#[test]
fn a_cool_sea_spawns_schools_of_cod_and_salmon_and_squids() {
    let (mut server, mut rx) = sea("minecraft:ocean", 6, 6, 11);
    let sizes = herd_sizes(&server);
    let herds = herds(&mut server, &mut rx, 1500);
    assert_eq!(
        kinds(&herds),
        ["minecraft:cod", "minecraft:salmon", "minecraft:squid"].into()
    );
    let eye = DVec3::new(
        8.5,
        f64::from(GROUND_Y + 1) + crate::entity::PLAYER_EYE_HEIGHT,
        8.5,
    );
    for herd in &herds {
        let (id, count) = (&herd.identifier, herd.looks.len() as i32);
        assert!((1..=sizes[id].1).contains(&count), "{id}: {count}");
        // On the sea floor, in the water, and counted as surface mobs.
        assert_eq!(herd.feet.y, f64::from(GROUND_Y + 1), "{id}");
        assert!(herd.surface, "{id}");
        let distance = herd.feet.distance(eye);
        if id != "minecraft:squid" {
            assert!((11.0..=33.0).contains(&distance), "{id} at {distance}");
        }
    }
    assert!(
        herds
            .iter()
            .any(|herd| herd.identifier == "minecraft:cod" && herd.looks.len() >= 4),
        "no school of cod"
    );
}

/// The drowned's spawn rule for the ocean: groups under water in the dark,
/// none on peaceful.
#[test]
fn a_night_sea_spawns_groups_of_drowned_unless_it_is_peaceful() {
    for (difficulty, spawns) in [(Difficulty::Easy, true), (Difficulty::Peaceful, false)] {
        let (mut server, mut rx) = sea("minecraft:ocean", 4, 6, 14);
        let world = server.ecs.world_mut();
        *world.resource_mut::<Difficulty>() = difficulty;
        world.resource_mut::<WorldTime>().ticks = MIDNIGHT;
        let mut groups = herds(&mut server, &mut rx, 400);
        groups.retain(|herd| herd.identifier == "minecraft:drowned");
        assert_eq!(!groups.is_empty(), spawns, "{difficulty:?}");
        for group in &groups {
            assert!((1..=4).contains(&group.looks.len()));
            assert_eq!(group.feet.y, f64::from(GROUND_Y + 1), "on the sea floor");
        }
        let largest = groups.iter().map(|group| group.looks.len()).max();
        assert!(!spawns || largest >= Some(2), "{largest:?}");
    }
}

#[test]
fn a_warm_sea_spawns_tropical_fish_that_look_alike_and_pufferfish() {
    let (mut server, mut rx) = sea("minecraft:warm_ocean", 6, 6, 12);
    let herds = herds(&mut server, &mut rx, 1500);
    assert_eq!(
        kinds(&herds),
        [
            "minecraft:pufferfish",
            "minecraft:squid",
            "minecraft:tropicalfish"
        ]
        .into()
    );
    // Herds of over three come from the rule that names one kind of fish for
    // the whole herd.
    let schools: Vec<&Spawned> = herds
        .iter()
        .filter(|herd| herd.identifier == "minecraft:tropicalfish" && herd.looks.len() > 3)
        .collect();
    for school in &schools {
        assert!(
            school.looks.iter().all(|look| *look == school.looks[0]),
            "a mixed school: {:?}",
            school.looks
        );
    }
    let kinds: std::collections::BTreeSet<&String> =
        schools.iter().map(|school| &school.looks[0]).collect();
    assert!(kinds.len() > 1, "{} schools of one kind", schools.len());
}

#[test]
fn no_water_mob_spawns_on_a_dry_sea_floor() {
    let (mut server, mut rx) = sea("minecraft:ocean", 6, 0, 11);
    let herds = herds(&mut server, &mut rx, 1500);
    let found: Vec<&str> = kinds(&herds)
        .into_iter()
        .filter(|id| WATER_MOBS.contains(id))
        .collect();
    assert!(found.is_empty(), "{found:?}");
}

/// Glow squids need water underground, at a spawn block of y 30 or less.
#[test]
fn glow_squids_spawn_in_deep_underground_water_only() {
    let (mut server, mut rx) = sea("minecraft:plains", 6, 0, 13);
    let world = server.ecs.world_mut();
    for floor in [10, 40] {
        fill(world, floor..=floor, *blocks::STONE);
        fill(world, floor + 1..=floor + 4, *blocks::WATER);
        fill(world, floor + 5..=floor + 5, *blocks::STONE);
    }
    let herds = herds(&mut server, &mut rx, 1500);
    let squids: Vec<&Spawned> = herds
        .iter()
        .filter(|herd| herd.identifier == "minecraft:glow_squid")
        .collect();
    assert!(!squids.is_empty(), "no glow squid spawned");
    for herd in squids {
        assert_eq!(herd.feet.y, 11.0);
        assert!(!herd.surface);
        assert!(herd.looks.len() <= 4);
    }
}

/// `density_limit` holds each kind of fish, and the water animal cap all of
/// them.
#[test]
fn a_full_sea_spawns_no_more_fish() {
    // Radius 2: every census area covers the whole world.
    let (mut server, mut rx) = sea("minecraft:ocean", 2, 6, 14);
    let mut peak = 0;
    for _ in 0..150 {
        tick(&mut server, &mut rx, 20);
        let count = |id: &str, all: &[(Entity, String, DVec3, bool)]| {
            all.iter().filter(|mob| mob.1 == id).count()
        };
        let all = mobs(&mut server);
        let (cod, salmon) = (
            count("minecraft:cod", &all),
            count("minecraft:salmon", &all),
        );
        assert!(cod <= 20 && salmon <= 10, "{cod} cod, {salmon} salmon");
        assert!(count("minecraft:squid", &all) <= 4);
        peak = peak.max(cod);
    }
    assert!(peak >= 4, "at most {peak} cod at a time");
}
