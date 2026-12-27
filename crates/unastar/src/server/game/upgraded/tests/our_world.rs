//! A world this server saved when it was 1.26.51, opened today.
//!
//! `testdata/unastar-1.26.51/` holds the chunk 0, 0 of one world, saved by the server built
//! before the data of 1.26.70 came in, once per storage. Its console set the blocks. The
//! game has given every block state another number since, and redstone dust, fire, chorus
//! plants, repeaters and scaffolding more states.

use super::*;
use crate::storage::StoredItemStack;
use crate::storage::blazedb::BlazeDBProvider;

/// What stands where, with the arms worked out.
const BLOCKS: [(i32, i32, i32, &str); 26] = [
    (0, 70, 0, "minecraft:stone|"),
    (2, 71, 2, "minecraft:redstone_block|"),
    (
        3,
        71,
        2,
        "minecraft:redstone_wire|redstone_east=sside,redstone_north=snone,redstone_signal=i15,redstone_south=snone,redstone_west=sside",
    ),
    (
        5,
        71,
        2,
        "minecraft:redstone_wire|redstone_east=snone,redstone_north=snone,redstone_signal=i13,redstone_south=sside,redstone_west=sside",
    ),
    (
        5,
        71,
        3,
        "minecraft:redstone_wire|redstone_east=snone,redstone_north=sside,redstone_signal=i12,redstone_south=sside,redstone_west=snone",
    ),
    (
        8,
        71,
        2,
        "minecraft:unpowered_repeater|locked=b0,minecraft:cardinal_direction=seast,repeater_delay=i2",
    ),
    (2, 70, 6, "minecraft:end_stone|"),
    (
        2,
        71,
        6,
        "minecraft:chorus_plant|minecraft:connection_down=b1,minecraft:connection_east=b0,minecraft:connection_north=b0,minecraft:connection_south=b0,minecraft:connection_up=b1,minecraft:connection_west=b0",
    ),
    (
        2,
        72,
        6,
        "minecraft:chorus_plant|minecraft:connection_down=b1,minecraft:connection_east=b1,minecraft:connection_north=b0,minecraft:connection_south=b0,minecraft:connection_up=b0,minecraft:connection_west=b0",
    ),
    (
        3,
        72,
        6,
        "minecraft:chorus_plant|minecraft:connection_down=b0,minecraft:connection_east=b0,minecraft:connection_north=b0,minecraft:connection_south=b0,minecraft:connection_up=b0,minecraft:connection_west=b1",
    ),
    (6, 70, 6, "minecraft:netherrack|"),
    (
        6,
        71,
        6,
        "minecraft:fire|age=i0,minecraft:connection_east=b0,minecraft:connection_north=b0,minecraft:connection_south=b0,minecraft:connection_up=b0,minecraft:connection_west=b0",
    ),
    (
        8,
        71,
        6,
        "minecraft:scaffolding|bottom=b0,stability=i0,stability_check=b1",
    ),
    (
        10,
        71,
        6,
        "minecraft:cobblestone_wall|wall_connection_type_east=sshort,wall_connection_type_north=snone,wall_connection_type_south=snone,wall_connection_type_west=snone,wall_post_bit=b1",
    ),
    (
        12,
        71,
        6,
        "minecraft:oak_stairs|minecraft:corner=snone,upside_down_bit=b0,weirdo_direction=i2",
    ),
    (
        9,
        72,
        6,
        "minecraft:scaffolding|bottom=b1,stability=i1,stability_check=b1",
    ),
    (12, 71, 9, "minecraft:ice|"),
    (
        3,
        71,
        12,
        "minecraft:powered_repeater|locked=b0,minecraft:cardinal_direction=swest,repeater_delay=i0",
    ),
    (
        7,
        71,
        12,
        "minecraft:powered_repeater|locked=b0,minecraft:cardinal_direction=seast,repeater_delay=i0",
    ),
    // The one before it gives its power into the side of this one.
    (
        6,
        71,
        12,
        "minecraft:unpowered_repeater|locked=b1,minecraft:cardinal_direction=snorth,repeater_delay=i1",
    ),
    (
        13,
        73,
        12,
        "minecraft:fire|age=i0,minecraft:connection_east=b0,minecraft:connection_north=b0,minecraft:connection_south=b0,minecraft:connection_up=b1,minecraft:connection_west=b0",
    ),
    (
        10,
        71,
        14,
        "minecraft:oak_fence|minecraft:connection_east=b1,minecraft:connection_north=b0,minecraft:connection_south=b0,minecraft:connection_west=b0",
    ),
    (
        13,
        71,
        14,
        "minecraft:glass_pane|minecraft:connection_east=b1,minecraft:connection_north=b0,minecraft:connection_south=b0,minecraft:connection_west=b0",
    ),
    (
        14,
        71,
        14,
        "minecraft:glass_pane|minecraft:connection_east=b0,minecraft:connection_north=b0,minecraft:connection_south=b0,minecraft:connection_west=b1",
    ),
    (14, 71, 9, "minecraft:air|"),
    (14, 69, 9, "minecraft:air|"),
];

