//! Natural spawning on hand-built and generated terrain, driven by
//! `server.tick()`.

use std::collections::{BTreeMap, HashMap};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use tokio::sync::mpsc;

use super::{NaturalSpawnRules, SurfaceMob};
use crate::command::{CommandSource, execute};
use crate::dimension::Dimension;
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{
    GameMode, HeldSlot, MainInventory, Player, PlayerSession, Position, Rotation, RuntimeEntityId,
};
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::entity::riding::Riding;
use crate::registry::BlockRegistry;
use crate::registry::addons::Addons;
use crate::server::game::{GameServer, ServerConfig};
use crate::storage::ChunkColumn;
use crate::world::chunk::{Chunk, blocks};
use crate::world::ecs::manager::chunk_entity_components;
use crate::world::ecs::{ChunkData, ChunkManager, ChunkPosition, ChunkStateFlags};
use crate::world::rules::{Difficulty, WorldTime};
use crate::world::{ChunkPos, WorldGenerator};

mod biomes;
mod end;
mod horses;
mod lava;
mod monsters;
mod nether;
mod spawner;
mod trial_spawner;
mod water;

/// Noon and midnight on the world clock.
const NOON: i64 = 6_000;
const MIDNIGHT: i64 = 18_000;

/// The ground layer of the test terrain.
pub(super) const GROUND_Y: i16 = 63;

fn biome_id(identifier: &str) -> u32 {
    unastar_data::biomes::get(identifier)
        .unwrap_or_else(|| panic!("{identifier} is a vanilla biome"))
        .id
}

pub(super) struct Terrain {
    radius: i32,
    ground: u32,
    biome: u32,
    /// When set, chunk column `x` takes `biome_stripes[x mod len]`.
    biome_stripes: Vec<u32>,
    /// A stone roof 4 blocks above the ground (darkness).
    roof: bool,
    /// Chunks arrive fresh from the generator (world-generation pass).
    generated: bool,
    /// The one dimension of the server.
    dimension: Dimension,
    /// The chunks are those of this generator, with the player on their floor.
    flat: Option<WorldGenerator>,
}

impl Terrain {
    pub(super) fn plains(radius: i32) -> Self {
        Self {
            radius,
            ground: *blocks::GRASS_BLOCK,
            biome: biome_id("minecraft:plains"),
            biome_stripes: Vec::new(),
            roof: false,
            generated: false,
            dimension: Dimension::Overworld,
            flat: None,
        }
    }
}

/// A server with `terrain` around the origin and one survival player
/// standing at the centre of chunk (0, 0).
pub(super) fn build_server(
    terrain: &Terrain,
    seed: u64,
) -> (GameServer, mpsc::Receiver<jolyne::valentine::McpePacket>) {
    build_server_with(Addons::default(), terrain, seed)
}

/// [`build_server`] with packs.
fn build_server_with(
    addons: Addons,
    terrain: &Terrain,
    seed: u64,
) -> (GameServer, mpsc::Receiver<jolyne::valentine::McpePacket>) {
    let config = ServerConfig {
        world: crate::world::WorldConfig {
            dimension: terrain.dimension.wire(),
            ..crate::world::WorldConfig::void_spawn_platform(0)
        },
        ..ServerConfig::default()
    };
    let mut server = GameServer::with_addons(config, addons);
    let world = server.ecs.world_mut();
    world.insert_resource(EntityRandom::seeded(seed));
    // Natural spawns need a world age above 0.
    world.resource_mut::<TickCounter>().current = 200;
    // Daylight unless a test says otherwise.
    world.resource_mut::<WorldTime>().ticks = NOON;
    let (tx, rx) = mpsc::channel(1 << 16);
    let player = world
        .spawn((
            Player,
            Position(DVec3::new(
                8.5,
                f64::from(
                    terrain
                        .flat
                        .and_then(|flat| flat.flat_surface())
                        .unwrap_or(i32::from(GROUND_Y) + 1),
                ) + crate::entity::PLAYER_EYE_HEIGHT,
                8.5,
            )),
            Rotation::default(),
            GameMode::Survival,
            MainInventory::default(),
            HeldSlot(0),
            RuntimeEntityId(1),
            PlayerSession::new(1, "watcher".into(), None, None, tx),
        ))
        .id();
    for x in -terrain.radius..=terrain.radius {
        for z in -terrain.radius..=terrain.radius {
            let mut chunk = Chunk::new(x, z);
            let biome = if terrain.biome_stripes.is_empty() {
                terrain.biome
            } else {
                let len = terrain.biome_stripes.len() as i32;
                terrain.biome_stripes[x.rem_euclid(len) as usize]
            };
            chunk.set_biome(biome);
            if let Some(flat) = terrain.flat {
                chunk = flat.build().generate_proto(ChunkPos::new(x, z)).chunk;
            }
            for lx in (0..16).filter(|_| terrain.flat.is_none()) {
                for lz in 0..16 {
                    chunk.set_block(lx, GROUND_Y - 1, lz, *blocks::STONE);
                    chunk.set_block(lx, GROUND_Y, lz, terrain.ground);
                    if terrain.roof {
                        chunk.set_block(lx, GROUND_Y + 4, lz, *blocks::STONE);
                    }
                }
            }
            let column = ChunkColumn {
                chunk,
                actors: Vec::new(),
                removed_actors: Default::default(),
                terrain_stored: false,
            };
            let pos = ChunkPosition::new(x, z);
            let (mut components, _) = chunk_entity_components(pos, column, !terrain.generated);
            // Viewed by the player, so the chunks stay loaded.
            components.3.insert(player);
            let entity = world.spawn(components).id();
            world.resource_mut::<ChunkManager>().insert(pos, entity);
        }
    }
    (server, rx)
}

