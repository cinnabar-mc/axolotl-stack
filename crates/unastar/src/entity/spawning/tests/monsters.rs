//! The spawn rules of single mobs, each alone in the draw: the ground, biome,
//! light and difficulty its rule names bring it in its herds, and nothing else
//! does.

use super::*;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::MobBrain;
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
    alone_with(Addons::default(), mob, place, seed)
}

/// [`alone`] on a server with packs.
fn alone_with(addons: Addons, mob: &str, place: Place, seed: u64) -> TestServer {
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
    let (mut server, rx) =
        monster_server_with(addons, &terrain, place.time, place.difficulty, seed);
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

/// The enderman's rules outside the Overworld, decided by the biome alone: one
/// at a time below the surface in the Nether, in the warped forest too, and up
/// to four on the surface of the End.
#[test]
fn endermen_have_rules_for_the_nether_and_the_end() {
    let mob = "minecraft:enderman";
    for (biome, ground) in [
        ("minecraft:hell", "minecraft:netherrack"),
        ("minecraft:warped_forest", "minecraft:warped_nylium"),
    ] {
        let cave = Place {
            cave: true,
            ..night(biome, ground)
        };
        let found = herds(&mut alone(mob, cave, 41), 3000, 4);
        assert!(!found.is_empty(), "{biome}");
        for herd in &found {
            assert_eq!(herd.members.len(), 1, "{biome}");
            assert!(!herd.surface, "{biome}: {}", herd.feet);
        }
        let open = night(biome, ground);
        assert!(herds(&mut alone(mob, open, 42), 150, 1).is_empty());
    }
    let end = night("minecraft:the_end", "minecraft:end_stone");
    let found = herds(&mut alone(mob, end, 43), 3000, 20);
    assert!(found.len() >= 20, "{} herds", found.len());
    assert!(found.iter().all(|herd| herd.surface));
    // Some may teleport away in their first tick; no other rule has over two.
    let most = found.iter().map(|herd| herd.members.len()).max();
    assert!(most > Some(2) && most <= Some(4), "{most:?}");
}

/// The rules for sulfur caves of the creeper, the skeleton and the zombie:
/// always two. The skeleton's other rule names the soul sand valley as well.
#[test]
fn sulfur_caves_have_pairs_of_monsters() {
    for mob in [
        "minecraft:creeper",
        "minecraft:skeleton",
        "minecraft:zombie",
    ] {
        let place = night("minecraft:sulfur_caves", STONE);
        let found = herds(&mut alone(mob, place, 44), 3000, 10);
        assert!(found.len() >= 10, "{mob}: {} herds", found.len());
        for herd in &found {
            assert_eq!(herd.members.len(), 2, "{mob}: {:?}", herd.members);
        }
    }
    let valley = night("minecraft:soulsand_valley", "minecraft:soul_soil");
    let found = herds(&mut alone("minecraft:skeleton", valley, 45), 3000, 10);
    assert!(found.len() >= 10, "{} herds", found.len());
    assert!(found.iter().all(|herd| herd.members.len() <= 2));
}

/// The creeper's `density_limit`: five on the surface, fewer than the eight
/// monsters there is room for.
#[test]
fn five_creepers_fill_the_surface() {
    let (mut server, mut rx) = alone("minecraft:creeper", night(PLAINS, GRASS), 46);
    let mut most = 0;
    for _ in 0..800 {
        tick(&mut server, &mut rx, 1);
        let creepers = mobs(&mut server);
        most = most.max(creepers.len());
        // They stay where they are counted, and do not explode.
        for (creeper, ..) in creepers {
            server
                .ecs
                .world_mut()
                .entity_mut(creeper)
                .remove::<MobBrain>();
        }
    }
    assert_eq!(most, 5);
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
/// of mooshrooms, and a bear alone or with a cub, on a frozen ocean only on ice.
#[test]
fn mooshrooms_and_polar_bears_spawn_by_day_in_their_biomes() {
    let day = |biome, ground| Place {
        time: NOON,
        difficulty: Difficulty::Peaceful,
        ..night(biome, ground)
    };
    let island = day("minecraft:mushroom_island", "minecraft:mycelium");
    let snow = day("minecraft:ice_plains", "minecraft:snow");
    let ice = day("minecraft:frozen_ocean", "minecraft:ice");
    for (mob, place, most) in [
        ("minecraft:mooshroom", island, 8),
        ("minecraft:polar_bear", snow, 2),
        ("minecraft:polar_bear", ice, 2),
    ] {
        let found = herds(&mut alone(mob, place, 37), 3000, 20);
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

/// On snow over a frozen ocean there is no polar bear.
#[test]
fn polar_bears_of_a_frozen_ocean_need_ice() {
    let place = Place {
        time: NOON,
        difficulty: Difficulty::Peaceful,
        ..night("minecraft:frozen_ocean", "minecraft:snow")
    };
    let found = herds(&mut alone("minecraft:polar_bear", place, 47), 600, 1);
    assert!(found.is_empty(), "at {}", found[0].feet);
}

/// The stray's two rules: on the surface in the snow, and at sea level (y 60
/// to 66) in a frozen ocean, below the surface too.
#[test]
fn strays_of_a_frozen_ocean_stay_at_sea_level() {
    const STRAY: &str = "minecraft:stray";
    // The top of the roof, at y 67, is the surface.
    let roofed = |biome| Place {
        cave: true,
        ..night(biome, "minecraft:packed_ice")
    };
    for (biome, at_sea_level) in [
        ("minecraft:frozen_ocean", true),
        ("minecraft:ice_plains", false),
    ] {
        let found = herds(&mut alone(STRAY, roofed(biome), 48), 3000, 10);
        assert!(found.len() >= 10, "{biome}: {} herds", found.len());
        for herd in &found {
            assert_eq!(on_the_ground(herd), at_sea_level, "{biome}: {}", herd.feet);
            assert_eq!(herd.surface, !at_sea_level, "{biome}");
            assert!(herd.members.len() <= 2, "{biome}");
        }
    }
    let open = night("minecraft:frozen_ocean", "minecraft:packed_ice");
    let found = herds(&mut alone(STRAY, open, 49), 3000, 4);
    assert!(!found.is_empty() && found.iter().all(|herd| herd.surface));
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

/// An entity of a pack spawns by the rule of the pack, as its vanilla class does or,
/// without one, wherever the rule lets it, and counts toward the cap the rule names.
#[test]
fn entities_of_packs_spawn_by_their_rules() {
    use crate::entity::spawning::rules::{Category, SpawnEntry};
    use crate::registry::addons::tests::{like, pack};
    use serde_json::json;
    let rule = |identifier: &str| {
        json!({"format_version": "1.8.0", "minecraft:spawn_rules": {
            "description": {"identifier": identifier, "population_control": "animal"},
            "conditions": [{
                "minecraft:spawns_on_surface": {},
                "minecraft:spawns_on_block_filter": GRASS,
                "minecraft:brightness_filter": {"min": 7, "max": 15,
                    "adjust_for_weather": false},
                "minecraft:weight": {"default": 10},
                "minecraft:herd": {"min_size": 2, "max_size": 3},
                "minecraft:biome_filter": {"test": "has_biome_tag", "operator": "==",
                    "value": "animal"}}]}})
    };
    let mut blob = like("minecraft:cow", "ours:blob");
    let description = &mut blob["minecraft:entity"]["description"];
    description
        .as_object_mut()
        .unwrap()
        .remove("runtime_identifier");
    let addons = || {
        let documents = [
            ("entities/cow.json", like("minecraft:cow", "ours:cow")),
            ("entities/blob.json", blob.clone()),
            ("spawn_rules/cow.json", rule("ours:cow")),
            ("spawn_rules/blob.json", rule("ours:blob")),
            ("spawn_rules/nobody.json", rule("ours:nobody")),
        ];
        Addons::read(vec![pack("p", &documents)])
    };
    let day = Place {
        time: NOON,
        ..night(PLAINS, GRASS)
    };
    for mob in ["ours:cow", "ours:blob"] {
        let mut server = alone_with(addons(), mob, day, 5);
        let rules = server.0.ecs.world().resource::<NaturalSpawnRules>();
        assert_eq!(rules.category(mob), Some(Category::Animal));
        assert_eq!(rules.category("ours:nobody"), None);
        let nobody = |entry: &&SpawnEntry| &*entry.identifier == "ours:nobody";
        assert!(rules.entries.iter().find(nobody).unwrap().blocked.is_some());
        let found = herds(&mut server, 2000, 2);
        assert!(!found.is_empty(), "{mob}");
        for herd in &found {
            assert!((1..=3).contains(&herd.members.len()), "{mob}");
            assert!(herd.members.iter().all(|(name, _)| name == mob), "{mob}");
            assert!(herd.surface && on_the_ground(herd), "{mob}");
        }
        let dark = alone_with(addons(), mob, night(PLAINS, GRASS), 5);
        assert!(herds(&mut { dark }, 150, 1).is_empty(), "{mob} at night");
    }
}

/// A rule that can spawn nothing takes no draws from the others, says why, and no
/// number in it overflows.
#[test]
fn broken_rules_of_a_pack_leave_the_others_alone() {
    use crate::registry::addons::tests::{like, pack};
    use serde_json::json;
    let rule = |identifier: &str, control: &str| {
        let all = json!({
            "minecraft:spawns_on_surface": {},
            "minecraft:spawns_on_block_filter": GRASS,
            "minecraft:weight": {"default": i32::MAX, "rarity": i32::MAX},
            "minecraft:herd": {"min_size": i32::MIN, "max_size": i32::MAX},
            "minecraft:permute_type": [
                {"weight": i32::MAX, "entity_type": identifier},
                {"weight": i32::MAX, "min_guaranteed": i32::MAX}]});
        json!({"format_version": "1.8.0", "minecraft:spawn_rules": {
            "description": {"identifier": identifier, "population_control": control},
            "conditions": [all, all, all]}})
    };
    let documents = [
        ("entities/cow.json", like("minecraft:cow", "ours:cow")),
        ("entities/pig.json", like("minecraft:pig", "ours:pig")),
        ("spawn_rules/nobody.json", rule("ours:nobody", "animal")),
        ("spawn_rules/cow.json", rule("ours:cow", "animals")),
        ("spawn_rules/pig.json", rule("ours:pig", "animal")),
    ];
    let mut addons = Addons::read(vec![pack("p", &documents)]);
    let (server, _rx) = build_server_with(
        Addons::read(vec![pack("p", &documents)]),
        &Terrain::plains(0),
        5,
    );
    let mobs = server
        .ecs
        .world()
        .resource::<crate::entity::mob::MobRegistry>();
    let blocks = BlockRegistry::vanilla();
    let rules = crate::entity::spawning::compile(&addons.spawn_rules(), mobs, blocks);
    addons.check_spawn_rules(&rules);
    for (file, reason) in [
        ("p/spawn_rules/nobody.json", "spawns nothing"),
        ("p/spawn_rules/cow.json", "population_control \"animals\""),
    ] {
        let named = |line: &String| line.contains(file) && line.contains(reason);
        assert!(addons.problems().iter().any(named), "{file}");
    }
    let drawn: std::collections::BTreeSet<&str> = rules
        .pools
        .values()
        .flatten()
        .map(|&index| &*rules.entries[index].identifier)
        .collect();
    assert!(drawn.contains("ours:pig") && drawn.contains("minecraft:cow"));
    assert!(!drawn.contains("ours:nobody") && !drawn.contains("ours:cow"));

    // Drawing among the largest numbers of a rule goes on for some ticks.
    let day = Place {
        time: NOON,
        ..night(PLAINS, GRASS)
    };
    let addons = Addons::read(vec![pack("p", &documents)]);
    let (mut server, mut rx) = alone_with(addons, "ours:pig", day, 5);
    let world = server.ecs.world_mut();
    for entry in &mut world.resource_mut::<NaturalSpawnRules>().entries {
        entry.rarity = 0;
    }
    tick(&mut server, &mut rx, 200);
}
