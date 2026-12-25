//! Growth in a running server: random ticks of its loop, and the clicks of a
//! client.

use glam::IVec3;
use jolyne::valentine::types::{
    BlockPos, EnumsHandSlot, EnumsItemUseInventoryTransactionActionType,
    InventoryTransactionPacketTransaction, ItemUseInventoryTransaction, Vec3,
};
use jolyne::valentine::{InventoryTransactionPacket, McpePacket, McpePacketData};
use unastar_data::game_rules::GameRuleValue;

use super::{name, state, value};
use crate::entity::components::MainInventory;
use crate::entity::mob::constants::LEVEL_EVENT_PARTICLES_CROP_GROWTH;
use crate::item::test_support::stack;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::server::game::capture_replay::Replay;
use crate::server::game::types::block_network_ids;
use crate::world::rules::GameRules;

/// On the replay's stone floor, in reach of the player.
const SPOT: IVec3 = IVec3::new(2, -60, 0);

fn replay(tick_speed: i32) -> Replay {
    let mut h = Replay::new();
    let mut rules = h.world().resource_mut::<GameRules>();
    rules.do_mob_spawning = false;
    rules
        .set_value("randomtickspeed", GameRuleValue::Int(tick_speed))
        .expect("randomtickspeed is a game rule");
    h
}

/// Click the top of the block at `pos` with hotbar slot 0; what the server
/// sent in the ticks after it.
fn click(h: &mut Replay, pos: IVec3) -> Vec<McpePacketData> {
    h.drain();
    let transaction = ItemUseInventoryTransaction {
        action_type: EnumsItemUseInventoryTransactionActionType::Place,
        position: BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
        face: 1,
        slot: 0,
        hand: EnumsHandSlot::Mainhand,
        click_position: Vec3 {
            x: 0.5,
            y: 0.5,
            z: 0.5,
        },
        ..Default::default()
    };
    h.route(McpePacket::from(InventoryTransactionPacket {
        transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(Box::new(
            transaction,
        )),
        ..Default::default()
    }));
    for _ in 0..4 {
        h.tick();
    }
    h.drain()
}

fn held(h: &mut Replay) -> u8 {
    let player = h.player;
    let inventory = h.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(0).map_or(0, |stack| stack.count)
}

/// Whether `sent` changes the block at `pos` to `block`.
fn shows(h: &mut Replay, sent: &[McpePacketData], pos: IVec3, block: u32) -> bool {
    let wire = block_network_ids(h.world()).to_wire(block);
    sent.iter().any(|packet| {
        matches!(packet, McpePacketData::UpdateBlockPacket(update)
            if update.block_runtime_id == wire
                && update.block_position == BlockPos { x: pos.x, y: pos.y, z: pos.z })
    })
}

/// An upright birch log.
fn trunk() -> u32 {
    state("birch_log", &[("pillar_axis", StateValue::Str("y"))])
}

/// The sounds in `sent`.
fn sounds(sent: &[McpePacketData]) -> Vec<String> {
    sent.iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) => Some((*sound.sound_event).to_owned()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_planted_sapling_becomes_a_tree_by_itself() {
    let mut h = replay(4096);
    h.set(SPOT - IVec3::Y, "minecraft:dirt");
    h.set(SPOT, "minecraft:birch_sapling");
    for _ in 0..2000 {
        if name(h.world(), SPOT) != "birch_sapling" {
            break;
        }
        h.tick();
    }
    assert_eq!(name(h.world(), SPOT), "birch_log");
    assert_eq!(name(h.world(), SPOT + IVec3::Y), "birch_log");
    let sent = h.drain();
    assert!(
        shows(&mut h, &sent, SPOT, trunk()),
        "the player is not shown the trunk"
    );
}

/// Bone meal is used up by every click on a sapling, whether it grows or not,
/// until it is a tree the player sees.
#[test]
fn clicks_with_bone_meal_grow_a_sapling() {
    let mut h = replay(0);
    h.set(SPOT - IVec3::Y, "minecraft:dirt");
    h.set(SPOT, "minecraft:birch_sapling");
    h.put(0, stack("minecraft:bone_meal", 64));
    for clicks in 1..=60 {
        let sent = click(&mut h, SPOT);
        assert_eq!(held(&mut h), 64 - clicks);
        assert!(
            sounds(&sent)
                .iter()
                .any(|name| name == "item.bone_meal.use")
        );
        assert!(sent.iter().any(|packet| {
            matches!(packet, McpePacketData::LevelEventPacket(event)
                if event.event_id == LEVEL_EVENT_PARTICLES_CROP_GROWTH)
        }));
        if name(h.world(), SPOT) == "birch_log" {
            assert!(clicks >= 2, "a sapling grows in two steps");
            assert!(shows(&mut h, &sent, SPOT, trunk()));
            return;
        }
    }
    panic!("60 bone meal grew no tree");
}

#[test]
fn a_click_picks_sweet_and_glow_berries() {
    let ripe = state("sweet_berry_bush", &[("growth", StateValue::Int(3))]);
    let head = state(
        "cave_vines_head_with_berries",
        &[("growing_plant_age", StateValue::Int(7))],
    );
    let picked = state("sweet_berry_bush", &[("growth", StateValue::Int(1))]);
    let bare = state("cave_vines", &[("growing_plant_age", StateValue::Int(7))]);
    for (plant, left, sound) in [
        (ripe, picked, "block.sweet_berry_bush.pick"),
        (head, bare, "pick_berries.cave_vines"),
    ] {
        let mut h = replay(0);
        h.set(SPOT - IVec3::Y, "minecraft:dirt");
        h.set(SPOT + IVec3::Y, "minecraft:stone");
        set_block(h.world(), SPOT, plant, false);
        let sent = click(&mut h, SPOT);
        assert!(shows(&mut h, &sent, SPOT, left), "{sound}");
        assert!(sounds(&sent).iter().any(|name| name == sound), "{sound}");
        let drops = |sent: &[McpePacketData]| {
            sent.iter()
                .filter(|packet| matches!(packet, McpePacketData::AddItemActorPacket(_)))
                .count()
        };
        assert!(drops(&sent) > 0, "{sound}: no berries");
        // There is nothing left to pick.
        let sent = click(&mut h, SPOT);
        assert_eq!(drops(&sent), 0, "{sound}");
        assert!(sounds(&sent).iter().all(|name| name != sound));
    }
}

/// A bush with a stage left takes bone meal; a ripe one is picked with it.
#[test]
fn bone_meal_grows_a_bush_before_it_is_picked() {
    let mut h = replay(0);
    h.set(SPOT - IVec3::Y, "minecraft:dirt");
    let bush = state("sweet_berry_bush", &[("growth", StateValue::Int(2))]);
    set_block(h.world(), SPOT, bush, false);
    h.put(0, stack("minecraft:bone_meal", 5));
    click(&mut h, SPOT);
    assert_eq!(value(h.world(), SPOT, "growth"), StateValue::Int(3));
    assert_eq!(held(&mut h), 4);
    click(&mut h, SPOT);
    assert_eq!(value(h.world(), SPOT, "growth"), StateValue::Int(1));
    assert_eq!(held(&mut h), 4);
}
