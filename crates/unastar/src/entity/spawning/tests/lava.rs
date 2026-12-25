//! Striders spawning by their rule: in lava below ground, in the Nether's
//! biomes, in herds of two to four.

use super::water::fill;
use super::*;

const STRIDER: &str = "minecraft:strider";
/// The floor of the cave under the ground layer, far enough from the player.
const FLOOR: i16 = 36;

/// The herds of striders, by where they spawned, that `ticks` ticks bring to a
/// peaceful world of `biome` over a cave with `lava` on its floor or without.
/// Every mob is removed again at once, so the caps never fill.
fn herds(biome: &str, lava: bool, ticks: usize) -> Vec<(DVec3, usize)> {
    let terrain = Terrain {
        ground: *blocks::STONE,
        biome: biome_id(biome),
        ..Terrain::plains(6)
    };
    let (mut server, mut rx) = build_server(&terrain, 17);
    let world = server.ecs.world_mut();
    *world.resource_mut::<Difficulty>() = Difficulty::Peaceful;
    fill(world, FLOOR..=FLOOR, *blocks::STONE);
    fill(world, FLOOR + 6..=FLOOR + 6, *blocks::STONE);
    if lava {
        let lava = BlockRegistry::vanilla()
            .default_state_id_by_name("minecraft:lava")
            .unwrap();
        fill(world, FLOOR + 1..=FLOOR + 3, lava);
    }
    let mut herds = Vec::new();
    for _ in 0..ticks {
        tick(&mut server, &mut rx, 1);
        let mut fresh: Vec<(DVec3, usize)> = Vec::new();
        for (mob, identifier, feet, _) in mobs(&mut server) {
            server.ecs.world_mut().despawn(mob);
            // A baby on its parent's back is no herd of its own.
            if identifier != STRIDER || feet.y != f64::from(FLOOR + 1) {
                continue;
            }
            match fresh.iter_mut().find(|(at, _)| *at == feet) {
                Some((_, count)) => *count += 1,
                None => fresh.push((feet, 1)),
            }
        }
        herds.extend(fresh);
    }
    herds
}

#[test]
fn striders_spawn_in_herds_in_the_lava_of_the_nether() {
    for biome in ["minecraft:hell", "minecraft:warped_forest"] {
        let herds = herds(biome, true, 1500);
        assert!(!herds.is_empty(), "no strider in {biome}");
        assert!(
            herds.iter().all(|(_, count)| (1..=4).contains(count)),
            "{herds:?}"
        );
        assert!(herds.iter().any(|(_, count)| *count >= 2), "{herds:?}");
    }
}

#[test]
fn no_strider_spawns_without_lava_or_outside_the_nether() {
    for (biome, lava) in [("minecraft:hell", false), ("minecraft:plains", true)] {
        let herds = herds(biome, lava, 1500);
        assert!(herds.is_empty(), "{biome}: {herds:?}");
    }
}