/// Every mob but the riders others brought with them.
fn mobs(server: &mut GameServer) -> Vec<(Entity, String, DVec3, bool)> {
    let world = server.ecs.world_mut();
    let mut query =
        world.query_filtered::<(Entity, &MobKind, &Position, Has<SurfaceMob>), Without<Riding>>();
    query
        .iter(world)
        .map(|(e, kind, pos, surface)| (e, kind.0.identifier.to_string(), pos.0, surface))
        .collect()
}

fn tick(
    server: &mut GameServer,
    rx: &mut mpsc::Receiver<jolyne::valentine::McpePacket>,
    ticks: usize,
) {
    for _ in 0..ticks {
        server.tick();
        while rx.try_recv().is_ok() {}
    }
}

/// Authored herd sizes per spawnable surface identifier.
fn herd_sizes(server: &GameServer) -> HashMap<String, (i32, i32)> {
    let rules = server.ecs.world().resource::<NaturalSpawnRules>();
    let mut sizes: HashMap<String, (i32, i32)> = HashMap::new();
    for entry in rules.spawnable() {
        for herd in &entry.herds {
            let size = sizes
                .entry(entry.identifier.to_string())
                .or_insert((herd.min_size, herd.max_size));
            size.0 = size.0.min(herd.min_size);
            size.1 = size.1.max(herd.max_size);
        }
    }
    sizes
}

#[test]
fn grass_plains_spawn_animal_herds_in_daylight() {
    let terrain = Terrain::plains(6);
    let (mut server, mut rx) = build_server(&terrain, 41);
    let sizes = herd_sizes(&server);
    for animal in [
        "minecraft:cow",
        "minecraft:sheep",
        "minecraft:pig",
        "minecraft:chicken",
    ] {
        assert!(
            sizes.contains_key(animal)
                || server
                    .ecs
                    .world()
                    .resource::<crate::entity::mob::MobRegistry>()
                    .get(animal)
                    .is_none(),
            "{animal} spawns when the mob is supported"
        );
    }
    // Group herds by their spawn tick: a herd spawns together at one spot.
    let mut herds: Vec<(String, DVec3, usize)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..1500 {
        tick(&mut server, &mut rx, 1);
        let mut fresh: BTreeMap<(String, [i64; 3]), usize> = BTreeMap::new();
        for (entity, id, pos, surface) in mobs(&mut server) {
            if seen.insert(entity) {
                assert!(surface, "a surface spawn is a surface mob");
                let key = [pos.x, pos.y, pos.z].map(|v| (v * 100.0).round() as i64);
                *fresh.entry((id, key)).or_default() += 1;
            }
        }
        for ((id, key), count) in fresh {
            herds.push((
                id,
                DVec3::new(key[0] as f64, key[1] as f64, key[2] as f64) / 100.0,
                count,
            ));
        }
    }
    assert!(!herds.is_empty(), "animals spawned on the plains");
    for (id, pos, count) in &herds {
        let (min, max) = sizes[id];
        assert!(
            (1..=max as usize).contains(count),
            "{id} herd of {count} (authored {min}..={max})"
        );
        // Standing on the grass layer, at the spawn block corner + 0.49.
        assert_eq!(pos.y, f64::from(GROUND_Y + 1), "{id} at {pos}");
        assert!((pos.x.rem_euclid(1.0) - 0.49).abs() < 1e-6, "{id} at {pos}");
        assert!((pos.z.rem_euclid(1.0) - 0.49).abs() < 1e-6, "{id} at {pos}");
        // At least the minimum distance from the player's eyes.
        let eye = DVec3::new(
            8.5,
            f64::from(GROUND_Y + 1) + crate::entity::PLAYER_EYE_HEIGHT,
            8.5,
        );
        assert!(pos.distance(eye) >= 24.0 - 1.0, "{id} at {pos}");
    }
    assert!(
        herds
            .iter()
            .any(|(id, _, count)| *count >= sizes[id].0 as usize && sizes[id].0 > 1),
        "a complete multi-mob herd spawned: {herds:?}"
    );
}

#[test]
fn animals_never_spawn_on_stone_in_darkness_or_outside_animal_biomes() {
    // Not the desert: rabbits spawn there.
    let beach = unastar_data::biomes::get("minecraft:beach").expect("beach");
    assert!(!beach.tags.iter().any(|tag| tag == "animal"));
    let cases = [
        Terrain {
            ground: *blocks::STONE,
            ..Terrain::plains(6)
        },
        Terrain {
            roof: true,
            ..Terrain::plains(6)
        },
        Terrain {
            biome: beach.id,
            ..Terrain::plains(6)
        },
    ];
    for (index, terrain) in cases.iter().enumerate() {
        let (mut server, mut rx) = build_server(terrain, 41);
        // Monsters (which do spawn in the dark) are off on Peaceful; animals
        // are not affected by the difficulty.
        *server.ecs.world_mut().resource_mut::<Difficulty>() = Difficulty::Peaceful;
        tick(&mut server, &mut rx, 1500);
        let spawned = mobs(&mut server);
        assert!(spawned.is_empty(), "case {index}: {spawned:?}");
    }
}

