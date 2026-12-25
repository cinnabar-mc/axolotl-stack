//! The land around spawn points in a running server, as on BDS 1.26.51
//! (`unastar-data/data/measured/loaded_chunks.json`).

use std::collections::BTreeSet;

use super::*;
use crate::entity::player_life::anchor_spawn::AnchorSpawn;
use crate::entity::player_life::respawn::PlayerSpawnPoint;

/// Ticks these servers wait before they unload a chunk nobody needs.
const GRACE: u32 = 5;
const PLAYER: u64 = 1;

type Column = (i32, i32);

fn quick_server() -> GameServer {
    GameServer::with_config(ServerConfig {
        world: WorldConfig::void_spawn_platform(1),
        chunk_unload_ticks: GRACE,
        ..ServerConfig::default()
    })
}

/// The loaded chunks of `dimension` no more than 20 from `around`, seen from there.
fn loaded(server: &GameServer, dimension: Dimension, around: Column) -> BTreeSet<Column> {
    let world = worlds(server.ecs.world()).find(|world| Dimension::of(world) == dimension);
    let manager = world.and_then(|world| world.get_resource::<ChunkManager>());
    let all = manager.into_iter().flat_map(ChunkManager::positions);
    all.map(|(x, z)| (x - around.0, z - around.1))
        .filter(|(dx, dz)| dx.abs().max(dz.abs()) <= 20)
        .collect()
}

