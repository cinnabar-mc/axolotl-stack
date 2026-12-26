//! Digging down where `/locate structure` says, in a Java-style world.

use std::time::{Duration, Instant};

use bevy_ecs::prelude::*;
use unastar::world::chunk::blocks::get_block_id;
use unastar::world::ecs::ChunkManager;
use unastar::world::generator::JavaGenerator;
use unastar::world::search::{finish, nearest_structure};
use unastar::world::{ChunkPos, WorldConfig, WorldGenerator};
use unastar_noise::structures::template_data::TEMPLATES_EMBEDDED;

const SEED: i64 = 12345;

#[derive(Resource, Default)]
struct Answer(Option<Option<(i32, i32)>>);

/// The column the search of `/locate structure` names, asked at `from`.
fn located(world: &mut World, name: &str, from: (i32, i32)) -> (i32, i32) {
    world.insert_resource(Answer::default());
    let from = glam::IVec3::new(from.0, 70, from.1);
    nearest_structure(world, None, name, from, |world, found| {
        world.resource_mut::<Answer>().0 = Some(found);
    })
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        finish(world);
        if let Some(found) = world.resource::<Answer>().0 {
            return found.unwrap_or_else(|| panic!("no {name}"));
        }
        assert!(Instant::now() < deadline, "a search never ended");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Run `test` in a Java-style world, on a stack that holds unoptimised worldgen.
fn in_a_java_world(test: impl FnOnce(&mut World) + Send + 'static) {
    let run = move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _guard = runtime.enter();
        let mut world = World::new();
        world.insert_resource(ChunkManager::new(WorldConfig {
            generator: WorldGenerator::Java { seed: SEED },
            generation_threads: 1,
            ..WorldConfig::void_spawn_platform(1)
        }));
        test(&mut world);
    };
    let thread = std::thread::Builder::new().stack_size(64 << 20).spawn(run);
    thread.unwrap().join().unwrap();
}

/// Whether a piece of a structure called like `name` lies in the column. A piece may be
/// in the chunk beside the one its structure starts in.
fn stands_at(java: &JavaGenerator, name: &str, (x, z): (i32, i32)) -> bool {
    (-1..=1).any(|dx| {
        (-1..=1).any(|dz| {
            let starts = java.structure_starts((x >> 4) + dx, (z >> 4) + dz);
            starts.iter().any(|start| {
                let mut boxes = start.pieces.iter().map(|piece| piece.bbox());
                start.def().name.contains(name) && boxes.any(|b| b.intersects_xz(x, z, x, z))
            })
        })
    })
}

/// A shaft at 1760, 368, the corner of the chunk the stronghold starts in, went from the
/// surface to bedrock two blocks beside its first staircase.
#[test]
fn digging_where_locate_says_finds_the_stronghold() {
    in_a_java_world(|world| {
        let (x, z) = located(world, "stronghold", (1760, 740));
        assert_eq!((x >> 4, z >> 4), (110, 23));
        let java = JavaGenerator::new(SEED);
        assert!(
            stands_at(&java, "stronghold", (x, z)),
            "no stronghold below ({x}, {z})"
        );
        // Whole chunks need the templates of the structures around.
        if !TEMPLATES_EMBEDDED {
            return;
        }
        let pipeline = world.resource::<ChunkManager>().pipeline().clone();
        let chunk = pipeline.generate(ChunkPos::new(x >> 4, z >> 4)).unwrap();
        let bricks = [
            "minecraft:stone_bricks",
            "minecraft:mossy_stone_bricks",
            "minecraft:cracked_stone_bricks",
            "minecraft:infested_stone_bricks",
        ]
        .map(get_block_id);
        let is_brick = |x: u8, y: i16, z: u8| bricks.contains(&chunk.get_block(x, y, z));
        let in_chunk = (0..16).flat_map(|x| (0..16).map(move |z| (x, z)));
        let all: usize = in_chunk
            .map(|(x, z)| (-64..64).filter(|&y| is_brick(x, y, z)).count())
            .sum();
        assert!(all > 500, "{all} stone bricks in the chunk");
        let (x, z) = ((x & 15) as u8, (z & 15) as u8);
        assert!((-64..64).any(|y| is_brick(x, y, z)), "none in the shaft");
    });
}

#[test]
fn a_structure_is_below_the_column_it_is_named_by() {
    in_a_java_world(|world| {
        let java = JavaGenerator::new(SEED);
        let with_templates = TEMPLATES_EMBEDDED.then_some("shipwreck");
        for name in ["stronghold", "mineshaft"]
            .into_iter()
            .chain(with_templates)
        {
            for from in [(0, 0), (3000, 3000), (-3000, 3000), (-3000, -3000)] {
                let at = located(world, name, from);
                assert!(stands_at(&java, name, at), "{name} from {from:?}: {at:?}");
            }
        }
    });
}
