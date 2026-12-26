//! Worlds of before through a running server and back: a chunk as a BDS from before 1.16.100
//! saved it, beside one of this server from when it had keys of its own for actors.

use std::collections::BTreeMap;

use bleveldb::{ReadOptions, WriteBatch};

use super::restarts::{open, stop};
use super::*;
use crate::entity::mob::persistence::MobUniqueId;
use crate::storage::keys;
use crate::world::ChunkPos;
use crate::world::block_entity::BlockEntity;
use crate::world::chunk::DATA3D_HEIGHTMAP_LEN;
use crate::world::ecs::ChunkData;

const OF_BDS: ChunkPos = ChunkPos { x: 0, z: 0 };
const OF_OURS: ChunkPos = ChunkPos { x: 1, z: 0 };

type Records = Vec<(Vec<u8>, Vec<u8>)>;

/// The actors stored in the world: the keys behind the prefix, and the records.
fn actor_records(provider: &LevelDBWorldProvider) -> Records {
    let read = |db: &bleveldb::DB| {
        let options = ReadOptions::new();
        let mut iter = db.iter(&options);
        let mut found = Vec::new();
        iter.seek(keys::KEY_ENTITY_DATA);
        while let (Some(key), Some(value)) = (iter.key(), iter.value()) {
            let Some(id) = key.strip_prefix(keys::KEY_ENTITY_DATA) else {
                break;
            };
            found.push((id.to_vec(), value));
            iter.next_native();
        }
        Ok(found)
    };
    provider.database().read(read).unwrap()
}

/// Turns what the server saved into what older ones did: the one chunk has the version
/// and its biomes under the old keys and its actors in one record, the actors of the
/// other are under our former keys. The IDs of all of them.
fn make_old(directory: &Path) -> Vec<i64> {
    let provider = when_released(|| LevelDBWorldProvider::open(directory.join("db")));
    let db = provider.database();
    let records: BTreeMap<Vec<u8>, Vec<u8>> = actor_records(&provider).into_iter().collect();
    let mut ids = Vec::new();
    let mut batch = WriteBatch::new();
    for pos in [OF_BDS, OF_OURS] {
        let list = db.get(&keys::entity_ids_key(pos, 0)).unwrap();
        let list = list.expect("cows in both chunks");
        let (mut together, mut former) = (Vec::new(), Vec::new());
        for key in list.chunks_exact(8) {
            let id = keys::actor_of_key(key.try_into().unwrap());
            ids.push(id);
            let record = &records[key];
            together.extend_from_slice(record);
            let key_then = keys::former_actor_key(id);
            former.extend(key_then);
            batch.delete(&keys::entity_data_key(key.try_into().unwrap()));
            if pos == OF_OURS {
                batch.put(&keys::entity_data_key(key_then), record);
            }
        }
        if pos == OF_OURS {
            batch.put(&keys::entity_ids_key(pos, 0), &former);
            continue;
        }
        let key = |key| keys::chunk_key(pos, 0, &[key]);
        batch.delete(&keys::entity_ids_key(pos, 0));
        batch.put(&key(keys::KEY_OLD_ACTORS), &together);
        batch.delete(&keys::version_key(pos, 0));
        batch.put(&key(keys::KEY_OLD_VERSION), &[19]);
        batch.delete(&keys::biome_key(pos, 0));
        let mut flat = vec![0; DATA3D_HEIGHTMAP_LEN];
        flat.extend([4; 256]);
        batch.put(&key(keys::KEY_2D_DATA), &flat);
    }
    db.write(&batch).unwrap();
    ids.sort_unstable();
    ids
}

