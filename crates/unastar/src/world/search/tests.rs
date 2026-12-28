//! Searches in a Java-style world, of which no chunk is ever generated.

#[cfg(feature = "java-data")]
use std::sync::mpsc;
#[cfg(feature = "java-data")]
use std::time::{Duration, Instant};

use super::*;
use crate::world::WorldConfig;
#[cfg(feature = "java-data")]
use crate::world::WorldGenerator;
#[cfg(feature = "java-data")]
use crate::world::generator::JavaGenerator;

#[cfg(feature = "java-data")]
const SEED: i64 = 12345;
const HOME: glam::IVec3 = glam::IVec3::new(8, 70, 8);

/// Run `test` inside a runtime, which the generation pool needs, on a stack that
/// holds unoptimised worldgen, with the chunk manager of a Java-style world.
#[cfg(feature = "java-data")]
pub(crate) fn with_java_chunks(test: impl FnOnce(ChunkManager) + Send + 'static) {
    with_java_chunks_of(crate::dimension::Dimension::Overworld, test);
}

#[cfg(feature = "java-data")]
fn with_java_chunks_of(
    dimension: crate::dimension::Dimension,
    test: impl FnOnce(ChunkManager) + Send + 'static,
) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .unwrap();
            let _guard = runtime.enter();
            let overworld = WorldConfig {
                generator: WorldGenerator::Java { seed: SEED },
                generation_threads: 1,
                ..WorldConfig::void_spawn_platform(1)
            };
            let config = match dimension {
                crate::dimension::Dimension::Overworld => overworld,
                beside => overworld.beside(beside).expect("a dimension that runs"),
            };
            test(ChunkManager::new(config));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[cfg(feature = "java-data")]
fn in_a_java_world(test: impl FnOnce(&mut World) + Send + 'static) {
    with_java_chunks(|chunks| {
        let mut world = World::new();
        world.insert_resource(chunks);
        test(&mut world);
    });
}

/// Run ticks until nothing is searched for any more.
#[cfg(feature = "java-data")]
fn finish_all(world: &mut World) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while !world.resource::<Searches>().running.is_empty() {
        assert!(Instant::now() < deadline, "a search never ended");
        finish(world);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// What searches left behind for the test.
#[derive(Resource, Default)]
struct Notes(Vec<Option<(i32, i32)>>);

#[cfg(feature = "java-data")]
#[test]
fn a_search_names_a_place_the_generator_fills() {
    in_a_java_world(|world| {
        world.init_resource::<Notes>();
        let note = |world: &mut World, found| world.resource_mut::<Notes>().0.push(found);
        nearest_structure(world, None, "mineshaft", HOME, note).unwrap();
        assert!(world.resource::<Notes>().0.is_empty(), "not in this tick");
        // Not in this dimension.
        assert!(makes(world, "mineshaft") && !makes(world, "end_city"));
        nearest_structure(world, None, "end_city", HOME, note).unwrap();
        finish_all(world);
        let [Some((x, z)), None] = world.resource::<Notes>().0[..] else {
            panic!("{:?}", world.resource::<Notes>().0);
        };
        let starts = JavaGenerator::new(SEED).structure_starts(x >> 4, z >> 4);
        assert!(
            starts
                .iter()
                .any(|start| start.def().name.starts_with("minecraft:mineshaft")),
            "({x}, {z})"
        );
    });
}

/// Every structure `/locate` of BDS names that Java Edition has too is one the Java-style
/// generator of some dimension makes; the camps are Bedrock's alone.
#[cfg(feature = "java-data")]
#[test]
fn a_java_style_world_has_every_structure_bds_builds_in_code() {
    use crate::dimension::Dimension;
    if !unastar_noise::structures::template_data::TEMPLATES_EMBEDDED {
        return;
    }
    let overworld = WorldConfig {
        generator: WorldGenerator::Java { seed: SEED },
        ..WorldConfig::void_spawn_platform(1)
    };
    let worlds = Dimension::ALL.map(|dimension| {
        let config = overworld.beside(dimension).unwrap();
        config.generator.build_in(dimension)
    });
    for name in [
        "end_city",
        "fortress",
        "mineshaft",
        "monument",
        "stronghold",
        "temple",
        "village",
        "mansion",
        "shipwreck",
        "buried_treasure",
        "ruins",
        "pillager_outpost",
        "ruined_portal",
        "bastion_remnant",
        "ancient_city",
        "trail_ruins",
        "trial_chambers",
    ] {
        let made = worlds
            .iter()
            .any(|world| world.finder().is_some_and(|finder| finder.makes(name)));
        assert!(made, "{name}");
    }
}

/// `/execute in nether run locate …`: each dimension finds what its own generator makes.
#[cfg(feature = "java-data")]
#[test]
fn the_nether_and_the_end_find_their_own_structures() {
    use crate::dimension::Dimension;
    // Without them the Nether and the End are made without structures.
    if !unastar_noise::structures::template_data::TEMPLATES_EMBEDDED {
        return;
    }
    for (dimension, own, other, within) in [
        (Dimension::Nether, "fortress", "village", 0),
        (Dimension::Nether, "bastion_remnant", "end_city", 8),
        (Dimension::TheEnd, "end_city", "fortress", 8),
    ] {
        with_java_chunks_of(dimension, move |chunks| {
            let mut world = World::new();
            world.insert_resource(chunks);
            world.init_resource::<Notes>();
            let note = |world: &mut World, found| world.resource_mut::<Notes>().0.push(found);
            assert!(makes(&world, own) && !makes(&world, other), "{own}");
            nearest_structure(&mut world, None, own, HOME, note).unwrap();
            finish_all(&mut world);
            let [Some((x, z))] = world.resource::<Notes>().0[..] else {
                panic!("{own}: {:?}", world.resource::<Notes>().0);
            };
            assert_eq!((x & 15, z & 15), (within, within), "{own}");
        });
    }
}

/// BDS answers with one place of the chunk a structure starts in, the same for each kind.
#[test]
fn structures_are_named_where_bds_names_them() {
    let recorded: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/bds_1_26_51_seed_12345_structures.json"
    ))
    .unwrap();
    let mut places = 0;
    for name in ["fortress", "bastion_remnant", "ruined_portal", "end_city"] {
        for place in recorded[name]["found"].as_array().unwrap() {
            let at = |i: usize| place[i].as_i64().unwrap() as i32;
            let (x, z) = (at(0), at(1));
            // Wherever in its chunk the generator has it.
            for (dx, dz) in [(0, 0), (9, 2), (15, 15)] {
                let start = ((x & !15) + dx, (z & !15) + dz);
                assert_eq!(named_at(name, start), (x, z), "{name}");
            }
            places += 1;
        }
    }
    assert_eq!(places, 212);
    assert_eq!(named_at("minecraft:village", (5, 6)), (5, 6));
}

