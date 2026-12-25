//! The spawn rules of single mobs, each alone in the draw: the ground, biome,
//! light and difficulty its rule names bring it in its herds, and nothing else
//! does.

use super::*;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::riding::{Riding, riders_of};
use jolyne::valentine::actor_flags;

const GRASS: &str = "minecraft:grass_block";
const SAND: &str = "minecraft:sand";
const STONE: &str = "minecraft:stone";
const PLAINS: &str = "minecraft:plains";

/// Where and when a rule is tried.
#[derive(Clone, Copy)]
struct Place {
    biome: &'static str,
    ground: &'static str,
    /// Under a stone roof four blocks up, so underground.
    cave: bool,
    time: i64,
    difficulty: Difficulty,
}

/// Open ground at midnight on easy.
fn night(biome: &'static str, ground: &'static str) -> Place {
    Place {
        biome,
        ground,
        cave: false,
        time: MIDNIGHT,
        difficulty: Difficulty::Easy,
    }
}

/// A server at `place` whose rules can only spawn `mob`.
fn alone(mob: &str, place: Place, seed: u64) -> TestServer {
    let terrain = Terrain {
        ground: BlockRegistry::vanilla()
            .default_state_id_by_name(place.ground)
            .expect(place.ground),
        biome: biome_id(place.biome),
        roof: place.cave,
        // A herd about every ten ticks: they come at least 24 blocks from the
        // player, and not in the outermost chunks.
        ..Terrain::plains(3)
    };
    let (mut server, rx) = monster_server_seeded(&terrain, place.time, place.difficulty, seed);
    let mut rules = server.ecs.world_mut().resource_mut::<NaturalSpawnRules>();
    let own: Vec<usize> = (0..rules.entries.len())
        .filter(|&index| &*rules.entries[index].identifier == mob)
        .collect();
    assert!(!own.is_empty(), "{mob} has no compiled spawn rule");
    for pool in rules.pools.values_mut() {
        pool.retain(|index| own.contains(index));
    }
    (server, rx)
}

/// The members of a herd: who they are and whether they are babies.
struct Herd {
    feet: DVec3,
    surface: bool,
    members: Vec<(String, bool)>,
}

/// The herds that spawn until `enough` are there, at most in `ticks` ticks.
/// Every mob is removed again at once with its riders, which count for no
/// herd, so the caps never fill.
fn herds((server, rx): &mut TestServer, ticks: usize, enough: usize) -> Vec<Herd> {
    let mut herds: Vec<Herd> = Vec::new();
    for _ in 0..ticks {
        tick(server, rx, 1);
        let first = herds.len();
        for (mob, identifier, feet, surface) in mobs(server) {
            let world = server.ecs.world_mut();
            if world.get_entity(mob).is_err() || world.get::<Riding>(mob).is_some() {
                continue;
            }
            for rider in riders_of(world, mob).to_vec() {
                world.despawn(rider);
            }
            let flags = world.get::<ActorFlags>(mob).unwrap();
            let member = (identifier, flags.get(actor_flags::BABY).unwrap());
            world.despawn(mob);
            let beside = |herd: &&mut Herd| herd.feet.distance(feet) < 0.5;
            match herds[first..].iter_mut().find(beside) {
                Some(herd) => herd.members.push(member),
                None => herds.push(Herd {
                    feet,
                    surface,
                    members: vec![member],
                }),
            }
        }
        if herds.len() >= enough {
            break;
        }
    }
    herds
}

fn on_the_ground(herd: &Herd) -> bool {
    (herd.feet.y - f64::from(GROUND_Y + 1)).abs() < 1.0e-3
}

/// The surface monsters: each appears at night on the ground of its biome, in
/// herds of its size, and not by day, on peaceful or in another biome.
#[test]
fn surface_monsters_spawn_at_night_in_their_biomes() {
    for (mob, place, most) in [
        ("minecraft:creeper", night(PLAINS, GRASS), 1),
        ("minecraft:skeleton", night(PLAINS, GRASS), 2),
        ("minecraft:spider", night(PLAINS, GRASS), 1),
        ("minecraft:enderman", night(PLAINS, GRASS), 2),
        ("minecraft:bogged", night("minecraft:swampland", GRASS), 2),
        ("minecraft:husk", night("minecraft:desert", SAND), 4),
        ("minecraft:parched", night("minecraft:desert", SAND), 2),
    ] {
        let mut server = alone(mob, place, 31);
        let found = herds(&mut server, 3000, 20);
        assert!(found.len() >= 20, "{mob}: {} herds", found.len());
        for herd in &found {
            let count = herd.members.iter().filter(|(id, _)| id == mob).count();
            assert!(count <= most, "{mob}: {count} at once");
            assert!(herd.surface, "{mob}");
            assert!(on_the_ground(herd), "{mob} at {}", herd.feet);
        }
        // An enderman may teleport away from the other in its first tick.
        if most > 1 && mob != "minecraft:enderman" {
            assert!(found.iter().any(|herd| herd.members.len() > 1), "{mob}");
        }
        for elsewhere in [
            Place {
                time: NOON,
                ..place
            },
            Place {
                biome: "minecraft:mushroom_island",
                ..place
            },
            Place {
                difficulty: Difficulty::Peaceful,
                ..place
            },
        ] {
            let found = herds(&mut alone(mob, elsewhere, 32), 150, 1);
            assert!(found.is_empty(), "{mob} in {}", elsewhere.biome);
        }
    }
}

