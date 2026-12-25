//! Searches in a Java-style world, of which no chunk is ever generated.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;
use crate::world::generator::JavaGenerator;
use crate::world::{WorldConfig, WorldGenerator};

const SEED: i64 = 12345;
const HOME: glam::IVec3 = glam::IVec3::new(8, 70, 8);

/// Run `test` inside a runtime, which the generation pool needs, on a stack that
/// holds unoptimised worldgen, with the chunk manager of a Java-style world.
pub(crate) fn with_java_chunks(test: impl FnOnce(ChunkManager) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .unwrap();
            let _guard = runtime.enter();
            test(ChunkManager::new(WorldConfig {
                generator: WorldGenerator::Java { seed: SEED },
                generation_threads: 1,
                ..WorldConfig::void_spawn_platform(1)
            }));
        })
        .unwrap()
        .join()
        .unwrap();
}

fn in_a_java_world(test: impl FnOnce(&mut World) + Send + 'static) {
    with_java_chunks(|chunks| {
        let mut world = World::new();
        world.insert_resource(chunks);
        test(&mut world);
    });
}

/// Run ticks until nothing is searched for any more.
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
