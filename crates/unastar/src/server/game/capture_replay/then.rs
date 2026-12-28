//! What recordings of BDS 1.26.51 say in the numbers of 1.26.70, and the few things 1.26.71
//! tells otherwise in the same packets (`docs/research/changes-bds-1.26.71.md`).
//!
//! Items and blocks keep their names; 82 items got another number, and the blocks that have
//! more states since (dust, fire, chorus plants, scaffolding, repeaters) another hash. A
//! recording knows no value of those states: such a block becomes the one with their first
//! values, so a test that is about what they show needs a recording of 1.26.71.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use jolyne::valentine::McpePacketData;
use jolyne::valentine::actor_data_i_ds as ids;
use jolyne::valentine::types::{
    CerealizerNetworkItemStackDescriptorSerializedData as Item, DataItemBytePayload, DataItemEntry,
    DataItemEntryPayload, EnumsDataItemType, InventoryTransaction,
    InventoryTransactionPacketTransaction as Transaction, ItemUseInventoryTransaction,
};

use crate::registry::ItemRegistry;
use crate::registry::block::BlockNetworkIds;

fn table(name: &str) -> serde_json::Map<String, serde_json::Value> {
    let path = format!(
        "{}/../valentine_gen/protocolgen/data/source/inputs/1.26.51/native/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap()
}

/// The number of the item that had `id`.
pub fn item(id: i32) -> i32 {
    static ITEMS: LazyLock<HashMap<i32, i32>> = LazyLock::new(|| {
        let rows = table("item_properties_table.json").into_iter();
        rows.map(|(name, row)| {
            let now = ItemRegistry::vanilla_row(&name);
            (row["id"].as_i64().unwrap() as i32, now.network_id)
        })
        .collect()
    });
    ITEMS.get(&id).copied().unwrap_or(id)
}

/// The network hash of the block state that had `hash`.
pub fn block(hash: u32) -> u32 {
    static BLOCKS: LazyLock<HashMap<u32, u32>> = LazyLock::new(|| {
        let rows = table("block_state_data.json").into_iter();
        rows.filter_map(|(number, row)| {
            let then = row["hashedNetworkId"].as_u64().unwrap() as u32;
            let number = number.parse().unwrap();
            let now = unastar_data::block_upgrade::numbered_in_1_26_51(number).unwrap();
            let now = BlockNetworkIds::Hashed.to_wire(now);
            (then != now).then_some((then, now))
        })
        .collect()
    });
    BLOCKS.get(&hash).copied().unwrap_or(hash)
}

/// Whether `block` has `property` only since: what recordings of 1.26.51 name of its
/// states says nothing of it.
pub fn shows_more(block: &str, property: &str) -> bool {
    match block.strip_prefix("minecraft:").unwrap_or(block) {
        "fire" | "chorus_plant" => property.starts_with("minecraft:connection_"),
        "redstone_wire" => property != "redstone_signal",
        "powered_repeater" | "unpowered_repeater" => property == "locked",
        "scaffolding" => property == "bottom",
        _ => false,
    }
}

/// Whether 1.26.51 had the block, or the item, `name`: the sweeps have none of the others.
pub fn knew(name: &str) -> bool {
    static NAMES: LazyLock<HashSet<String>> = LazyLock::new(|| {
        let tables = ["block_properties_table.json", "item_properties_table.json"];
        let names = tables.map(|file| table(file).into_iter().map(|(name, _)| name));
        names.into_iter().flatten().collect()
    });
    NAMES.contains(name)
}

fn stack(stack: &mut Item) {
    stack.id = item(stack.id.into()).try_into().unwrap();
    stack.block_runtime_id = block(stack.block_runtime_id);
}

fn moved(actions: &mut InventoryTransaction) {
    for action in &mut actions.actions {
        stack(&mut action.from_item);
        stack(&mut action.to_item);
    }
}

fn used(sent: &mut ItemUseInventoryTransaction) {
    moved(&mut sent.actions);
    stack(&mut sent.item);
    sent.target_block_id = block(sent.target_block_id);
}

fn byte(id: u32, value: i8) -> DataItemEntry {
    let type_ = EnumsDataItemType::Byte;
    DataItemEntry {
        id,
        payload: DataItemEntryPayload::DataItemBytePayload(DataItemBytePayload { type_, value }),
    }
}

/// The rows of an actor. If they are all of them, not an update: the heartbeat's sound has
/// another number, and there is a row more, two for a player.
fn actor_data(rows: &mut Vec<DataItemEntry>) {
    let has = |rows: &[DataItemEntry], id| rows.iter().any(|row| row.id == id);
    if !has(rows, ids::AIM_ASSIST_PRIORITY_ACTOR_ID) {
        return;
    }
    for row in rows.iter_mut() {
        if let DataItemEntryPayload::DataItemIntPayload(sound) = &mut row.payload
            && row.id == ids::HEARTBEAT_SOUND_EVENT
            // The warden's is one from before the new sounds.
            && sound.value == 614
        {
            sound.value = 620;
        }
    }
    if has(rows, ids::PLAYER_LAST_DEATH_POS) {
        rows.push(byte(141, 2));
    }
    rows.push(byte(142, 0));
}

/// `packet`, recorded on 1.26.51, as 1.26.71 tells it.
pub fn today(mut packet: McpePacketData) -> McpePacketData {
    use McpePacketData as P;
    match &mut packet {
        P::InventoryContentPacket(content) => {
            content.slots.iter_mut().for_each(stack);
            stack(&mut content.storage_item);
            if content.container_id == 124 && content.slots.len() == 54 {
                content.slots.resize(57, Item::default());
            }
        }
        P::InventorySlotPacket(slot) => {
            stack(&mut slot.item);
            slot.storage_item.iter_mut().for_each(stack);
        }
        P::InventoryTransactionPacket(sent) => match &mut sent.transaction {
            Transaction::NormalTransactionData(sent) => moved(&mut sent.actions),
            Transaction::InventoryMismatchData(sent) => moved(&mut sent.actions),
            Transaction::ItemUseInventoryTransaction(sent) => used(sent),
            Transaction::ItemUseOnActorInventoryTransaction(sent) => {
                moved(&mut sent.actions);
                stack(&mut sent.item);
            }
            Transaction::ItemReleaseInventoryTransaction(sent) => {
                moved(&mut sent.actions);
                stack(&mut sent.item);
            }
        },
        P::PlayerAuthInputPacket(input) => {
            if let Some(sent) = &mut input.item_use_transaction {
                used(&mut sent.item_use_transaction);
            }
        }
        P::MobEquipmentPacket(held) => stack(&mut held.item),
        P::MobArmorEquipmentPacket(worn) => {
            let worn = &mut **worn;
            for piece in [
                &mut worn.head,
                &mut worn.torso,
                &mut worn.legs,
                &mut worn.feet,
                &mut worn.body,
            ] {
                stack(piece);
            }
        }
        P::AddItemActorPacket(dropped) => {
            stack(&mut dropped.item);
            actor_data(&mut dropped.entity_data.data);
        }
        P::AddPlayerPacket(player) => {
            stack(&mut player.carried_item);
            actor_data(&mut player.entity_data.data);
        }
        P::AddActorPacket(actor) => actor_data(&mut actor.actor_data.data),
        P::SetActorDataPacket(told) => actor_data(&mut told.actor_data.data),
        P::UpdateBlockPacket(update) => update.block_runtime_id = block(update.block_runtime_id),
        P::UpdateSubChunkBlocksPacket(update) => {
            let changed = &mut update.blocks_changed;
            for change in changed
                .blocks_changed_standards
                .iter_mut()
                .chain(&mut changed.blocks_changed_extras)
            {
                change.runtime_id = block(change.runtime_id);
            }
        }
        // The block a sound or a particle is of; other numbers are no hash of a block.
        P::LevelEventPacket(event) => event.data = block(event.data as u32) as i32,
        P::LevelSoundEventPacket(sound) => sound.data = block(sound.data as u32) as i32,
        _ => {}
    }
    packet
}

#[test]
fn numbers_of_1_26_51_are_the_same_things_today() {
    let apple = ItemRegistry::vanilla_row("minecraft:apple");
    assert_eq!((item(882), item(0)), (apple.network_id, 0));
    let registry = crate::registry::BlockRegistry::vanilla();
    let hash = |name| {
        let state = registry.default_state_id_by_name(name).unwrap();
        BlockNetworkIds::Hashed.to_wire(state)
    };
    // Stone's states did not change; of fire, 16 have now 32 each.
    let stone = 2_150_698_529;
    assert_eq!((block(stone), hash("minecraft:stone")), (stone, stone));
    let then = table("block_state_data.json");
    let then = then
        .values()
        .map(|row| row["hashedNetworkId"].as_u64().unwrap() as u32);
    let now: Vec<(u32, u32)> = then.map(|hash| (hash, block(hash))).collect();
    let fire = hash("minecraft:fire");
    assert!(now.iter().any(|(then, now)| then != now && *now == fire));
    assert!(now.iter().filter(|(then, now)| then != now).count() < 100);
    assert!(knew("minecraft:stone") && knew("minecraft:apple") && !knew("minecraft:calcite_slab"));
    // Six blocks have more states, and nothing but them has another hash.
    let more = registry.iter().filter(|block| {
        let mut properties = block.data.properties.iter();
        properties.any(|property| shows_more(&block.string_id, property.name))
    });
    assert_eq!(more.count(), 6);
}