/// The files of `storage` in a folder of their own.
fn copied(storage: &str) -> std::path::PathBuf {
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/server/game/upgraded/testdata/unastar-1.26.51")
        .join(storage);
    let to = std::env::temp_dir().join(format!("unastar-old-world-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&to).unwrap();
    for file in std::fs::read_dir(from).unwrap() {
        let file = file.unwrap();
        std::fs::copy(file.path(), to.join(file.file_name())).unwrap();
    }
    to
}

async fn load(storage: &str) -> Chunk {
    let dir = copied(storage);
    let at = ChunkPos::new(0, 0);
    let column = if storage == "blaze" {
        let world = BlazeDBProvider::open(&dir, None).unwrap();
        world.load_column(at, 0).await
    } else {
        let world = LevelDBWorldProvider::open(&dir).unwrap();
        world.load_column(at, 0).await
    };
    let _ = std::fs::remove_dir_all(&dir);
    column.unwrap().expect("the chunk is saved").chunk
}

#[tokio::test]
async fn a_world_we_saved_as_1_26_51_is_the_same_today() {
    for storage in ["blaze", "level"] {
        let chunk = load(storage).await;
        let chest = chunk.block_entities().iter();
        let chest = chest
            .filter_map(|actor| actor.bedrock_compound()?.ok())
            .find(|actor| actor.0.contains_key("Items"))
            .expect("the chest's actor");
        let mut server = server(0, 0, 0);
        put(&mut server, chunk);
        // The circuit of the repeaters takes an update or two to find itself.
        for _ in 0..8 {
            server.tick();
        }
        for (x, y, z, expected) in BLOCKS {
            assert_eq!(block(&server, x, y, z), expected, "{storage}: {x} {y} {z}");
        }
        let items = &server
            .ecs
            .world()
            .resource::<crate::server::game::types::ItemRegistryResource>()
            .0;
        let Some(NBTTag::List(saved)) = chest.0.get("Items") else {
            panic!("a list of items")
        };
        let held: Vec<(String, u8)> = saved
            .0
            .iter()
            .map(|item| {
                let NBTTag::Compound(item) = item else {
                    panic!("an item")
                };
                let item = item_from_nbt(item, items, BlockRegistry::vanilla()).unwrap();
                (item.item_id().to_owned(), item.count)
            })
            .collect();
        let expected = [
            ("minecraft:stone", 5),
            ("minecraft:diamond_sword", 1),
            ("minecraft:scaffolding", 7),
            ("minecraft:redstone", 9),
        ];
        let expected = expected.map(|(name, count)| (name.to_owned(), count));
        assert_eq!(held, expected, "{storage}");
    }
}

/// The stacks of a player said which block they are by its number in 1.26.51. What is
/// saved today says it by a hash, whatever the numbers are.
#[test]
fn a_players_stacks_are_the_same_blocks_whatever_their_number() {
    let items = &*crate::item::test_support::VANILLA;
    let blocks = BlockRegistry::vanilla();
    let old = |item_id: &str, number: u32| -> StoredItemStack {
        let record = serde_json::json!({
            "item_id": item_id, "runtime_id": number, "count": 3, "damage": 0, "nbt": null
        });
        serde_json::from_value(record).unwrap()
    };
    for (name, number) in [("minecraft:stone", 3317), ("minecraft:stick", 0)] {
        let stack = old(name, number).restore(items).unwrap();
        let today = blocks.default_state_id_by_name(name).unwrap_or(0);
        assert_eq!(stack.runtime_id, today as i32, "{name}");
        let saved = StoredItemStack::from(&stack);
        assert_eq!(saved.block_hash.is_some(), number != 0);
        // As the next version finds it: another number, the same hash.
        let moved = StoredItemStack {
            runtime_id: if number == 0 { 0 } else { 1 },
            ..saved
        };
        assert_eq!(moved.restore(items).unwrap().runtime_id, today as i32);
    }
    // A number 1.26.51 did not have.
    let beyond = old("minecraft:stone", 24_000).restore(items).unwrap();
    let stone = blocks.default_state_id_by_name("minecraft:stone").unwrap();
    assert_eq!(beyond.runtime_id, stone as i32);
}
