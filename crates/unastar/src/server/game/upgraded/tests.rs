//! Chunks of older games through a running server: what they become, and that a world loses
//! nothing by it.

use std::collections::BTreeMap;

use serde_json::Value;
use zuri_nbt::{NBTTag, tag};

use super::*;
use crate::block_entity::{item_from_nbt, item_to_nbt};
use crate::command::{CommandSource, execute};
use crate::entity::mob::persistence::{snapshot_chunks, unload_mob};
use crate::item::enchant::durability_damage;
use crate::item::nbt::{DiskNbt, write_sorted};
use crate::registry::block::StateValue;
use crate::server::game::test_support::tick_until_loaded;
use crate::server::game::{GameServer, ServerConfig};
use crate::storage::{ChunkColumn, LevelDBWorldProvider, StoredActor, WorldProvider};
use crate::world::block_entity::BlockEntity;
use crate::world::chunk::blocks::{AIR, STONE, WATER};
use crate::world::ecs::{ChunkManagerWorldExt, ChunkStateFlags, PendingActorRestore};
use crate::world::{Chunk, ChunkPos};

mod our_world;

const FENCE: u8 = 85;

fn recorded() -> Value {
    serde_json::from_str(include_str!("../testdata/bds-old-chunks.json")).unwrap()
}

fn hex(text: &Value) -> Vec<u8> {
    let digit = |digit: u8| (digit as char).to_digit(16).unwrap() as u8;
    let pairs = text.as_str().unwrap().as_bytes().chunks(2);
    pairs
        .map(|pair| digit(pair[0]) << 4 | digit(pair[1]))
        .collect()
}

fn run(server: &mut GameServer, line: &str) {
    let answer = execute(server.ecs.world_mut(), CommandSource::server(), line);
    assert!(answer.is_success(), "{line}: {answer:?}");
}

/// A server that keeps the chunks from `first` to `last` along `x` at chunk z `z`.
fn server(first: i32, last: i32, z: i32) -> GameServer {
    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    });
    run(&mut server, "gamerule randomtickspeed 0");
    run(&mut server, "gamerule domobspawning false");
    keep(&mut server, first, last, z);
    server
}

fn keep(server: &mut GameServer, first: i32, last: i32, z: i32) {
    let (x0, x1, z) = (first * 16, last * 16 + 15, z * 16);
    run(server, &format!("tickingarea add {x0} 0 {z} {x1} 0 {z}"));
    let columns: Vec<IVec3> = (first..=last).map(|x| IVec3::new(x * 16, 0, z)).collect();
    tick_until_loaded(server, &columns, GameServer::tick);
    server.tick();
}

fn chunk_at(server: &GameServer, x: i32, z: i32) -> Entity {
    let chunks = server.ecs.world().resource::<ChunkManager>();
    chunks.get_by_coords(x, z).expect("a loaded chunk")
}

/// `chunk` is there as if it had just been loaded: the component is new.
fn put(server: &mut GameServer, chunk: Chunk) {
    let here = chunk_at(server, chunk.x, chunk.z);
    let mut here = server.ecs.world_mut().entity_mut(here);
    here.remove::<ChunkData>();
    here.insert(ChunkData::new(chunk));
}

/// A state as the recording writes one: `name|state=<b, i or s><value>,...`.
fn describe(state: u32) -> String {
    let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
    let states = entry.data.properties.iter().map(|property| {
        let value = match entry.state_value(state, property.name).unwrap() {
            StateValue::Byte(value) => format!("b{value}"),
            StateValue::Int(value) => format!("i{value}"),
            StateValue::Str(value) => format!("s{value}"),
        };
        format!("{}={value}", property.name)
    });
    let mut states: Vec<String> = states.collect();
    states.sort();
    format!("{}|{}", entry.string_id, states.join(","))
}

fn block(server: &GameServer, x: i32, y: i32, z: i32) -> String {
    describe(block_at(server.ecs.world(), (x, y, z)).expect("a loaded block"))
}