/// Leave `mob` alone in the draw of its pool. Returns how many rules it has.
fn draw_only(server: &mut GameServer, mob: &str) -> usize {
    let mut rules = server.ecs.world_mut().resource_mut::<NaturalSpawnRules>();
    let own: Vec<usize> = (0..rules.entries.len())
        .filter(|&index| &*rules.entries[index].identifier == mob)
        .collect();
    for pool in rules.pools.values_mut() {
        pool.retain(|index| own.contains(index));
    }
    own.len()
}

/// The camel husk's spawn rule, with the other monsters taken out of the draw:
/// alone on the sand of a dark desert, with its two riders on it.
#[test]
fn camel_husks_spawn_with_their_riders_in_the_dark_desert() {
    let sand = BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:sand")
        .unwrap();
    for (biome, time, spawns) in [
        ("minecraft:desert", MIDNIGHT, true),
        ("minecraft:desert", NOON, false),
        ("minecraft:beach", MIDNIGHT, false),
    ] {
        let terrain = Terrain {
            ground: sand,
            biome: biome_id(biome),
            ..Terrain::plains(2)
        };
        let (mut server, mut rx) = monster_server_seeded(&terrain, time, Difficulty::Easy, 22);
        assert_eq!(draw_only(&mut server, "minecraft:camel_husk"), 1);
        let mut found = Vec::new();
        for _ in 0..4000 {
            tick(&mut server, &mut rx, 1);
            found = mobs(&mut server);
            if !found.is_empty() {
                break;
            }
        }
        assert_eq!(!found.is_empty(), spawns, "{biome} at {time}: {found:?}");
        if !spawns {
            continue;
        }
        tick(&mut server, &mut rx, 2);
        let (camel, ..) = found
            .into_iter()
            .find(|(_, id, ..)| id == "minecraft:camel_husk")
            .unwrap();
        let world = server.ecs.world();
        let riders: Vec<&str> = crate::entity::riding::riders_of(world, camel)
            .iter()
            .map(|rider| &*world.get::<MobKind>(*rider).unwrap().0.identifier)
            .collect();
        assert_eq!(riders, ["minecraft:husk", "minecraft:parched"]);
    }
}

/// The spawn rules of the rabbit, the goat, the armadillo, the turtle, the
/// frog, the camel and the llama: each appears on the ground and in the biome
/// its rule names, a rabbit in the coat of that biome (gold in the desert,
/// white or splotched in the snow), a frog temperate in the swamp and warm
/// among mangroves. Each is alone in the draw: a camel has 1 of its many
/// weights.
#[test]
fn rabbits_goats_and_armadillos_spawn_where_their_rules_say() {
    let cases: [(&str, &str, &str, &[i32]); 10] = [
        (
            "minecraft:rabbit",
            "minecraft:desert",
            "minecraft:sand",
            &[4],
        ),
        (
            "minecraft:rabbit",
            "minecraft:ice_plains",
            "minecraft:snow",
            &[1, 3],
        ),
        (
            "minecraft:goat",
            "minecraft:jagged_peaks",
            "minecraft:stone",
            &[0, 1],
        ),
        (
            "minecraft:armadillo",
            "minecraft:savanna",
            "minecraft:grass_block",
            &[0],
        ),
        (
            "minecraft:turtle",
            "minecraft:beach",
            "minecraft:sand",
            &[0],
        ),
        (
            "minecraft:frog",
            "minecraft:swampland",
            "minecraft:grass_block",
            &[0],
        ),
        (
            "minecraft:frog",
            "minecraft:mangrove_swamp",
            "minecraft:grass_block",
            &[2],
        ),
        (
            "minecraft:camel",
            "minecraft:desert",
            "minecraft:sand",
            &[0],
        ),
        (
            "minecraft:llama",
            "minecraft:savanna",
            "minecraft:grass_block",
            &[0, 1, 2, 3],
        ),
        (
            "minecraft:llama",
            "minecraft:extreme_hills",
            "minecraft:grass_block",
            &[0, 1, 2, 3],
        ),
    ];
    spawn_where_ruled(&cases);
}

/// The fox's and the panda's: red foxes in the taiga, arctic ones where snow
/// lies (their cubs draw no coat), pandas of any personality on the grass of a
/// jungle, also without bamboo.
#[test]
fn foxes_and_pandas_spawn_where_their_rules_say() {
    let any = [0, 1, 2, 3, 4, 5, 6];
    let grass = "minecraft:grass_block";
    spawn_where_ruled(&[
        ("minecraft:fox", "minecraft:taiga", grass, &[0]),
        ("minecraft:fox", "minecraft:cold_taiga", grass, &[0, 1]),
        ("minecraft:panda", "minecraft:bamboo_jungle", grass, &any),
        ("minecraft:panda", "minecraft:jungle", grass, &any),
    ]);
}

/// Sulfur cubes, small and grown, on Peaceful too.
#[test]
fn sulfur_cubes_spawn_in_sulfur_caves() {
    spawn_where_ruled(&[(
        "minecraft:sulfur_cube",
        "minecraft:sulfur_caves",
        "minecraft:stone",
        &[1, 2],
    )]);
}

