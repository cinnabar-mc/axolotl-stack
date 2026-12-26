//! Fish and squids spawning in water by their rules: their biomes, the
//! water and depth they need, their herds and their caps.

use super::*;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::SpawnEntityConfig;

const WATER_MOBS: [&str; 8] = [
    "minecraft:cod",
    "minecraft:dolphin",
    "minecraft:nautilus",
    "minecraft:salmon",
    "minecraft:tropicalfish",
    "minecraft:pufferfish",
    "minecraft:squid",
    "minecraft:glow_squid",
];

/// A peaceful sea of `biome`, `depth` blocks of water over the ground layer.
pub(super) fn sea(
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
pub(super) fn fill(world: &mut World, layers: std::ops::RangeInclusive<i16>, state: u32) {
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
pub(super) struct Spawned {
    pub(super) identifier: String,
    pub(super) feet: DVec3,
    surface: bool,
    pub(super) looks: Vec<String>,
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
pub(super) fn herds(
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
    let mut found = kinds(&herds);
    // Rare here: see the dolphins' own test.
    found.remove("minecraft:dolphin");
    assert_eq!(
        found,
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
        // The squid's and the dolphin's rules name no distance.
        if !["minecraft:squid", "minecraft:dolphin"].contains(&id.as_str()) {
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
    let mut found = kinds(&herds);
    found.remove("minecraft:dolphin");
    assert_eq!(
        found,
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

/// Herds of `wanted` until there are `enough`, for at most `ticks` ticks.
fn herds_of(
    server: &mut GameServer,
    rx: &mut mpsc::Receiver<jolyne::valentine::McpePacket>,
    wanted: &str,
    enough: usize,
    ticks: usize,
) -> Vec<Spawned> {
    let mut found = Vec::new();
    for _ in 0..ticks.div_ceil(100) {
        let fresh = herds(server, rx, 100);
        found.extend(fresh.into_iter().filter(|herd| herd.identifier == wanted));
        if found.len() >= enough {
            break;
        }
    }
    found
}

/// Dolphins spawn three to five at a time in a sea that is not cold.
#[test]
fn dolphins_spawn_in_the_ocean_and_not_in_the_cold() {
    let (mut server, mut rx) = sea("minecraft:ocean", 6, 6, 21);
    let pods = herds_of(&mut server, &mut rx, "minecraft:dolphin", 2, 20_000);
    assert!(!pods.is_empty(), "no dolphin in the ocean");
    for pod in &pods {
        assert!((1..=5).contains(&pod.looks.len()), "{}", pod.looks.len());
        assert_eq!(pod.feet.y, f64::from(GROUND_Y + 1));
        assert!(pod.surface);
    }
    let (mut server, mut rx) = sea("minecraft:cold_ocean", 6, 6, 22);
    let cold = herds_of(&mut server, &mut rx, "minecraft:dolphin", 1, 3_000);
    assert!(cold.is_empty());
}

/// Nautiluses spawn alone on the floor of an ocean between y 38 and 58, not in
/// a shallow sea.
#[test]
fn nautiluses_spawn_deep_in_the_ocean() {
    let (mut server, mut rx) = sea("minecraft:deep_ocean", 6, 0, 25);
    let world = server.ecs.world_mut();
    fill(world, 39..=39, *blocks::STONE);
    fill(world, 40..=GROUND_Y + 1, *blocks::WATER);
    let found = herds_of(&mut server, &mut rx, "minecraft:nautilus", 2, 20_000);
    assert!(!found.is_empty(), "no nautilus in the deep ocean");
    for herd in &found {
        assert_eq!((herd.feet.y, herd.looks.len()), (40.0, 1));
        assert!(herd.surface);
    }
    let (mut server, mut rx) = sea("minecraft:deep_ocean", 6, 6, 26);
    let shallow = herds_of(&mut server, &mut rx, "minecraft:nautilus", 1, 3_000);
    assert!(shallow.is_empty());
}

/// A mob without a spawn rule counts toward the cap its definition's
/// `spawn_category` names; a rule goes before the definition.
#[test]
fn a_zombie_nautilus_counts_as_a_monster() {
    use unastar_data::actor_identifiers::ActorType;

    use crate::entity::spawning::Category;
    let (server, _rx) = sea("minecraft:deep_ocean", 6, 0, 27);
    let rules = server.ecs.world().resource::<NaturalSpawnRules>();
    for (mob, category) in [
        (ActorType::ZombieNautilus, Some(Category::Monster)),
        // `water_creature` in its definition, `animal` in its rule.
        (ActorType::Nautilus, Some(Category::Animal)),
        (ActorType::IronGolem, None),
    ] {
        assert_eq!(rules.category(mob.name()), category, "{mob:?}");
    }
}

/// The guardian's rule asks for water and nothing else: it names neither the
/// surface nor the underground, so the spawn cycle, which always spawns in one
/// of the two, never draws it. BDS spawns guardians in ocean monuments only.
#[test]
fn no_guardian_spawns_outside_a_monument() {
    let (mut server, mut rx) = sea("minecraft:deep_ocean", 6, 20, 24);
    let world = server.ecs.world_mut();
    *world.resource_mut::<Difficulty>() = Difficulty::Normal;
    let rules = world.resource::<NaturalSpawnRules>();
    let own: Vec<_> = rules
        .entries
        .iter()
        .filter(|entry| &*entry.identifier == "minecraft:guardian")
        .collect();
    assert_eq!(own.len(), 1);
    assert!(own[0].underwater && !own[0].surface && !own[0].underground);
    assert_eq!(own[0].blocked, None, "it can spawn");
    let found = herds_of(&mut server, &mut rx, "minecraft:guardian", 1, 2_000);
    assert!(found.is_empty());
}

/// In a monument they do, in the middle of its part in a chunk.
#[test]
fn guardians_spawn_in_a_monument() {
    let (mut server, mut rx) = sea("minecraft:deep_ocean", 6, 20, 25);
    let world = server.ecs.world_mut();
    *world.resource_mut::<Difficulty>() = Difficulty::Normal;
    put_structure(world, "minecraft:monument");
    let found = herds_of(&mut server, &mut rx, "minecraft:guardian", 3, 3_000);
    assert!(!found.is_empty());
    for herd in &found {
        assert!((1..=4).contains(&herd.looks.len()), "{}", herd.looks.len());
        assert!(in_the_middle(herd.feet), "{}", herd.feet);
    }
}

/// Axolotls spawn underground in the water of a lush cave, over clay. The
/// herd's young are born with a coat, so none of them is blue.
#[test]
fn axolotls_spawn_over_clay_in_lush_caves() {
    use jolyne::valentine::actor_data_i_ds::VARIANT;
    let clay = crate::registry::BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:clay")
        .unwrap();
    for (floor, spawns) in [(clay, true), (*blocks::STONE, false)] {
        let (mut server, mut rx) = sea("minecraft:lush_caves", 6, 0, 23);
        let world = server.ecs.world_mut();
        fill(world, 10..=10, floor);
        fill(world, 11..=14, *blocks::WATER);
        fill(world, 15..=15, *blocks::STONE);
        let ticks = if spawns { 20_000 } else { 3_000 };
        let mut found = 0;
        for _ in 0..ticks {
            tick(&mut server, &mut rx, 1);
            for (mob, identifier, feet, surface) in mobs(&mut server) {
                let world = server.ecs.world_mut();
                if identifier == "minecraft:axolotl" {
                    found += 1;
                    assert_eq!((feet.y, surface), (11.0, false));
                    let metadata = world.get::<EntityMetadata>(mob).unwrap();
                    let coat =
                        crate::entity::mob::components::variant::appearance_id(metadata, VARIANT);
                    assert!((0..=3).contains(&coat.unwrap()), "{coat:?}");
                }
                world.despawn(mob);
            }
            if found >= 6 {
                break;
            }
        }
        assert_eq!(found > 0, spawns, "{found} axolotls");
    }
}

/// `disallow_spawns_in_bubble`: an axolotl's place is refused in a bubble column,
/// a glow squid's, whose rule does not say so, is not.
#[test]
fn an_axolotl_does_not_spawn_in_a_bubble_column() {
    use super::super::position::spawn_position_ok;
    let (mut server, _rx) = sea("minecraft:lush_caves", 6, 8, 31);
    // The chunks around tick from the first tick on.
    server.tick();
    let registry = BlockRegistry::vanilla();
    let state = |name: &str| registry.default_state_id_by_name(name).unwrap();
    let world = server.ecs.world_mut();
    let rules = world.resource::<NaturalSpawnRules>().clone();
    let players = [DVec3::new(40.5, 64.0, 0.5)];
    for (identifier, avoids) in [("minecraft:axolotl", true), ("minecraft:glow_squid", false)] {
        let mut entry = rules
            .entries
            .iter()
            .find(|entry| &*entry.identifier == identifier)
            .expect(identifier)
            .clone();
        assert_eq!(entry.avoids_bubbles, avoids, "{identifier}");
        // The kind of ground is another test's.
        entry.on_blocks = Default::default();
        entry.above_blocks = None;
        for (name, bubbles) in [
            ("minecraft:water", false),
            ("minecraft:bubble_column", true),
        ] {
            fill(world, 65..=70, state(name));
            let feet = IVec3::new(8, 66, 8);
            let fits = spawn_position_ok(world, registry, &entry, feet, 8, &players);
            assert_eq!(fits, !(avoids && bubbles), "{identifier} in {name}");
        }
    }
}

/// Every condition of the vanilla rules is one this server evaluates.
#[test]
fn every_vanilla_spawn_rule_is_understood() {
    let (server, _rx) = build_server(&Terrain::plains(1), 32);
    let rules = server.ecs.world().resource::<NaturalSpawnRules>();
    let left: Vec<_> = rules
        .unsupported
        .iter()
        .map(|e| (&e.source, &e.reason))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// The drowned's rules for a river, where they come alone, and for the water of a
/// dripstone cave.
#[test]
fn drowned_spawn_in_rivers_and_dripstone_caves() {
    let (mut server, mut rx) = sea("minecraft:river", 6, 6, 41);
    let world = server.ecs.world_mut();
    *world.resource_mut::<Difficulty>() = Difficulty::Easy;
    world.resource_mut::<WorldTime>().ticks = MIDNIGHT;
    let alone = herds_of(&mut server, &mut rx, "minecraft:drowned", 5, 12_000);
    assert!(!alone.is_empty(), "none in the river");
    for herd in &alone {
        assert_eq!(herd.looks.len(), 1);
        assert!(herd.surface);
    }

    let (mut server, mut rx) = sea("minecraft:dripstone_caves", 6, 0, 42);
    let world = server.ecs.world_mut();
    *world.resource_mut::<Difficulty>() = Difficulty::Easy;
    fill(world, 10..=10, *blocks::STONE);
    fill(world, 11..=14, *blocks::WATER);
    fill(world, 15..=15, *blocks::STONE);
    let deep = herds_of(&mut server, &mut rx, "minecraft:drowned", 3, 6_000);
    assert!(!deep.is_empty(), "none in the cave");
    for herd in &deep {
        assert_eq!((herd.feet.y, herd.surface), (11.0, false));
        assert!(herd.looks.len() <= 4);
    }
}

/// The ocean's rare rule (5 against 100): the first drowned of its group rides a
/// zombie nautilus.
#[test]
fn a_rare_group_of_drowned_brings_a_zombie_nautilus() {
    let (mut server, mut rx) = sea("minecraft:ocean", 4, 6, 43);
    let world = server.ecs.world_mut();
    *world.resource_mut::<Difficulty>() = Difficulty::Easy;
    world.resource_mut::<WorldTime>().ticks = MIDNIGHT;
    let mut plain = 0;
    let rode = (0..20_000).any(|_| {
        tick(&mut server, &mut rx, 1);
        let fresh = mobs(&mut server);
        let world = server.ecs.world_mut();
        // Who rides is not among them.
        let rides = fresh.iter().any(|(mob, identifier, ..)| {
            let riders = crate::entity::riding::riders_of(world, *mob);
            identifier == "minecraft:zombie_nautilus"
                && riders.iter().any(|rider| {
                    let kind = world.get::<MobKind>(*rider);
                    kind.is_some_and(|kind| &*kind.0.identifier == "minecraft:drowned")
                })
        });
        let drowned = |(_, identifier, ..): &&(Entity, String, DVec3, bool)| {
            identifier == "minecraft:drowned"
        };
        plain += fresh.iter().filter(drowned).count();
        // The rider's nautilus comes a tick after it, and takes it up another later.
        for (mob, identifier, ..) in fresh {
            let waits = world.get::<SpawnEntityConfig>(mob).is_some()
                || identifier == "minecraft:zombie_nautilus";
            if !waits {
                world.despawn(mob);
            }
        }
        rides
    });
    assert!(rode, "none of {plain} drowned rode");
}

/// Slimes on the surface of a swamp by night while the moon is up, and none at new
/// moon; no slime chunk is needed, nor one enough as high as this.
#[test]
fn slimes_spawn_in_swamps_by_the_moon() {
    for (biome, day, spawns) in [
        ("minecraft:swampland", 0, true),
        ("minecraft:mangrove_swamp", 0, true),
        ("minecraft:swampland", 4, false),
        ("minecraft:plains", 0, false),
    ] {
        let terrain = Terrain {
            biome: biome_id(biome),
            ..Terrain::plains(4)
        };
        let (mut server, mut rx) = build_server(&terrain, 44);
        let world = server.ecs.world_mut();
        *world.resource_mut::<Difficulty>() = Difficulty::Normal;
        world.resource_mut::<WorldTime>().ticks = day * 24_000 + MIDNIGHT;
        let found = herds_of(&mut server, &mut rx, "minecraft:slime", 1, 3_000);
        assert_eq!(!found.is_empty(), spawns, "{biome}, day {day}");
    }
}

/// A cave under a swamp is no swamp to them, dark and at the right height as it
/// is: they spawn on its roof.
#[test]
fn slimes_spawn_in_no_cave_under_a_swamp() {
    let terrain = Terrain {
        biome: biome_id("minecraft:swampland"),
        roof: true,
        ..Terrain::plains(4)
    };
    let (mut server, mut rx) = build_server(&terrain, 45);
    let world = server.ecs.world_mut();
    *world.resource_mut::<Difficulty>() = Difficulty::Normal;
    world.resource_mut::<WorldTime>().ticks = MIDNIGHT;
    let found = herds_of(&mut server, &mut rx, "minecraft:slime", 5, 6_000);
    assert!(!found.is_empty(), "none on the roof");
    for herd in &found {
        assert!(herd.surface, "{}", herd.feet);
        assert_eq!(herd.feet.y, f64::from(GROUND_Y + 5));
    }
}