/// The chunk `index` of the two with the names of 1.18.30, at `x`, `z`.
fn chunk_of_1_18_30(recorded: &Value, index: usize, x: i32, z: i32) -> Chunk {
    let records = &recorded["chunks"][index];
    let mut chunk = Chunk::new(x, z);
    chunk.decode_subchunk(0, &hex(&records["0x2f/0"])).unwrap();
    if let Some(actors) = records.get("0x31/None") {
        let actors = hex(actors);
        let mut actors = actors.as_slice();
        while !actors.is_empty() {
            let mut actor = BlockEntity::read_disk_nbt(&mut actors).unwrap();
            // Where it is recorded it belongs to another chunk.
            let mut fields = actor.bedrock_compound().unwrap().unwrap();
            let [ax, _, az] = actor.position();
            for (name, at) in [("x", x * 16 + (ax & 15)), ("z", z * 16 + (az & 15))] {
                fields.0.insert(name.into(), NBTTag::Int(tag::Int(at)));
            }
            actor = BlockEntity::from_bedrock_compound(fields).unwrap();
            assert!(chunk.set_block_entity(actor));
        }
    }
    chunk.name_old_skulls();
    chunk
}

fn chunk_of(section: &Value, x: i32, z: i32) -> Chunk {
    let mut chunk = Chunk::new(x, z);
    chunk.decode_subchunk(0, &hex(section)).unwrap();
    chunk
}

/// Two chunks with the names of 1.18.30, without arms and corners: BDS made the same of
/// them.
#[test]
fn old_chunks_become_what_bds_makes_of_them() {
    let recorded = recorded();
    let at = |i: usize| recorded["at"][i].as_i64().unwrap() as i32;
    let (first, z) = (at(0), at(1));
    let mut server = server(first, first + 1, z);
    for index in [0, 1] {
        let chunk = chunk_of_1_18_30(&recorded, index, first + index as i32, z);
        put(&mut server, chunk);
    }
    server.tick();
    let mut compared = 0;
    for (spot, saved) in recorded["saved"].as_object().unwrap() {
        let spot: Vec<i32> = spot.split(',').map(|n| n.parse().unwrap()).collect();
        // The ground lies below the section that is recorded.
        if spot[1] >= 0 {
            let ours = block(&server, first * 16 + spot[0], spot[1], z * 16 + spot[2]);
            assert_eq!(ours, saved.as_str().unwrap(), "{spot:?}");
            compared += 1;
        }
    }
    assert_eq!(compared, 35);
    // The head keeps its actor.
    let head = IVec3::new(first * 16 + 8, 4, z * 16 + 12);
    assert!(crate::server::game::block_actors::read(server.ecs.world(), head).is_some());
}

/// The blocks saved by number and by data value, some of which no block ever had, and the
/// wall among them, which did not say what it meets then.
#[test]
fn numbers_and_data_values_become_what_bds_makes_of_them() {
    let recorded = recorded();
    let mut server = server(20, 21, 0);
    for (x, kind) in [(20, "numbers"), (21, "vals")] {
        put(&mut server, chunk_of(&recorded[kind]["section"], x, 0));
        server.tick();
        let saved = recorded[kind]["saved"].as_array().unwrap();
        assert!(saved.len() >= 13);
        for (at, saved) in (x * 16..).zip(saved) {
            assert_eq!(block(&server, at, 4, 1), saved.as_str().unwrap(), "{kind}");
        }
    }
}