/// Each `(mob, biome, ground, variants)`: the mob appears there by itself, as
/// one of the variants.
fn spawn_where_ruled(cases: &[(&str, &str, &str, &[i32])]) {
    for &(mob, biome, ground, variants) in cases {
        let terrain = Terrain {
            ground: crate::registry::BlockRegistry::vanilla()
                .default_state_id_by_name(ground)
                .expect(ground),
            biome: biome_id(biome),
            ..Terrain::plains(6)
        };
        let (mut server, mut rx) = build_server(&terrain, 43);
        *server.ecs.world_mut().resource_mut::<Difficulty>() = Difficulty::Peaceful;
        assert!(draw_only(&mut server, mob) > 0, "{mob} has no rule");
        let mut found = Vec::new();
        for _ in 0..6_000 {
            tick(&mut server, &mut rx, 1);
            let (ours, others): (Vec<_>, Vec<_>) = mobs(&mut server)
                .into_iter()
                .partition(|(_, id, ..)| id == mob);
            // Other animals would fill the cap.
            for (entity, ..) in others {
                server.ecs.world_mut().despawn(entity);
            }
            found = ours;
            if !found.is_empty() {
                break;
            }
        }
        assert!(!found.is_empty(), "no {mob} in {biome}");
        for (entity, ..) in found {
            let metadata = server
                .ecs
                .world()
                .get::<crate::entity::definition::metadata::EntityMetadata>(entity)
                .unwrap();
            let variant = crate::entity::mob::components::variant::appearance_id(
                metadata,
                jolyne::valentine::actor_data_i_ds::VARIANT,
            );
            assert!(
                variants.contains(&variant.unwrap()),
                "{mob} of variant {variant:?} in {biome}"
            );
        }
    }
}

#[test]
fn the_animal_cap_stops_spawning() {
    // Radius 2: every census area covers the whole world.
    let terrain = Terrain::plains(2);
    let (mut server, mut rx) = build_server(&terrain, 5);
    let world = server.ecs.world_mut();
    for i in 0..4 {
        let cow = spawn_mob(
            world,
            "minecraft:cow",
            DVec3::new(-20.5 + f64::from(i), f64::from(GROUND_Y + 1), -20.5),
            0.0,
            SpawnCause::Spawned,
        )
        .expect("cow");
        // Persistent so they cannot despawn during the run.
        world
            .entity_mut(cow)
            .insert((SurfaceMob, crate::entity::mob::state::Persistent));
    }
    tick(&mut server, &mut rx, 3000);
    assert_eq!(
        mobs(&mut server).len(),
        4,
        "a full animal cap spawns nothing"
    );

    // The same world without the four cows fills the cap and stops there.
    let (mut server, mut rx) = build_server(&terrain, 5);
    let mut peak = 0;
    for _ in 0..3000 {
        tick(&mut server, &mut rx, 1);
        let surface = mobs(&mut server).iter().filter(|m| m.3).count();
        assert!(surface <= 4, "{surface} surface animals exceed the cap");
        peak = peak.max(surface);
    }
    assert!(peak > 0, "animals spawned up to the cap");
}

#[test]
fn world_generation_places_herds_in_fresh_animal_chunks() {
    let terrain = Terrain {
        generated: true,
        ..Terrain::plains(4)
    };
    let (mut server, mut rx) = build_server(&terrain, 3);
    // Chunks start ticking at the end of the first tick; the second tick is
    // their first ticking tick.
    tick(&mut server, &mut rx, 2);
    let world = server.ecs.world_mut();
    let mut flags = world.query::<&ChunkStateFlags>();
    assert!(
        flags
            .iter(world)
            .all(|f| !f.needs_population() || !f.is_ticking()),
        "ticking chunks were populated"
    );
    let placed = mobs(&mut server);
    assert!(!placed.is_empty(), "the world-generation pass placed herds");
    // Loaded chunks are not populated: the same tick on stored chunks places
    // nothing beyond the regular cycle, which needs many ticks.
    let (mut loaded, mut rx) = build_server(&Terrain::plains(4), 3);
    tick(&mut loaded, &mut rx, 2);
    assert!(mobs(&mut loaded).len() < placed.len());
}

/// A flat world gets its herds as the plains it is, on its floor: at -60, or at
/// 4 when it is an old one.
#[test]
fn herds_come_to_the_floor_of_a_flat_world() {
    for (flat, floor) in [
        (WorldGenerator::SuperFlat, -60.0),
        (WorldGenerator::RaisedFlat, 4.0),
    ] {
        let terrain = Terrain {
            generated: true,
            flat: Some(flat),
            ..Terrain::plains(6)
        };
        let (mut server, mut rx) = build_server(&terrain, 3);
        tick(&mut server, &mut rx, 2);
        let placed = mobs(&mut server);
        assert!(!placed.is_empty(), "{flat:?}: no herd");
        for (_, name, at, _) in placed {
            assert!(
                (floor..floor + 1.0).contains(&at.y),
                "{flat:?}: {name} at {at}"
            );
        }
    }
}

/// A flat world lies below y 40, so slimes come to its slime chunks at night and
/// to no other chunk, as recorded on the floor of BDS's.
#[test]
fn slimes_come_to_the_slime_chunks_of_a_flat_world() {
    use super::slime_chunk::is_slime_chunk;
    let terrain = Terrain {
        flat: Some(WorldGenerator::SuperFlat),
        ..Terrain::plains(6)
    };
    let (mut server, mut rx) = monster_server_seeded(&terrain, MIDNIGHT, Difficulty::Normal, 3);
    assert!(draw_only(&mut server, "minecraft:slime") > 0);
    for _ in 0..4000 {
        tick(&mut server, &mut rx, 1);
        let slimes = mobs(&mut server);
        for (_, name, at, _) in &slimes {
            assert_eq!(name, "minecraft:slime");
            let block = at.floor().as_ivec3();
            assert!(is_slime_chunk(block.x >> 4, block.z >> 4), "{at}");
        }
        if !slimes.is_empty() {
            return;
        }
    }
    panic!("no slime in 4000 ticks");
}

