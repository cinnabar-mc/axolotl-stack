//! The End's spawn rule, as the pack ships it.

use std::collections::HashSet;

use super::*;

/// On end stone under the End's biome only endermen spawn, and in herds. (At
/// night: that the End knows no day belongs to the rules of the dimensions.)
#[test]
fn only_endermen_spawn_in_the_end() {
    let end_stone = BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:end_stone")
        .expect("end stone");
    let terrain = Terrain {
        ground: end_stone,
        biome: biome_id("minecraft:the_end"),
        ..Terrain::plains(2)
    };
    let mut largest = 0;
    for seed in 30..40 {
        let (mut server, mut rx) =
            monster_server_seeded(&terrain, MIDNIGHT, Difficulty::Easy, seed);
        let mut known = HashSet::new();
        for _ in 0..2000 {
            tick(&mut server, &mut rx, 1);
            let fresh: Vec<_> = mobs(&mut server)
                .into_iter()
                .filter(|(mob, ..)| known.insert(*mob))
                .collect();
            for (_, identifier, ..) in &fresh {
                assert_eq!(identifier, "minecraft:enderman");
            }
            largest = largest.max(fresh.len());
        }
        if largest >= 2 {
            return;
        }
    }
    panic!("no herd in ten Ends: at most {largest} at once");
}