/// A chest full of items as older games saved them: BDS read the same out of it.
#[test]
fn old_items_become_what_bds_makes_of_them() {
    let recorded = recorded();
    let server = server(20, 20, 0);
    let world = server.ecs.world();
    let items = &world
        .resource::<crate::server::game::types::ItemRegistryResource>()
        .0;
    let chunk = chunk_of_1_18_30(&recorded, 0, 20, 0);
    let mut actors = chunk.block_entities().iter();
    let chest = actors.find_map(|actor| {
        let fields = actor.bedrock_compound()?.ok()?;
        fields.0.get("Items").cloned()
    });
    let Some(NBTTag::List(list)) = chest else {
        panic!("a chest");
    };
    let mut read = BTreeMap::new();
    for entry in &list.0 {
        let NBTTag::Compound(entry) = entry else {
            panic!("an item");
        };
        let Some(NBTTag::Byte(slot)) = entry.0.get("Slot") else {
            panic!("a slot");
        };
        let item = item_from_nbt(entry, items, BlockRegistry::vanilla()).unwrap();
        assert_eq!(item.count, 3);
        read.insert(i64::from(slot.0), item);
    }
    for theirs in recorded["items"].as_array().unwrap() {
        let slot = theirs["slot"].as_i64().unwrap();
        let ours = read.remove(&slot).unwrap();
        assert_eq!(ours.item_id(), theirs["name"], "{slot}");
        assert_eq!(i64::from(ours.damage), theirs["data"], "{slot}");
        let wear = theirs["tag"]["Damage"].as_i64().unwrap_or(0);
        assert_eq!(i64::from(durability_damage(&ours)), wear, "{slot}");
        // Saved again it has the block BDS saved it with.
        let block = match item_to_nbt(&ours).0.remove("Block") {
            Some(NBTTag::Compound(block)) => match &block.0["name"] {
                NBTTag::String(name) => Some(name.0.clone()),
                _ => None,
            },
            _ => None,
        };
        assert_eq!(block.as_deref(), theirs["block"].as_str(), "{slot}");
    }
    // BDS lost the two with a name nobody knows.
    let kept: Vec<&str> = read.values().map(|item| item.item_id()).collect();
    assert_eq!(kept, ["minecraft:sea_lantern", "minecraft:never_was"]);
}

/// A chunk from before 1.2.13 with a row of fences along `x`, from the block `from` on, at
/// y 20.
fn fences(x: i32, from: usize) -> Chunk {
    let mut section = vec![0u8; 1 + 4096 + 2048];
    for column in from..16 {
        section[1 + (column << 8 | 8 << 4 | 4)] = FENCE;
    }
    let mut chunk = Chunk::new(x, 0);
    chunk.decode_subchunk(1, &section).unwrap();
    chunk
}

fn arms(server: &GameServer, x: i32) -> [bool; 2] {
    let fence = block(server, x, 20, 8);
    assert!(fence.starts_with("minecraft:oak_fence|"), "{x}: {fence}");
    ["west", "east"].map(|side| fence.contains(&format!("minecraft:connection_{side}=b1")))
}

/// The chunk at `x`, 0 saved now and loaded again.
async fn saved_and_loaded(server: &mut GameServer, x: i32, z: i32) -> ChunkColumn {
    let entity = chunk_at(server, x, z);
    let world = server.ecs.world_mut();
    let mut flags = world.get_mut::<ChunkStateFlags>(entity).unwrap();
    flags.mark_dirty();
    let snapshot = snapshot_chunks(world, &[entity], false).remove(0);
    let column = snapshot.column.expect("a changed chunk is saved");
    let directory = tempfile::tempdir().unwrap();
    let provider = LevelDBWorldProvider::open(directory.path()).unwrap();
    let pos = ChunkPos::new(x, z);
    provider.save_column(pos, 0, &column).await.unwrap();
    provider.load_column(pos, 0).await.unwrap().unwrap()
}