#[cfg(feature = "java-data")]
#[test]
fn a_biome_search_names_a_place_with_the_biome() {
    in_a_java_world(|world| {
        world.init_resource::<Notes>();
        let ocean = unastar_data::biomes::get("minecraft:ocean").unwrap().id;
        let work = move |survey: &Survey| {
            let place = survey.biome(ocean, (0, 0))?;
            (survey.surface_biome(place.x, place.z) == Some(ocean)).then_some((place.x, place.z))
        };
        let note = |world: &mut World, found| world.resource_mut::<Notes>().0.push(found);
        assert!(run(world, None, Reach::Everywhere, work, note).is_ok());
        finish_all(world);
        assert!(matches!(world.resource::<Notes>().0[..], [Some(_)]));
    });
}

#[cfg(feature = "java-data")]
#[test]
fn a_player_has_one_search_and_the_server_a_limited_number() {
    in_a_java_world(|world| {
        let entity = world.spawn_empty().id();
        let player = ActorRef::of(world, entity);
        // The first one holds the others up until the test lets go.
        let (go, wait) = mpsc::channel::<()>();
        let hold = move |_: &Survey| {
            let _ = wait.recv();
        };
        let nothing = |_: &mut World, ()| {};
        let started = |outcome: Result<Option<((), _)>, Busy>| outcome.is_ok();
        assert!(started(run(
            world,
            Some(player),
            Reach::Everywhere,
            hold,
            nothing
        )));
        let mut more = |who| started(run(world, who, Reach::Everywhere, |_| (), nothing));
        assert!(!more(Some(player)));
        assert_eq!((0..100).filter(|_| more(None)).count(), MOST - 1);
        drop(go);
        finish_all(world);
        assert!(started(run(
            world,
            Some(player),
            Reach::Everywhere,
            |_| (),
            nothing
        )));
    });
}

#[cfg(feature = "java-data")]
#[test]
fn a_search_ends_with_its_player_and_one_that_panics_ends_alone() {
    in_a_java_world(|world| {
        world.init_resource::<Notes>();
        let entity = world.spawn_empty().id();
        let player = ActorRef::of(world, entity);
        let note = |world: &mut World, ()| world.resource_mut::<Notes>().0.push(None);
        let everywhere = Reach::Everywhere;
        assert!(run(world, Some(player), everywhere, |_| (), note).is_ok());
        world.despawn(entity);
        // What waits for a search can tell that it will not answer.
        let token = Arc::new(());
        let held = token.clone();
        let lost = move |_: &mut World, ()| drop(held);
        assert!(run(world, None, everywhere, |_| panic!("a bad search"), lost).is_ok());
        assert!(run(world, None, everywhere, |_| (), note).is_ok());
        finish_all(world);
        assert_eq!(world.resource::<Notes>().0.len(), 1, "only the last");
        assert_eq!(Arc::strong_count(&token), 1);
    });
}

#[test]
fn a_flat_world_is_searched_at_once() {
    let mut world = World::new();
    world.insert_resource(ChunkManager::new(WorldConfig::void_spawn_platform(1)));
    world.init_resource::<Notes>();
    let note = |world: &mut World, found| world.resource_mut::<Notes>().0.push(found);
    nearest_structure(&mut world, None, "village", HOME, note).unwrap();
    assert_eq!(world.resource::<Notes>().0, [None]);
}