/// Everything but air in both chunks, by place and layer.
fn blocks_of(live: &mut Live) -> BTreeMap<(i32, i16, u8, u8), u32> {
    let mut found = BTreeMap::new();
    for pos in [OF_BDS, OF_OURS] {
        let chunk = live.load_chunk(pos.x, pos.z);
        let chunk = &live.world().get::<ChunkData>(chunk).unwrap().inner;
        let columns = (0..16u8).flat_map(|x| (0..16u8).map(move |z| (x, z)));
        for (x, z) in columns {
            for (y, layer) in (0..40i16).flat_map(|y| [(y, 0), (y, 1)]) {
                let state = chunk.get_block_layer(x, y, z, layer);
                if state != *crate::world::chunk::blocks::AIR {
                    found.insert((pos.x * 16 + i32::from(x), y, z, layer), state);
                }
            }
        }
    }
    found
}

fn actors_of_blocks(live: &mut Live) -> Vec<String> {
    let mut found = Vec::new();
    for pos in [OF_BDS, OF_OURS] {
        let chunk = live.load_chunk(pos.x, pos.z);
        let chunk = &live.world().get::<ChunkData>(chunk).unwrap().inner;
        let text = |actor: &BlockEntity| {
            let fields = actor.bedrock_compound().unwrap().unwrap();
            let mut out = Vec::new();
            crate::item::nbt::write_sorted(&mut out, &fields).unwrap();
            format!("{:?} {out:?}", actor.position())
        };
        found.extend(chunk.block_entities().iter().map(text));
    }
    found.sort();
    found
}

/// The cows of the world, each by its ID; one that is there twice is twice in the list.
fn cows(live: &mut Live) -> Vec<i64> {
    let world = live.world();
    let mut cows = world.query::<&MobUniqueId>();
    let mut cows: Vec<i64> = cows.iter(world).map(|id| id.0).collect();
    cows.sort_unstable();
    cows
}

#[test]
fn worlds_of_before_come_back_whole() {
    on_big_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        let mut live = open(directory.path()).await;
        live.run("fill 0 19 0 31 19 15 stone");
        for x in [0, 16] {
            live.run(&format!("setblock {} 20 3 chest", x + 3));
            live.run(&format!(
                "replaceitem block {} 20 3 slot.container 4 diamond 5",
                x + 3
            ));
            live.run(&format!("setblock {} 20 9 oak_fence", x + 3));
            live.run(&format!("setblock {} 20 9 oak_fence", x + 4));
            live.run(&format!("setblock {} 20 12 glass_pane", x + 12));
            for z in [5, 8] {
                live.run(&format!("summon cow {} 20 {z}", x + 8));
            }
        }
        live.tick().await;
        let (blocks, actors) = (blocks_of(&mut live), actors_of_blocks(&mut live));
        assert_eq!((live.mobs().len(), actors.len()), (4, 2));
        // The cows get their IDs with their first save.
        stop(live).await;
        let ids = make_old(directory.path());
        assert_eq!(ids.len(), 4);

        // The first start reads the old forms, the second what the first one saved.
        for start in 1..=2 {
            let mut live = open(directory.path()).await;
            assert_eq!(blocks_of(&mut live), blocks, "start {start}");
            assert_eq!(actors_of_blocks(&mut live), actors, "start {start}");
            for _ in 0..3 {
                live.tick().await;
            }
            assert_eq!(cows(&mut live), ids, "start {start}");
            for pos in [OF_BDS, OF_OURS] {
                let chunk = live.load_chunk(pos.x, pos.z);
                live.touch(chunk);
            }
            stop(live).await;

            let provider =
                when_released(|| LevelDBWorldProvider::open(directory.path().join("db")));
            let stored = actor_records(&provider).into_iter();
            let mut stored: Vec<i64> = stored
                .map(|(key, _)| keys::actor_of_key(key.try_into().unwrap()))
                .collect();
            stored.sort_unstable();
            assert_eq!(
                stored, ids,
                "start {start}: one record each, under BDS's keys"
            );
            for old in [
                keys::KEY_OLD_VERSION,
                keys::KEY_OLD_ACTORS,
                keys::KEY_2D_DATA,
            ] {
                let key = keys::chunk_key(OF_BDS, 0, &[old]);
                assert_eq!(provider.database().get(&key).unwrap(), None, "{old:#x}");
            }
        }
    });
}