/// The fences of an old chunk meet, those at its border when the next chunk comes, also when
/// the chunk was saved and loaded in between.
#[tokio::test]
async fn old_fences_meet_when_their_chunk_loads() {
    for reloaded in [false, true] {
        let mut server = server(20, 20, 0);
        put(&mut server, fences(20, 13));
        server.tick();
        assert_eq!(arms(&server, 333), [false, true]);
        assert_eq!(arms(&server, 334), [true, true]);
        assert_eq!(
            arms(&server, 335),
            [false, false],
            "its neighbour is missing"
        );
        if reloaded {
            let column = saved_and_loaded(&mut server, 20, 0).await;
            assert!(column.chunk.unshaped().any(), "it is noted");
            put(&mut server, column.chunk);
            server.tick();
            assert_eq!(arms(&server, 334), [true, true]);
            assert_eq!(arms(&server, 335), [false, false]);
        }
        // It arrives with its fences: no tick sees it empty.
        let world = server.ecs.world_mut();
        world.get_or_create_chunk(21, 0).unwrap();
        put(&mut server, fences(21, 0));
        server.tick();
        assert_eq!(arms(&server, 335), [true, true]);
        assert_eq!(arms(&server, 336), [true, true]);
        // Nothing is left to say about the first one.
        let column = saved_and_loaded(&mut server, 20, 0).await;
        assert!(!column.chunk.unshaped().any());
    }
}

/// Blocks of today in water, saved by a game that did not say how they meet: a fence, a
/// stair, a pane, and a head that is a zombie's by its actor.
fn chunk_in_water(x: i32, z: i32) -> Chunk {
    let mut chunk = Chunk::new(x, z);
    let blocks = BlockRegistry::vanilla();
    for (at, name) in [
        (3, "minecraft:oak_fence"),
        (4, "minecraft:oak_fence"),
        (6, "minecraft:oak_stairs"),
        (8, "minecraft:glass_pane"),
        (9, "minecraft:glass_pane"),
        (12, "minecraft:skeleton_skull"),
    ] {
        let state = blocks.default_state_id_by_name(name).unwrap();
        chunk.set_block_layers(at, 4, 5, state, Some(*WATER));
    }
    let skull = tag::Compound::builder()
        .with_string("id", "Skull")
        .with_int("x", x * 16 + 12)
        .with_int("y", 4)
        .with_int("z", z * 16 + 5)
        .with_byte("SkullType", 2u8)
        .build();
    assert!(chunk.set_block_entity(BlockEntity::from_bedrock_compound(skull).unwrap()));
    chunk.read_unshaped_mark(1);
    chunk
}

/// A block of a newer game in both layers.
fn chunk_with_unknown(x: i32, z: i32) -> Chunk {
    let mut chunk = Chunk::new(x, z);
    let unknown = |name: &str| {
        let version = unastar_data::block_upgrade::CURRENT_VERSION + 9;
        let blocks = BlockRegistry::vanilla();
        blocks.saved_state(name, &[], Some(version)).unwrap()
    };
    let (above, below) = (unknown("minecraft:zzone"), unknown("minecraft:zzter"));
    chunk.set_block_layers(3, 4, 5, above, Some(below));
    chunk
}

/// Blocks with a data value that the game never had, of an add-on from before 1.13.
fn chunk_with_old_add_on(x: i32, z: i32) -> Chunk {
    let mut chunk = Chunk::new(x, z);
    let blocks = BlockRegistry::vanilla();
    for (at, name) in [(3, "minecraft:never_was"), (4, "gone:lamp")] {
        let (state, _) = blocks.saved_block_with_data(name, 3, None).unwrap();
        chunk.set_block_layers(at, 4, 5, state, None);
    }
    chunk
}

/// The section BDS 1.26.51 saved with blocks in water, both layers of it.
fn chunk_waterlogged(x: i32, z: i32) -> Chunk {
    let recorded: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/bds_1_26_51_subchunks.json"
    )))
    .unwrap();
    let mut records = recorded["records"].as_array().unwrap().iter();
    let record = records.find(|record| record["id"] == "waterlogged");
    chunk_of(&record.unwrap()["value"], x, z)
}

/// `section` of version 8 with one layer, as version 1 has it: without the count.
fn as_version_1(section: &Value) -> Value {
    let section = section.as_str().unwrap();
    let rest = section.strip_prefix("0801").unwrap();
    Value::String(format!("01{rest}"))
}

