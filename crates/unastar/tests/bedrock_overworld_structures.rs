//! The structures BDS 1.26.51 builds in code in its Overworld, as the Bedrock-style
//! generator makes them: whole chunks from the pipeline against saved ones.
#![cfg(feature = "bedrock-worldgen")]

use std::collections::BTreeMap;

use serde::Deserialize;
use unastar::registry::BlockRegistry;
use unastar::registry::block::StateValue;
use unastar::world::generator::bedrock::for_dimension;
use unastar::world::generator::{ChunkPipeline, JavaDimension};
use unastar::world::{Chunk, ChunkPos};
use unastar_packs::nbt::{Encoding, Tag, read_compound};

/// `bds_1_26_51_strongholds.json`.
#[derive(Deserialize)]
struct Fixture {
    strongholds: Vec<Stronghold>,
}

#[derive(Deserialize)]
struct Stronghold {
    seed: i64,
    /// Its box: least corner, greatest corner.
    portal_room: [i32; 6],
    /// Place, direction and whether there is an eye in it.
    frames: Vec<(i32, i32, i32, String, i32)>,
    /// Place, loot table and its seed.
    chests: Vec<(i32, i32, i32, String, i64)>,
    /// A row of x for every y and z of the portal room.
    bricks: Vec<String>,
}

/// Generated features keep large plans on the stack.
fn on_a_big_stack(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(test)
        .unwrap()
        .join()
        .unwrap();
}

/// The chunks of a world as they are asked for.
struct World {
    pipeline: ChunkPipeline,
    chunks: BTreeMap<(i32, i32), Chunk>,
}

impl World {
    fn new(seed: i64) -> Self {
        Self {
            pipeline: ChunkPipeline::new(for_dimension(seed, JavaDimension::Overworld)),
            chunks: BTreeMap::new(),
        }
    }

    fn chunk(&mut self, x: i32, z: i32) -> &Chunk {
        let (x, z) = (x >> 4, z >> 4);
        let pipeline = &self.pipeline;
        (self.chunks.entry((x, z)))
            .or_insert_with(|| pipeline.generate(ChunkPos::new(x, z)).unwrap())
    }

    fn block(&mut self, x: i32, y: i32, z: i32) -> u32 {
        let chunk = self.chunk(x, z);
        chunk.get_block((x & 15) as u8, y as i16, (z & 15) as u8)
    }
}

fn name(id: u32) -> &'static str {
    let block = BlockRegistry::vanilla().get_by_runtime_id(id).unwrap();
    block.string_id.trim_start_matches("minecraft:")
}

/// The portals of three strongholds: every frame with its direction and its eye, and
/// every brick of the room, cracked, mossy, infested or plain.
#[test]
fn the_portal_rooms_are_those_of_bds() {
    on_a_big_stack(|| {
        let text = include_str!("fixtures/bds_1_26_51_strongholds.json");
        let fixture: Fixture = serde_json::from_str(text).unwrap();
        for stronghold in fixture.strongholds {
            let seed = stronghold.seed;
            let mut world = World::new(seed);
            let mut eyes = 0;
            for (x, y, z, direction, eye) in &stronghold.frames {
                let id = world.block(*x, *y, *z);
                assert_eq!(name(id), "end_portal_frame", "seed {seed}: {x} {y} {z}");
                let block = BlockRegistry::vanilla().get_by_runtime_id(id).unwrap();
                let facing = match block.state_value(id, "minecraft:cardinal_direction") {
                    Some(StateValue::Str(facing)) => facing.to_string(),
                    other => panic!("a frame faces {other:?}"),
                };
                assert_eq!(facing, *direction, "seed {seed}: {x} {y} {z}");
                let has_eye = match block.state_value(id, "end_portal_eye_bit") {
                    Some(StateValue::Byte(eye)) => i32::from(eye),
                    other => panic!("a frame's eye is {other:?}"),
                };
                assert_eq!(has_eye, *eye, "seed {seed}: the eye of {x} {y} {z}");
                eyes += eye;
            }
            assert_eq!(stronghold.frames.len(), 12);
            let [x0, y0, z0, _, _, z1] = stronghold.portal_room;
            let (mut alike, mut other) = (0, Vec::new());
            for (row, bricks) in (0..).zip(&stronghold.bricks) {
                let deep = z1 - z0 + 1;
                let (y, z) = (y0 + row / deep, z0 + row % deep);
                for (x, brick) in (x0..).zip(bricks.chars()) {
                    let wanted = match brick {
                        '.' => "stone_bricks",
                        'c' => "cracked_stone_bricks",
                        'm' => "mossy_stone_bricks",
                        'i' => "infested_stone_bricks",
                        _ => continue,
                    };
                    let ours = name(world.block(x, y, z));
                    if ours == wanted {
                        alike += 1;
                    } else {
                        other.push(((x, y, z), wanted, ours));
                    }
                }
            }
            println!("seed {seed}: {eyes} eyes, {alike} bricks alike, others {other:?}");
            assert!(alike > 500 && other.is_empty(), "seed {seed}: {other:?}");
        }
    });
}

