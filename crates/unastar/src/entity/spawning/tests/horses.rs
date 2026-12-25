//! The spawn rules of the horse family: herds of one coat on the plains by
//! day, and a zombie horseman in the dark.

use std::collections::BTreeSet;

use super::*;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::TamemountConfig;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::riding::riders_of;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};

/// The first herd of `identifier` in a world where nothing else spawns.
fn first_herd(
    identifier: &str,
    biome: &str,
    time: i64,
    difficulty: Difficulty,
) -> (GameServer, Vec<Entity>) {
    first_herd_at_light(identifier, biome, time, difficulty, 0)
}

/// [`first_herd`] where every floor block has the block light `lit`, from a
/// layer of light blocks three blocks up as in the BDS run (0: none).
fn first_herd_at_light(
    identifier: &str,
    biome: &str,
    time: i64,
    difficulty: Difficulty,
    lit: u8,
) -> (GameServer, Vec<Entity>) {
    // Animals need more room than monsters: they are drawn less often.
    let radius = if difficulty == Difficulty::Peaceful {
        6
    } else {
        2
    };
    let terrain = Terrain {
        biome: biome_id(biome),
        ..Terrain::plains(radius)
    };
    let (mut server, mut rx) = monster_server_seeded(&terrain, time, difficulty, 31);
    if lit > 0 {
        let lamp = format!("minecraft:light_block_{}", lit + 3);
        let lamp = BlockRegistry::vanilla()
            .default_state_id_by_name(&lamp)
            .expect("a light block of each level");
        let world = server.ecs.world_mut();
        for mut chunk in world.query::<&mut ChunkData>().iter_mut(world) {
            for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
                chunk.inner.set_block(x, GROUND_Y + 4, z, lamp);
            }
        }
        let floor = IVec3::new(0, i32::from(GROUND_Y) + 1, 0);
        assert_eq!(crate::world::light::block_light(world, floor), lit);
    }
    let mut rules = server.ecs.world_mut().resource_mut::<NaturalSpawnRules>();
    let own: Vec<usize> = (0..rules.entries.len())
        .filter(|&index| &*rules.entries[index].identifier == identifier)
        .collect();
    assert!(!own.is_empty(), "{identifier} has spawn rules");
    for pool in rules.pools.values_mut() {
        pool.retain(|index| own.contains(index));
    }
    let mut herd = Vec::new();
    for _ in 0..4000 {
        tick(&mut server, &mut rx, 1);
        herd = mobs(&mut server);
        if !herd.is_empty() {
            break;
        }
    }
    for (_, id, feet, surface) in &herd {
        assert_eq!(id, identifier);
        assert!(*surface && feet.y == f64::from(GROUND_Y + 1), "{feet}");
    }
    // A herd spawns on one spot; another chunk may have got one in that tick.
    let spot = herd.first().map(|(_, _, feet, _)| *feet);
    herd.retain(|(_, _, feet, _)| Some(*feet) == spot);
    let herd = herd.into_iter().map(|(mob, ..)| mob).collect();
    (server, herd)
}

/// A herd event only gives the coat: its horses are wild adults and foals as
/// any other, all of one coat.
#[test]
fn horses_and_donkeys_spawn_in_herds_by_day() {
    for (identifier, biome, largest) in [
        ("minecraft:horse", "minecraft:plains", 6),
        ("minecraft:horse", "minecraft:savanna", 6),
        ("minecraft:donkey", "minecraft:plains", 3),
        ("minecraft:donkey", "minecraft:meadow", 2),
    ] {
        let (server, herd) = first_herd(identifier, biome, NOON, Difficulty::Peaceful);
        assert!(
            (1..=largest).contains(&herd.len()),
            "{identifier}: {herd:?}"
        );
        let world = server.ecs.world();
        let coat = |mob: Entity| {
            appearance_id(world.get::<EntityMetadata>(mob).unwrap(), ids::VARIANT).unwrap()
        };
        for &mob in &herd {
            assert_eq!(coat(mob), coat(herd[0]), "{identifier} in {biome}");
            let foal = world.get::<ActorFlags>(mob).unwrap();
            let foal = foal.get(actor_flags::BABY).unwrap();
            assert_ne!(foal, world.get::<TamemountConfig>(mob).is_some());
        }
    }
    let (_, herd) = first_herd(
        "minecraft:horse",
        "minecraft:plains",
        MIDNIGHT,
        Difficulty::Easy,
    );
    assert!(herd.is_empty(), "not in the dark");
}

#[test]
fn a_zombie_horseman_spawns_in_the_dark() {
    const HORSE: &str = "minecraft:zombie_horse";
    let (server, horses) = first_herd(HORSE, "minecraft:plains", MIDNIGHT, Difficulty::Easy);
    assert_eq!(horses.len(), 1);
    let world = server.ecs.world();
    let flags = world.get::<ActorFlags>(horses[0]).unwrap();
    assert!(!flags.get(actor_flags::BABY).unwrap());
    let riders = riders_of(world, horses[0]);
    assert_eq!(riders.len(), 1);
    let rider = world.get::<MobKind>(riders[0]).unwrap();
    assert_eq!(&*rider.0.identifier, "minecraft:zombie");
    for (time, difficulty) in [(NOON, Difficulty::Easy), (MIDNIGHT, Difficulty::Peaceful)] {
        let (_, horses) = first_herd(HORSE, "minecraft:plains", time, difficulty);
        assert!(horses.is_empty(), "at {time} on {difficulty:?}");
    }
}

/// A zombie horse asks for no block light of 0, as other monsters do: BDS
/// 1.26.51 spawned one with its rider on floors at 1 and at 7. Its spawn rule
/// ends at 7.
#[test]
fn a_zombie_horseman_spawns_in_the_light_bds_spawned_it_in() {
    let table: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/light/spawns.json"
    ))
    .unwrap();
    let spawned: BTreeSet<u8> = table["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kinds"].get("zombie on zombie_horse").is_some())
        .map(|row| row["feet"].as_u64().unwrap() as u8)
        .collect();
    assert!(spawned.len() > 1 && spawned.iter().all(|lit| *lit > 0));
    for lit in spawned.into_iter().chain([8]) {
        let (server, horses) = first_herd_at_light(
            "minecraft:zombie_horse",
            "minecraft:plains",
            MIDNIGHT,
            Difficulty::Normal,
            lit,
        );
        assert_eq!(horses.len(), usize::from(lit < 8), "block light {lit}");
        for horse in horses {
            assert_eq!(riders_of(server.ecs.world(), horse).len(), 1);
        }
    }
}