/// What of a block a world may not lose: all but how it meets its neighbours, which older
/// games did not say.
fn essence(state: u32) -> String {
    let saved = unastar_data::added::of(state).and_then(|added| added.saved.as_ref());
    if let Some(saved) = saved {
        return format!("{saved:?}");
    }
    let text = describe(state);
    let (name, states) = text.split_once('|').unwrap();
    let kept: Vec<&str> = states
        .split(',')
        .filter(|state| !Unshaped::of(state.split('=').next().unwrap()).any())
        .collect();
    format!("{name}|{}", kept.join(","))
}

fn actors_of(chunk: &Chunk) -> Vec<Vec<u8>> {
    let actors = chunk.block_entities().iter();
    let mut actors: Vec<Vec<u8>> = actors
        .map(|actor| {
            let fields = actor.bedrock_compound().unwrap().unwrap();
            let mut out = Vec::new();
            write_sorted(&mut out, &fields).unwrap();
            out
        })
        .collect();
    actors.sort();
    actors
}

/// Chunks of nine kinds (0156 names those that are missing), loaded into a running server,
/// edited elsewhere, saved and loaded again, have every block in both layers and every block
/// actor that was read.
#[tokio::test]
async fn every_kind_of_saved_chunk_is_saved_as_it_was_read() {
    let recorded = recorded();
    let kinds: Vec<(&str, Chunk)> = vec![
        ("numbers", chunk_of(&recorded["numbers"]["section"], 20, 0)),
        ("data values", chunk_of(&recorded["vals"]["section"], 21, 0)),
        ("1.18.30", chunk_of_1_18_30(&recorded, 0, 22, 0)),
        (
            "1.18.30, its neighbour",
            chunk_of_1_18_30(&recorded, 1, 23, 0),
        ),
        ("in water", chunk_in_water(24, 0)),
        ("of a newer game", chunk_with_unknown(25, 0)),
        ("of an old add-on", chunk_with_old_add_on(26, 0)),
        (
            "version 1",
            chunk_of(&as_version_1(&recorded["vals"]["section"]), 27, 0),
        ),
        ("waterlogged", chunk_waterlogged(28, 0)),
    ];
    let mut server = server(20, 28, 0);
    for (_, chunk) in &kinds {
        put(&mut server, chunk.clone());
    }
    for _ in 0..3 {
        server.tick();
    }
    for (kind, read) in &kinds {
        let world = server.ecs.world_mut();
        // The edit.
        let edited = (15, 40, 15);
        let pos = IVec3::new(read.x * 16 + 15, 40, read.z * 16 + 15);
        crate::server::game::blocks::set_block(world, pos, *STONE, false);
        let saved = saved_and_loaded(&mut server, read.x, read.z).await.chunk;
        let mut blocks = 0;
        for y in -16..48 {
            for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
                if (x, y, z) == edited {
                    assert_eq!(saved.get_block(x, y, z), *STONE);
                    continue;
                }
                for layer in [0, 1] {
                    let at = |chunk: &Chunk| essence(chunk.get_block_layer(x, y, z, layer));
                    let mut before = at(read);
                    if *kind == "in water" && before.starts_with("minecraft:skeleton_skull") {
                        before = before.replace("skeleton_skull", "zombie_head");
                    }
                    assert_eq!(at(&saved), before, "{kind}: {x} {y} {z}, layer {layer}");
                    blocks += u32::from(read.get_block_layer(x, y, z, layer) != *AIR);
                }
            }
        }
        assert!(blocks > 0, "{kind}");
        if *kind == "waterlogged" {
            let mut columns = (0..16).flat_map(|x| (0..16).map(move |z| (x, z)));
            let wet = |(x, z)| (0..16).any(|y| read.get_block_layer(x, y, z, 1) == *WATER);
            assert!(columns.any(wet), "{kind}");
        }
        assert_eq!(actors_of(&saved), actors_of(read), "{kind}");
    }
}