fn until(server: &mut GameServer, what: &str, done: impl Fn(&GameServer) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(server) {
        assert!(Instant::now() < deadline, "never happened: {what}");
        server.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Long enough for everything nobody keeps to unload.
fn wait(server: &mut GameServer) {
    for _ in 0..4 * GRACE {
        server.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// `/tp` of the player to the middle of a chunk.
fn go(server: &mut GameServer, (x, z): Column) {
    let line = format!("tp Player{PLAYER} {} 40 {}", x * 16 + 8, z * 16 + 8);
    succeed(server, Overworld, &line);
}

fn set_point(server: &mut GameServer, (x, z): Column) {
    let line = format!("spawnpoint Player{PLAYER} {} 40 {}", x * 16 + 8, z * 16 + 8);
    succeed(server, Overworld, &line);
}

/// The 3 x 5 chunks that are loaded where nobody ever was.
fn asked() -> BTreeSet<Column> {
    let wide = -1..=1;
    wide.flat_map(|x| (-2..=2).map(move |z| (x, z))).collect()
}

fn ticking(server: &GameServer, at: Column) -> bool {
    let world = server.ecs.world();
    let chunk = world.resource::<ChunkManager>().get_by_coords(at.0, at.1);
    let flags = chunk.and_then(|chunk| world.get::<ChunkStateFlags>(chunk));
    flags.is_some_and(ChunkStateFlags::is_ticking)
}

/// The land of a point nobody visited is there at once; it moves with the point, stays
/// when the point is cleared, and goes with the player.
#[test]
fn the_land_of_a_spawn_point_is_there_while_its_player_is_online() {
    let mut server = quick_server();
    let _player = join(&mut server, PLAYER, Overworld);
    let (first, second) = ((100, 100), (-300, 40));
    assert!(loaded(&server, Overworld, first).is_empty());
    set_point(&mut server, first);
    until(&mut server, "the first land", |server| {
        loaded(server, Overworld, first) == asked()
    });
    wait(&mut server);
    assert_eq!(loaded(&server, Overworld, first), asked());
    assert!(!ticking(&server, first));

    set_point(&mut server, second);
    until(&mut server, "the second land", |server| {
        loaded(server, Overworld, second) == asked() && loaded(server, Overworld, first).is_empty()
    });

    let line = format!("clearspawnpoint Player{PLAYER}");
    succeed(&mut server, Overworld, &line);
    wait(&mut server);
    assert_eq!(loaded(&server, Overworld, second), asked());

    server.despawn_player(PLAYER);
    until(&mut server, "nothing", |server| {
        loaded(server, Overworld, second).is_empty() && loaded(server, Overworld, (0, 0)).is_empty()
    });
}

/// What was loaded around the point stays when its player goes, up to 7 chunks away and
/// without the corners. A place left behind without a point goes.
#[test]
fn land_that_was_visited_stays() {
    let mut server = quick_server();
    let _player = join(&mut server, PLAYER, Overworld);
    let point = (100, 100);
    set_point(&mut server, point);
    // A view of radius 2 around each: to the east, and the south-east corner.
    for at in [(106, 100), (107, 107)] {
        go(&mut server, at);
        until(&mut server, "the view", |server| {
            let seen = loaded(server, Overworld, at);
            seen.contains(&(2, 0)) && seen.contains(&(-2, 0)) && seen.contains(&(0, 2))
        });
    }
    go(&mut server, (400, 400));
    wait(&mut server);
    until(&mut server, "the unloads", |server| {
        !loaded(server, Overworld, point).contains(&(8, 0))
    });
    let left = loaded(&server, Overworld, point);
    for (at, stays) in [
        ((7, 0), true),
        ((8, 0), false),
        ((6, 6), true),
        ((7, 6), true),
        ((7, 7), false),
        ((8, 7), false),
    ] {
        assert_eq!(left.contains(&at), stays, "{at:?} of {left:?}");
    }
    assert!(asked().is_subset(&left));
    assert!(
        left.iter()
            .all(|&at| !ticking(&server, (100 + at.0, 100 + at.1)))
    );

    go(&mut server, (100, 100));
    server.tick();
    server.tick();
    assert!(
        ticking(&server, point),
        "it ticks as soon as somebody is there"
    );
    assert!(loaded(&server, Overworld, (400, 400)).contains(&(0, 0)));
    until(&mut server, "the place without a point", |server| {
        loaded(server, Overworld, (400, 400)).is_empty()
    });
}

/// A player without a point of its own keeps the world's, and a world spawn that is
/// nobody's keeps nothing.
#[test]
fn the_world_spawn_is_kept_for_those_without_a_point() {
    let mut server = quick_server();
    let _player = join(&mut server, PLAYER, Overworld);
    let spawn = (200, 0);
    let (x, z) = (spawn.0 * 16 + 8, spawn.1 * 16 + 8);
    succeed(&mut server, Overworld, &format!("setworldspawn {x} 40 {z}"));
    until(&mut server, "the world spawn's land", |server| {
        loaded(server, Overworld, spawn) == asked()
    });
    set_point(&mut server, (-200, 0));
    until(&mut server, "only the own land", |server| {
        loaded(server, Overworld, spawn).is_empty()
            && loaded(server, Overworld, (-200, 0)) == asked()
    });
}

/// The point of a respawn anchor keeps land in the Nether while the player is in the
/// Overworld; nobody has to have been in the Nether since the start.
#[test]
fn land_in_another_dimension_is_kept_too() {
    let mut server = quick_server();
    let player = join(&mut server, PLAYER, Overworld);
    let anchor = IVec3::new(50 * 16 + 8, 40, -50 * 16 + 8);
    let there = (50, -50);
    assert_eq!(awake(server.ecs.world()), [Overworld]);
    let point = PlayerSpawnPoint {
        position: anchor.as_dvec3() + DVec3::Y * PLAYER_EYE_HEIGHT,
        bed: Some(anchor),
    };
    let spawn = AnchorSpawn {
        anchor,
        dimension: Nether,
    };
    let world = server.ecs.world_mut();
    world
        .entity_mut(player.actor.entity())
        .insert((point, spawn));
    until(&mut server, "the land in the Nether", |server| {
        loaded(server, Nether, there) == asked()
    });
    assert!(loaded(&server, Overworld, there).is_empty());
    server.despawn_player(PLAYER);
    until(&mut server, "the Nether sleeps again", |server| {
        loaded(server, Nether, there).is_empty() && awake(server.ecs.world()) == [Overworld]
    });
}