/// The cave spider's rule: in the dark of sulfur caves, below the surface.
#[test]
fn cave_spiders_spawn_in_sulfur_caves() {
    const SULFUR: &str = "minecraft:sulfur_caves";
    let cave = |biome| Place {
        cave: true,
        ..night(biome, STONE)
    };
    let mob = "minecraft:cave_spider";
    let found = herds(&mut alone(mob, cave(SULFUR), 33), 3000, 4);
    assert!(!found.is_empty());
    for herd in &found {
        assert_eq!(herd.members, [(mob.to_owned(), false)]);
        assert!(!herd.surface);
        assert!(on_the_ground(herd), "{}", herd.feet);
    }
    for place in [night(SULFUR, STONE), cave(PLAINS)] {
        assert!(herds(&mut alone(mob, place, 34), 150, 1).is_empty());
    }
}

/// The bat's rule: on dark stone below the surface, on peaceful too; not on
/// grass, and not under the sky.
#[test]
fn bats_spawn_on_dark_stone_underground() {
    let mob = "minecraft:bat";
    let cave = |ground| Place {
        cave: true,
        time: NOON,
        difficulty: Difficulty::Peaceful,
        ..night(PLAINS, ground)
    };
    let found = herds(&mut alone(mob, cave(STONE), 35), 3000, 4);
    assert!(!found.is_empty());
    for herd in &found {
        assert!(!herd.surface);
        assert!(herd.members.iter().all(|(id, _)| id == mob));
    }
    let open = Place {
        cave: false,
        ..cave(STONE)
    };
    for place in [cave(GRASS), open] {
        assert!(herds(&mut alone(mob, place, 36), 150, 1).is_empty());
    }
}

/// The mooshroom's and the polar bear's rules: by day in their biomes, a herd
/// of mooshrooms, and a bear alone or with a cub.
#[test]
fn mooshrooms_and_polar_bears_spawn_by_day_in_their_biomes() {
    let day = |biome, ground| Place {
        time: NOON,
        difficulty: Difficulty::Peaceful,
        ..night(biome, ground)
    };
    let island = day("minecraft:mushroom_island", "minecraft:mycelium");
    let ice = day("minecraft:ice_plains", "minecraft:snow");
    for (mob, place, most) in [
        ("minecraft:mooshroom", island, 8),
        ("minecraft:polar_bear", ice, 2),
    ] {
        let found = herds(&mut alone(mob, place, 37), 3000, 12);
        assert!(!found.is_empty(), "no {mob}");
        for herd in &found {
            assert!(herd.members.iter().all(|(id, _)| id == mob));
            assert!(herd.members.len() <= most && herd.surface, "{mob}");
            if mob == "minecraft:polar_bear" && herd.members.len() == 2 {
                assert!(herd.members.iter().any(|(_, baby)| *baby), "no cub");
            }
        }
        assert!(found.iter().any(|herd| herd.members.len() > 1), "{mob}");
        let dark = Place {
            time: MIDNIGHT,
            ..place
        };
        let plains = Place {
            biome: PLAINS,
            ..place
        };
        for place in [dark, plains] {
            let found = herds(&mut alone(mob, place, 38), 150, 1);
            assert!(
                found.is_empty(),
                "{mob} in {} at {}",
                place.biome,
                place.time
            );
        }
    }
}

/// The zombie rule's `permute_type`: now and then a herd member is a zombie
/// villager.
#[test]
fn some_zombies_of_a_herd_are_zombie_villagers() {
    let mut server = alone("minecraft:zombie", night(PLAINS, GRASS), 39);
    let (mut zombies, mut villagers) = (0, 0);
    for _ in 0..60 {
        for (id, _) in herds(&mut server, 400, 1)
            .iter()
            .flat_map(|herd| &herd.members)
        {
            match id.as_str() {
                "minecraft:zombie_villager_v2" => villagers += 1,
                "minecraft:zombie" => zombies += 1,
                other => panic!("{other} in a zombie herd"),
            }
        }
        if villagers > 0 && zombies > 20 {
            break;
        }
    }
    assert!(villagers > 0, "none beside {zombies} zombies");
    assert!(villagers * 4 < zombies, "{villagers} of {zombies}");
}

/// The stray's `minecraft:spawn_event`, `change_to_skeleton`: on the ground in
/// the snow most strays stay strays, and some are skeletons after half a
/// second (`transformation`).
#[test]
fn most_strays_stay_strays_and_some_turn_into_skeletons() {
    const STRAY: &str = "minecraft:stray";
    let place = night("minecraft:ice_plains", "minecraft:snow");
    let (mut server, mut rx) = alone(STRAY, place, 40);
    let mut born: HashMap<Entity, usize> = HashMap::new();
    let (mut strays, mut skeletons) = (0, 0);
    for now in 0..5_000 {
        tick(&mut server, &mut rx, 1);
        for (mob, identifier, ..) in mobs(&mut server) {
            if identifier == "minecraft:skeleton" {
                skeletons += 1;
            } else {
                assert_eq!(identifier, STRAY);
                if now - *born.entry(mob).or_insert(now) < 20 {
                    continue;
                }
                strays += 1;
            }
            server.ecs.world_mut().despawn(mob);
        }
        if strays >= 20 && skeletons >= 2 {
            break;
        }
    }
    assert!(strays >= 20 && skeletons >= 2, "{strays} and {skeletons}");
    assert!(skeletons < strays, "{skeletons} of {strays} turned");
}