/// Every `Name` of an item in `tag`, with its count and what it wears.
fn items_in(tag: &NBTTag, out: &mut Vec<(String, u8)>) {
    match tag {
        NBTTag::Compound(fields) => {
            if let (Some(NBTTag::String(name)), Some(NBTTag::Byte(count))) =
                (fields.0.get("Name"), fields.0.get("Count"))
                && count.0 > 0
            {
                out.push((name.0.clone(), count.0));
            }
            fields.0.values().for_each(|field| items_in(field, out));
        }
        NBTTag::List(list) => list.0.iter().for_each(|entry| items_in(entry, out)),
        _ => {}
    }
}

/// What a chest minecart carries and a zombie holds, saved when an item was a number: it is
/// there when the chunk loads, and saved with it.
#[test]
fn what_old_actors_carry_is_not_lost() {
    let mut server = server(20, 20, 0);
    let floor = "fill 320 3 0 335 3 15 stone";
    run(&mut server, floor);
    run(&mut server, "summon chest_minecart 325 4 5");
    run(&mut server, "summon zombie 330 4 10");
    server.tick();
    let chunk = chunk_at(&server, 20, 0);
    let actors = |server: &mut GameServer| {
        let snapshot = snapshot_chunks(server.ecs.world_mut(), &[chunk], false).remove(0);
        let actors = snapshot.column.expect("it has actors").actors;
        (snapshot.mobs, actors)
    };
    let (mobs, records) = actors(&mut server);
    let item = |id: i16, count: u8, data: i16, slot: Option<u8>| {
        let mut fields = tag::Compound::builder()
            .with("id", NBTTag::Short(tag::Short(id)))
            .with_byte("Count", count)
            .with("Damage", NBTTag::Short(tag::Short(data)))
            .build();
        if let Some(slot) = slot {
            fields
                .0
                .insert("Slot".into(), NBTTag::Byte(tag::Byte(slot)));
        }
        NBTTag::Compound(fields)
    };
    let list = |items: Vec<NBTTag>| NBTTag::List(tag::List(items));
    let mut changed = 0;
    let old: Vec<StoredActor> = records
        .into_iter()
        .map(|record| {
            let NBTTag::Compound(mut fields) =
                NBTTag::read(&mut record.nbt.as_slice(), DiskNbt).unwrap()
            else {
                panic!("an actor");
            };
            if fields.0.contains_key("ChestItems") {
                let items = vec![item(264, 5, 0, Some(0)), item(5, 2, 2, Some(3))];
                fields.0.insert("ChestItems".into(), list(items));
                changed += 1;
            } else if fields.0.contains_key("Mainhand") {
                let held = list(vec![item(267, 1, 9, None)]);
                fields.0.insert("Mainhand".into(), held);
                changed += 1;
            }
            let mut nbt = Vec::new();
            NBTTag::Compound(fields).write(&mut nbt, DiskNbt).unwrap();
            StoredActor { nbt, ..record }
        })
        .collect();
    assert_eq!(changed, 2);
    let world = server.ecs.world_mut();
    for mob in mobs {
        unload_mob(world, mob);
    }
    world.entity_mut(chunk).insert(PendingActorRestore(old));
    for _ in 0..3 {
        server.tick();
    }
    let (_, records) = actors(&mut server);
    let mut found = Vec::new();
    for record in &records {
        let record = NBTTag::read(&mut record.nbt.as_slice(), DiskNbt).unwrap();
        items_in(&record, &mut found);
    }
    // It may have come with something of its own.
    for (name, count) in [
        ("minecraft:birch_planks", 2),
        ("minecraft:diamond", 5),
        ("minecraft:iron_sword", 1),
    ] {
        assert!(
            found.contains(&(name.to_owned(), count)),
            "{name}: {found:?}"
        );
    }
}