/// A ticking area ticks chunks no player is near, where no mob can spawn:
/// they keep their world-generation pass until one is.
#[test]
fn chunks_a_ticking_area_generates_get_their_herds_once_a_player_is_near() {
    let terrain = Terrain {
        generated: true,
        ..Terrain::plains(4)
    };
    let (mut server, mut rx) = build_server(&terrain, 3);
    let area = execute(
        server.ecs.world_mut(),
        CommandSource::server(),
        "tickingarea add -64 0 -64 79 0 79 plains",
    );
    assert!(area.is_success(), "{area:?}");
    let move_player = |server: &mut GameServer, by: DVec3| {
        let world = server.ecs.world_mut();
        let mut players = world.query_filtered::<&mut Position, With<Player>>();
        players.single_mut(world).expect("one player").0 += by;
    };
    let waiting = |server: &mut GameServer| {
        let world = server.ecs.world_mut();
        let mut chunks = world.query::<(&ChunkPosition, &ChunkStateFlags)>();
        let mut waiting: Vec<(i32, i32)> = chunks
            .iter(world)
            .filter(|(_, flags)| flags.is_ticking() && flags.needs_population())
            .map(|(pos, _)| pos.as_tuple())
            .collect();
        waiting.sort_unstable();
        waiting
    };

    // Far to the side, then far above the area.
    for away in [DVec3::new(1000.0, 0.0, 0.0), DVec3::new(0.0, 200.0, 0.0)] {
        move_player(&mut server, away);
        tick(&mut server, &mut rx, 50);
        assert_eq!(waiting(&mut server).len(), 81, "player {away} away");
        assert!(mobs(&mut server).is_empty(), "player {away} away");
        move_player(&mut server, -away);
    }

    // Each chunk asks once a second.
    tick(&mut server, &mut rx, 25);
    let edge: Vec<(i32, i32)> = (-4..=4)
        .flat_map(|x| (-4..=4).map(move |z| (x, z)))
        .filter(|&(x, z): &(i32, i32)| x.abs() == 4 || z.abs() == 4)
        .collect();
    assert_eq!(
        waiting(&mut server),
        edge,
        "all but the chunks beside unloaded ones, where no mob can spawn"
    );
    assert!(!mobs(&mut server).is_empty(), "the pass placed herds");
}

/// The zombie spawn rule's targets.
const ZOMBIES: [&str; 2] = ["minecraft:zombie", "minecraft:zombie_villager_v2"];

/// A zombie herd: where it spawned, how many, and whether on the surface.
#[derive(Debug)]
struct ZombieHerd {
    pos: DVec3,
    count: usize,
    surface: bool,
}

/// Tick `ticks` times and collect the zombie herds that spawned (grouped by
/// spawn tick and spot), checking every tick that the zombies alive stay
/// within the monster caps (the whole radius-2 world is one census area).
fn watch_zombies(
    server: &mut GameServer,
    rx: &mut mpsc::Receiver<jolyne::valentine::McpePacket>,
    ticks: usize,
) -> Vec<ZombieHerd> {
    use crate::entity::mob::constants::{MOBS_PER_CHUNK_SURFACE, MOBS_PER_CHUNK_UNDERGROUND};
    use crate::entity::spawning::Category;
    let surface_cap = MOBS_PER_CHUNK_SURFACE[Category::Monster.index()] as usize;
    let underground_cap = MOBS_PER_CHUNK_UNDERGROUND[Category::Monster.index()] as usize;
    let mut herds = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..ticks {
        tick(server, rx, 1);
        // A rider that gets off later, of a zombie horse or a chicken, is no new herd.
        let world = server.ecs.world_mut();
        let mut riders = world.query_filtered::<Entity, With<Riding>>();
        seen.extend(riders.iter(world));
        let zombies: Vec<_> = mobs(server)
            .into_iter()
            .filter(|(_, id, _, _)| ZOMBIES.contains(&id.as_str()))
            .collect();
        let on_surface = zombies.iter().filter(|z| z.3).count();
        assert!(on_surface <= surface_cap, "{on_surface} surface zombies");
        let below = zombies.len() - on_surface;
        assert!(below <= underground_cap, "{below} underground zombies");
        let mut fresh: BTreeMap<[i64; 3], (usize, bool)> = BTreeMap::new();
        for (entity, _, pos, surface) in zombies {
            if seen.insert(entity) {
                let key = [pos.x, pos.y, pos.z].map(|v| (v * 100.0).round() as i64);
                let herd = fresh.entry(key).or_insert((0, surface));
                herd.0 += 1;
            }
        }
        herds.extend(fresh.into_iter().map(|(key, (count, surface))| ZombieHerd {
            pos: DVec3::new(key[0] as f64, key[1] as f64, key[2] as f64) / 100.0,
            count,
            surface,
        }));
    }
    herds
}

fn monster_server(terrain: &Terrain, time: i64, difficulty: Difficulty) -> TestServer {
    monster_server_seeded(terrain, time, difficulty, 7)
}

fn monster_server_seeded(
    terrain: &Terrain,
    time: i64,
    difficulty: Difficulty,
    seed: u64,
) -> TestServer {
    monster_server_with(Addons::default(), terrain, time, difficulty, seed)
}

