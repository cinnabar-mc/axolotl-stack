//! Consumer-visible identity checks against pinned 1.26.70 measurements.

use std::collections::BTreeMap;

use serde::Deserialize;
use unastar_data::{biomes, blocks, give, items};

#[test]
fn block_lookup_uses_1_26_70_palette_ordinals() {
    let stone = blocks::get("minecraft:stone").unwrap();
    assert_eq!(stone.default_state_id, 3524);
    assert_eq!(blocks::by_runtime_id(3524), Some(stone));
    // The Bedrock identifier for the oak door is wooden_door.
    let door = blocks::get("minecraft:wooden_door").unwrap();
    assert_eq!((door.min_state_id, door.max_state_id), (8109, 8140));
    assert_eq!(blocks::by_runtime_id(8140), Some(door));
    assert_ne!(blocks::by_runtime_id(8141), Some(door));
    assert_eq!(
        blocks::get("minecraft:air").unwrap().default_state_id,
        19888
    );
    assert!(blocks::by_runtime_id(25047).is_none());
}

#[test]
fn block_physics_use_native_measurements_not_prismarine_scaling() {
    let stone = blocks::get("minecraft:stone").unwrap();
    assert_eq!(stone.hardness, 1.5);
    assert_eq!(stone.resistance, 6.0);
    assert_eq!(
        blocks::get("minecraft:cyan_terracotta").unwrap().resistance,
        1.25
    );
    assert_eq!(stone.filter_light, 15);
    assert!(!stone.is_transparent);
    assert!(
        blocks::get("minecraft:wooden_door")
            .unwrap()
            .tags
            .contains(&"wood")
    );
}

#[test]
fn native_items_preserve_signed_network_ids_and_typed_properties() {
    assert_eq!(items::vanilla().len(), 2109);
    let button = items::get("minecraft:acacia_button").unwrap();
    assert_eq!(button.network_id, -140);
    assert_eq!(items::by_network_id(-140), Some(button));
    assert_eq!(
        items::get("minecraft:honey_bottle").unwrap().max_stack_size,
        16
    );
    let sword = items::get("minecraft:diamond_sword").unwrap();
    assert_eq!(sword.max_damage, 1561);
    assert!(sword.has_tag("minecraft:is_sword"));
    assert_eq!(
        items::get("minecraft:lava_bucket")
            .unwrap()
            .furnace_burn_interval_modifier,
        100.0
    );
}

/// Bucket classes override the native base `maxStackSize` of 64.
#[test]
fn item_class_stack_limits_and_inventory_capabilities_come_from_corrections() {
    assert_eq!(items::get("minecraft:bucket").unwrap().max_stack_size, 16);
    assert_eq!(
        items::get("minecraft:water_bucket").unwrap().max_stack_size,
        1
    );
    assert!(items::get("minecraft:shield").unwrap().allow_offhand);
    assert!(items::get("minecraft:glow_stick").unwrap().allow_offhand);
    assert!(!items::get("minecraft:stone").unwrap().allow_offhand);
    assert!(items::get("minecraft:carved_pumpkin").unwrap().head);
    assert!(items::get("minecraft:zombie_head").unwrap().head);
}

/// `/give @s <item> 65` to an empty inventory on BDS, for every item `/give`
/// knows: the count in the first slot is the stack size of what it hands out.
/// The name of an old group (`boat`) hands out another item (`oak_boat`), so
/// the size of the group's own entry is never seen.
#[test]
fn every_item_stacks_as_bds_gives_it() {
    #[derive(Deserialize)]
    struct Measured {
        stack_size: BTreeMap<String, u8>,
        gives_instead: BTreeMap<String, String>,
    }
    let bds: Measured =
        serde_json::from_str(include_str!("../data/measured/stack_sizes.json")).unwrap();
    let given = &give::vanilla().given;
    assert!(given.keys().eq(bds.stack_size.keys()));
    let mut wrong = Vec::new();
    for (name, &size) in &bds.stack_size {
        let item = bds.gives_instead.get(name).unwrap_or(name);
        let ours = items::get(item).map(|item| item.max_stack_size);
        if ours != Some(size) || given[name].item != *item {
            wrong.push(format!(
                "/give {name}: BDS {size} of {item}, ours {ours:?} of {}",
                given[name].item
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn new_native_biomes_keep_their_wire_ids() {
    assert_eq!(biomes::get("minecraft:sulfur_caves").unwrap().id, 194);
    assert_eq!(biomes::get("minecraft:dappled_forest").unwrap().id, 195);
    assert_eq!(biomes::get("minecraft:ice_caves").unwrap().id, 196);
}

/// The Java-style generator's table of block numbers (Java state 0 is air, 1 stone) is of
/// this palette: with another version's every block it places would be a wrong one.
#[test]
fn java_blocks_have_the_numbers_of_this_palette() {
    let table = include_str!("../../unastar_noise/java_data/bedrock_blocks.json");
    let table: serde_json::Value = serde_json::from_str(table).unwrap();
    let version = table["bedrock_version"].as_str().unwrap();
    assert!(blocks::SOURCE.ends_with(&version.replace('.', "_")));
    let numbers = table["bedrock_ordinals"].as_array().unwrap();
    let block = |java: usize| {
        let state = numbers[java].as_u64().unwrap().try_into().unwrap();
        blocks::by_runtime_id(state).unwrap().identifier
    };
    assert_eq!((block(0), block(1)), ("minecraft:air", "minecraft:stone"));
    assert!((0..numbers.len()).all(|java| !block(java).is_empty()));
    // Java's states of these blocks are Bedrock's: every one of them is another number.
    for (name, states) in [
        ("minecraft:chorus_plant", 64),
        ("minecraft:fire", 512),
        ("minecraft:redstone_wire", 1296),
    ] {
        let of_block = (0..numbers.len()).filter(|&java| block(java) == name);
        let distinct: std::collections::BTreeSet<_> =
            of_block.map(|java| numbers[java].as_u64()).collect();
        assert_eq!(distinct.len(), states, "{name}");
    }
}