/// The chests of the same strongholds stand where BDS has them, with its loot.
#[test]
fn the_chests_of_strongholds_are_those_of_bds() {
    on_a_big_stack(|| {
        let text = include_str!("fixtures/bds_1_26_51_strongholds.json");
        let fixture: Fixture = serde_json::from_str(text).unwrap();
        let (mut chests, mut seeds, mut wrong) = (0, 0, Vec::new());
        for stronghold in fixture.strongholds {
            let mut world = World::new(stronghold.seed);
            for (x, y, z, table, loot_seed) in &stronghold.chests {
                chests += 1;
                let chunk = world.chunk(*x, *z);
                let entity =
                    (chunk.block_entities().iter()).find(|one| one.position() == [*x, *y, *z]);
                let Some(entity) = entity else {
                    wrong.push((stronghold.seed, *x, *y, *z, "no chest".to_owned()));
                    continue;
                };
                let bytes = entity.network_nbt().0.as_ref().to_vec();
                let nbt = read_compound("chest", &bytes, Encoding::NetworkLittleEndian).unwrap();
                let ours = nbt
                    .get("LootTable")
                    .and_then(Tag::as_str)
                    .unwrap_or_default();
                if !ours.contains(table.as_str()) {
                    wrong.push((stronghold.seed, *x, *y, *z, ours.to_owned()));
                }
                let ours = nbt.get("LootTableSeed").and_then(Tag::as_i64);
                seeds += usize::from(ours == Some(*loot_seed));
            }
        }
        println!("{seeds} of {chests} loot seeds are BDS's");
        assert_eq!((chests, seeds), (28, 28));
        assert!(wrong.is_empty(), "{wrong:?}");
    });
}

/// `bds_1_26_51_outposts.json`.
#[derive(Deserialize)]
struct Outposts {
    outposts: Vec<Outpost>,
}

#[derive(Deserialize)]
struct Outpost {
    seed: i64,
    chunk: [i32; 2],
    /// Quarter turns of the tower.
    turns: usize,
    /// Its lowest layer.
    y: i32,
    /// Of the chest in it.
    loot_seed: i64,
}

/// Outposts stand in our chunks where BDS has them, most of them at its height: the
/// tower is 21 blocks high and its roof of dark oak. In it are a chest with BDS's loot,
/// seven pillagers and a captain.
#[test]
fn outposts_stand_where_bds_has_them() {
    on_a_big_stack(|| {
        let text = include_str!("fixtures/bds_1_26_51_outposts.json");
        let outposts: Outposts = serde_json::from_str(text).unwrap();
        let (mut standing, mut off, mut seeds) = (0, Vec::new(), 0);
        let some = outposts.outposts.iter().step_by(6);
        for outpost in some.clone() {
            let mut world = World::new(outpost.seed);
            let [x, z] = outpost.chunk.map(|chunk| chunk * 16);
            let (east, south) = [(1, 1), (-1, 1), (-1, -1), (1, -1)][outpost.turns];
            let (x, z) = (x + 7 * east, z + 7 * south);
            // The roof reaches over the middle of the tower.
            let roof = (outpost.y - 40..outpost.y + 60)
                .rev()
                .find(|&y| name(world.block(x, y, z)).starts_with("dark_oak"));
            if let Some(roof) = roof {
                standing += 1;
                off.push(roof - (outpost.y + 20));
            }
            // It may reach into the chunks around its corner.
            let mut people = BTreeMap::new();
            for (x, z) in [(x, z), (x - 14 * east, z), (x, z - 14 * south)] {
                world.chunk(x, z);
            }
            for chunk in world.chunks.values_mut() {
                for one in chunk.take_inhabitants() {
                    *people.entry((one.identifier, one.event)).or_insert(0) += 1;
                }
                for entity in chunk.block_entities() {
                    let bytes = entity.network_nbt().0.as_ref().to_vec();
                    let nbt = read_compound("block", &bytes, Encoding::NetworkLittleEndian);
                    let nbt = nbt.unwrap();
                    let table = nbt.get("LootTable").and_then(Tag::as_str);
                    let seed = nbt.get("LootTableSeed").and_then(Tag::as_i64);
                    seeds += usize::from(
                        table.is_some_and(|table| table.contains("pillager_outpost"))
                            && seed == Some(outpost.loot_seed),
                    );
                }
            }
            let pillagers = |event| people.get(&("minecraft:pillager", event)).copied();
            let captain = Some("minecraft:spawn_as_illager_captain");
            assert_eq!(
                (pillagers(None), pillagers(captain)),
                (Some(7), Some(1)),
                "{:?}: {people:?}",
                outpost.chunk
            );
        }
        println!(
            "{standing} of {} towers, heights off by {off:?}, {seeds} chests with BDS's loot",
            some.len()
        );
        assert_eq!((standing, seeds), (some.len(), some.len()));
        let near = off.iter().filter(|off| (-2..=2).contains(*off)).count();
        assert!(near * 2 > off.len(), "{off:?}");
    });
}