fn monster_server_with(
    addons: Addons,
    terrain: &Terrain,
    time: i64,
    difficulty: Difficulty,
    seed: u64,
) -> TestServer {
    let (mut server, rx) = build_server_with(addons, terrain, seed);
    let registry = server
        .ecs
        .world()
        .resource::<crate::entity::mob::MobRegistry>();
    assert!(
        registry.get("minecraft:zombie").is_some(),
        "the zombie archetype compiles: {:?}",
        registry.unsupported_reason("minecraft:zombie")
    );
    let world = server.ecs.world_mut();
    world.resource_mut::<WorldTime>().ticks = time;
    *world.resource_mut::<Difficulty>() = difficulty;
    (server, rx)
}

type TestServer = (GameServer, mpsc::Receiver<jolyne::valentine::McpePacket>);

/// A biome draws from all of vanilla's rules, also from the phantom's, which spawns none:
/// without its share all others would come more often.
#[test]
fn no_vanilla_rule_is_taken_out_of_a_draw() {
    let (server, _rx) = build_server(&Terrain::plains(0), 1);
    let rules = server.ecs.world().resource::<NaturalSpawnRules>();
    let drawn: std::collections::HashSet<usize> = rules.pools.values().flatten().copied().collect();
    let mut blocked = std::collections::BTreeSet::new();
    for (index, entry) in rules.entries.iter().enumerate() {
        // The patrols of pillagers have a clock of their own.
        if entry.delay.is_some() {
            continue;
        }
        assert!(!entry.broken, "{}", entry.source);
        if entry.blocked.is_some() {
            assert!(drawn.contains(&index), "{}", entry.source);
            blocked.insert(&*entry.identifier);
        }
    }
    assert_eq!(
        blocked.into_iter().collect::<Vec<_>>(),
        // The frostbite is not in the game yet.
        ["minecraft:frostbite", "minecraft:phantom"]
    );
}

#[test]
fn zombies_spawn_in_herds_of_two_to_four_at_night_within_the_caps() {
    // Spiders and witches share the monster cap with zombies: some seeds
    // draw no zombie herd of more than one before the cap fills.
    let mut herds = Vec::new();
    for seed in 8..14 {
        let (mut server, mut rx) =
            monster_server_seeded(&Terrain::plains(2), MIDNIGHT, Difficulty::Easy, seed);
        herds.extend(watch_zombies(&mut server, &mut rx, 4000));
        if herds.iter().any(|herd| herd.count >= 2) {
            break;
        }
    }
    assert!(!herds.is_empty(), "zombies spawned at night");
    for herd in &herds {
        // The cap or a refused member can cut a herd short.
        assert!((1..=4).contains(&herd.count), "{herd:?}");
        assert!(
            herd.surface,
            "an open sky column spawns on the surface: {herd:?} of {herds:?}"
        );
        assert_eq!(herd.pos.y, f64::from(GROUND_Y + 1), "{herd:?}");
    }
    assert!(
        herds.iter().any(|herd| herd.count >= 2),
        "a herd of at least two spawned: {herds:?}"
    );
}

/// The witch's spawn rule, with the other monsters taken out of the draw
/// (it has 5 of about 500 weights): alone on the dark surface, never by
/// day.
#[test]
fn witches_spawn_one_by_one_in_the_dark() {
    const WITCH: &str = "minecraft:witch";
    for (time, spawns) in [(MIDNIGHT, true), (NOON, false)] {
        let (mut server, mut rx) =
            monster_server_seeded(&Terrain::plains(2), time, Difficulty::Easy, 21);
        let mut rules = server.ecs.world_mut().resource_mut::<NaturalSpawnRules>();
        let witches: Vec<usize> = (0..rules.entries.len())
            .filter(|&index| &*rules.entries[index].identifier == WITCH)
            .collect();
        assert_eq!(
            witches.len(),
            2,
            "one rule for sulfur caves, one for the rest"
        );
        for pool in rules.pools.values_mut() {
            pool.retain(|index| witches.contains(index));
        }
        let mut known = std::collections::HashSet::new();
        for _ in 0..4000 {
            tick(&mut server, &mut rx, 1);
            let fresh: Vec<_> = mobs(&mut server)
                .into_iter()
                .filter(|(witch, ..)| known.insert(*witch))
                .collect();
            assert!(fresh.len() <= 1, "a herd of witches: {fresh:?}");
            for (_, identifier, feet, surface) in fresh {
                assert_eq!(identifier, WITCH);
                assert!(surface && feet.y == f64::from(GROUND_Y + 1), "{feet}");
            }
            if !known.is_empty() {
                break;
            }
        }
        assert_eq!(!known.is_empty(), spawns, "at {time}");
    }
}

/// Every chunk knows a structure `name` of one piece, which fills it from the ground
/// layer up.
fn put_structure(world: &mut World, name: &str) {
    use crate::world::ChunkPos;
    use crate::world::known_structures::{BlockBox, KnownStructure};
    let mut chunks = world.query::<&mut ChunkData>();
    for mut chunk in chunks.iter_mut(world) {
        let pos = ChunkPos::new(chunk.inner.x, chunk.inner.z);
        let min = IVec3::new(pos.x * 16, i32::from(GROUND_Y), pos.z * 16);
        let hall = BlockBox {
            min,
            max: min + IVec3::new(15, 7, 15),
        };
        let known = KnownStructure::of(pos, name, hall, [hall]).unwrap();
        chunk.inner.set_known_structures(vec![known].into());
    }
}

/// Whether `feet` is in the middle column of its chunk.
fn in_the_middle(feet: DVec3) -> bool {
    let middle = |at: f64| (at.floor() as i64).rem_euclid(16) == 8;
    middle(feet.x) && middle(feet.z)
}

/// With nothing left to the biomes, a swamp hut brings witches and an outpost pillagers,
/// one by one, in the middle of it, and an igloo brings nothing.
#[test]
fn huts_and_outposts_spawn_their_own() {
    for (name, kind) in [
        ("minecraft:swamp_hut", Some("minecraft:witch")),
        ("minecraft:pillager_outpost", Some("minecraft:pillager")),
        ("minecraft:igloo", None),
    ] {
        let (mut server, mut rx) =
            monster_server_seeded(&Terrain::plains(3), MIDNIGHT, Difficulty::Easy, 23);
        let world = server.ecs.world_mut();
        world.resource_mut::<NaturalSpawnRules>().pools.clear();
        put_structure(world, name);
        let mut known = std::collections::HashSet::new();
        for _ in 0..3000 {
            tick(&mut server, &mut rx, 1);
            for (mob, identifier, feet, _) in mobs(&mut server) {
                if known.insert(mob) {
                    assert_eq!(Some(&*identifier), kind);
                    assert!(in_the_middle(feet), "{feet}");
                }
            }
            if !known.is_empty() {
                break;
            }
        }
        assert_eq!(!known.is_empty(), kind.is_some(), "{name}");
    }
}

#[test]
fn no_monster_spawns_on_peaceful() {
    let (mut server, mut rx) = monster_server(&Terrain::plains(2), MIDNIGHT, Difficulty::Peaceful);
    let herds = watch_zombies(&mut server, &mut rx, 4000);
    assert!(herds.is_empty(), "{herds:?}");
}

#[test]
fn no_zombie_spawns_on_a_sunlit_surface_at_noon() {
    let (mut server, mut rx) = monster_server(&Terrain::plains(2), NOON, Difficulty::Hard);
    let herds = watch_zombies(&mut server, &mut rx, 4000);
    assert!(herds.is_empty(), "{herds:?}");
}

/// The same noon in the rain: monsters judge the light as under a sky darkened
/// by 10 and spawn on the open ground, and the rain keeps them from burning.
#[test]
fn zombies_spawn_on_the_surface_in_the_rain_at_noon() {
    use crate::world::weather::{Weather, WeatherLevels, WeatherState};
    let (mut server, mut rx) = monster_server(&Terrain::plains(2), NOON, Difficulty::Hard);
    let world = server.ecs.world_mut();
    let rain = Weather::lasting(WeatherState::Rain, 1_000_000);
    let now = world.resource::<TickCounter>().current;
    world.insert_resource(rain);
    world.insert_resource(WeatherLevels::restored(1.0, 0.0, now, rain));
    let herds = watch_zombies(&mut server, &mut rx, 4000);
    assert!(!herds.is_empty(), "no zombie spawned in the rain");
    assert!(herds.iter().all(|herd| herd.surface), "{herds:?}");
}

#[test]
fn zombies_spawn_under_cover_in_daylight() {
    let terrain = Terrain {
        roof: true,
        ..Terrain::plains(2)
    };
    let (mut server, mut rx) = monster_server(&terrain, NOON, Difficulty::Easy);
    let herds = watch_zombies(&mut server, &mut rx, 4000);
    assert!(
        !herds.is_empty(),
        "zombies spawned in the dark under the roof"
    );
    for herd in &herds {
        assert!((1..=4).contains(&herd.count), "{herd:?}");
        // On the ground under the roof (raw brightness 0), never on the
        // sunlit roof; a floor below the surface is underground.
        assert_eq!(herd.pos.y, f64::from(GROUND_Y + 1), "{herd:?}");
        assert!(!herd.surface, "{herd:?}");
    }
}

/// The same roofed dark as above with a torch every eight blocks: every floor
/// block has block light, and no monster spawns.
#[test]
fn torches_keep_zombies_from_spawning_in_the_dark() {
    let terrain = Terrain {
        roof: true,
        ..Terrain::plains(2)
    };
    let (mut server, mut rx) = monster_server(&terrain, NOON, Difficulty::Easy);
    let world = server.ecs.world_mut();
    let torch = BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:torch")
        .expect("torch");
    let mut chunks = world.query::<&mut ChunkData>();
    for mut chunk in chunks.iter_mut(world) {
        for (x, z) in [(4, 4), (4, 12), (12, 4), (12, 12)] {
            chunk.inner.set_block(x, GROUND_Y + 1, z, torch);
        }
    }
    let floor = IVec3::new(0, i32::from(GROUND_Y) + 1, 0);
    assert_eq!(crate::world::light::block_light(world, floor), 6);
    let herds = watch_zombies(&mut server, &mut rx, 4000);
    assert!(herds.is_empty(), "{herds:?}");
}

#[test]
fn a_full_monster_cap_spawns_no_zombie() {
    let (mut server, mut rx) = monster_server(&Terrain::plains(2), MIDNIGHT, Difficulty::Easy);
    let world = server.ecs.world_mut();
    for i in 0..8 {
        let zombie = spawn_mob(
            world,
            "minecraft:zombie",
            DVec3::new(-20.5 + f64::from(i), f64::from(GROUND_Y + 1), -20.5),
            0.0,
            SpawnCause::Spawned,
        )
        .expect("zombie");
        world
            .entity_mut(zombie)
            .insert((SurfaceMob, crate::entity::mob::state::Persistent));
    }
    tick(&mut server, &mut rx, 4000);
    let zombies = mobs(&mut server)
        .into_iter()
        .filter(|(_, id, _, _)| ZOMBIES.contains(&id.as_str()))
        .count();
    assert_eq!(zombies, 8, "a full monster cap spawns nothing");
}

/// Seeded headless run over a flat grass region whose chunk columns cycle
/// through several biomes: spawned counts per biome per identifier.
/// `cargo test -p unastar seeded_spawn_report -- --ignored --nocapture`
#[test]
#[ignore = "long run; prints a report"]
fn seeded_spawn_report() {
    let biomes = [
        "minecraft:plains",
        "minecraft:forest",
        "minecraft:meadow",
        "minecraft:cherry_grove",
        "minecraft:savanna",
        "minecraft:desert",
    ];
    let terrain = Terrain {
        generated: true,
        biome_stripes: biomes.iter().map(|b| biome_id(b)).collect(),
        ..Terrain::plains(8)
    };
    let seed = 2026;
    let ticks = 6000;
    let (mut server, mut rx) = build_server(&terrain, seed);
    let mut seen = std::collections::HashSet::new();
    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    for _ in 0..ticks {
        tick(&mut server, &mut rx, 1);
        for (entity, id, pos, _) in mobs(&mut server) {
            if seen.insert(entity) {
                let cx = (pos.x.floor() as i32) >> 4;
                let len = biomes.len() as i32;
                let biome = biomes[cx.rem_euclid(len) as usize];
                *counts.entry((biome.to_owned(), id)).or_default() += 1;
            }
        }
    }
    let mut report = format!(
        "seed {seed}, flat grass, {} chunks, {ticks} ticks (world-generation pass + cycle)\n",
        (2 * terrain.radius + 1).pow(2)
    );
    for ((biome, id), count) in &counts {
        report.push_str(&format!("{biome:24} {id:20} {count}\n"));
    }
    report.push_str(&format!(
        "spawned {}, alive at end {}\n",
        seen.len(),
        mobs(&mut server).len()
    ));
    println!("{report}");
}

/// The bee's `biome_filter` is a bare array of three tests, which all have to
/// pass: no biome is plains, sunflower plains and a flower forest at once, so
/// the rule draws nowhere, and bees come with their nests.
#[test]
fn the_bee_rule_fits_no_biome() {
    let (server, _rx) = build_server(&Terrain::plains(0), 1);
    let rules = server.ecs.world().resource::<NaturalSpawnRules>();
    let own: Vec<usize> = (0..rules.entries.len())
        .filter(|&index| &*rules.entries[index].identifier == "minecraft:bee")
        .collect();
    assert_eq!(own.len(), 1);
    assert_eq!(rules.entries[own[0]].blocked, None, "a bee can spawn");
    assert!(rules.pools.contains_key(&biome_id("minecraft:plains")));
    for (biome, pool) in &rules.pools {
        assert!(!pool.contains(&own[0]), "biome {biome}");
    }
}

/// The spawn rules of the wolf, the ocelot and the parrot: fresh forests get
/// wolves in the woods coat, fresh jungles ocelots and parrots, all on the
/// grass, and fresh plains none of them. A herd is a rare draw, so worlds are made until one has
/// its mob.
#[test]
fn forests_get_wolves_and_jungles_ocelots() {
    use crate::entity::definition::metadata::EntityMetadata;
    use crate::entity::mob::components::variant::appearance_id;

    let animals = |biome: &str, seed: u64| {
        let terrain = Terrain {
            biome: biome_id(biome),
            generated: true,
            ..Terrain::plains(4)
        };
        let (mut server, mut rx) = build_server(&terrain, seed);
        tick(&mut server, &mut rx, 2);
        let found = mobs(&mut server);
        (server, found)
    };
    for (biome, animal) in [
        ("minecraft:forest", "minecraft:wolf"),
        ("minecraft:jungle", "minecraft:ocelot"),
        ("minecraft:jungle", "minecraft:parrot"),
    ] {
        let (server, herd) = (0..40)
            .find_map(|seed| {
                let (server, mut found) = animals(biome, seed);
                found.retain(|(_, id, _, _)| id == animal);
                (!found.is_empty()).then_some((server, found))
            })
            .unwrap_or_else(|| panic!("no {animal} in 40 worlds of {biome}"));
        for (mob, _, feet, surface) in herd {
            assert!(surface, "{animal} at {feet}");
            // A tick of gravity and pushing may have moved it.
            assert!((feet.y - f64::from(GROUND_Y + 1)).abs() < 0.1, "{feet}");
            if animal == "minecraft:wolf" {
                let metadata = server.ecs.world().get::<EntityMetadata>(mob).unwrap();
                assert_eq!(
                    appearance_id(metadata, jolyne::valentine::actor_data_i_ds::VARIANT),
                    Some(8)
                );
            }
        }
    }
    for seed in 0..5 {
        let (_, found) = animals("minecraft:plains", seed);
        assert!(
            found.iter().all(|(_, id, _, _)| ![
                "minecraft:wolf",
                "minecraft:ocelot",
                "minecraft:parrot"
            ]
            .contains(&id.as_str())),
            "{found:?}"
        );
    }
}
