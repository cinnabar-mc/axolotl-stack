//! What waits for a player's next input, how much of it and until when. The order itself
//! is replayed against BDS in `packet_order_replay.rs`.

use glam::IVec3;
use jolyne::valentine::types::{
    BlockPos, EnumsItemUseInventoryTransactionActionType as Used,
    EnumsItemUseOnActorInventoryTransactionActionType as OnActor, EnumsPlayerActionType,
};
use jolyne::valentine::{
    InventoryTransactionPacket, McpePacket, MobEquipmentPacket, PlayerBlockActionData,
};

use super::*;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{BreakingState, HeldSlot};
use crate::item::test_support::stack;
use crate::server::game::capture_replay::{FEET, Replay};
use crate::server::game::packet_order::MAX_HELD_ACTIONS;

fn replay() -> Replay {
    let mut h = Replay::new();
    h.world().insert_resource(WaitForInputs);
    h.route(input().into());
    h.tick();
    h
}

fn input() -> PlayerAuthInputPacket {
    let mut input = PlayerAuthInputPacket::default();
    input.position.x = FEET.x as f32;
    input.position.y = (FEET.y + PLAYER_EYE_HEIGHT) as f32;
    input.position.z = FEET.z as f32;
    input
}

fn switch(slot: u8) -> MobEquipmentPacket {
    MobEquipmentPacket {
        slot,
        selected_slot: slot,
        ..Default::default()
    }
}

fn attack(target: u64) -> InventoryTransactionPacket {
    let mut action = ItemUseOnActorInventoryTransaction {
        action_type: OnActor::Attack,
        ..Default::default()
    };
    action.runtime_id.actor_runtime_id = target;
    action.item.id = 5;
    action.item.user_data_buffer = vec![7; 1 << 20].into();
    InventoryTransactionPacket {
        transaction: Transaction::ItemUseOnActorInventoryTransaction(action),
        ..Default::default()
    }
}

fn slot(h: &mut Replay) -> u8 {
    let player = h.player;
    h.world().get::<HeldSlot>(player).unwrap().0
}

fn waiting(h: &mut Replay) -> usize {
    let player = h.player;
    let packets = h.world().get::<PlayerPackets>(player).unwrap();
    packets.queue.held().len()
}

/// BDS 1.26.51, `pvp-race-switch-attack`: a switch alone is not told of for as long as no
/// input comes.
#[test]
fn a_switch_waits_for_the_next_input() {
    let mut h = replay();
    h.route(switch(3).into());
    for _ in 0..5 {
        h.tick();
        assert_eq!(slot(&mut h), 0);
    }
    h.route(input().into());
    h.route(switch(5).into());
    h.tick();
    assert_eq!(slot(&mut h), 3, "the one sent before the input");
    h.route(input().into());
    h.tick();
    assert_eq!(slot(&mut h), 5);
}

/// The first actions are kept and the rest dropped, however long the client goes on.
#[test]
fn only_so_many_actions_wait() {
    let mut h = replay();
    for tick in 0..4 {
        for sent in 0..MAX_HELD_ACTIONS {
            // The last that is kept selects 4, every later one 8.
            let last = tick == 0 && sent == MAX_HELD_ACTIONS - 1;
            let to = if last {
                4
            } else if tick == 0 {
                1
            } else {
                8
            };
            h.route(switch(to).into());
        }
        h.tick();
        assert_eq!(waiting(&mut h), MAX_HELD_ACTIONS);
    }
    h.route(input().into());
    h.tick();
    assert_eq!(slot(&mut h), 4);
    assert_eq!(waiting(&mut h), 0);
}

#[test]
fn actions_do_not_wait_for_ever() {
    let mut h = replay();
    h.route(switch(3).into());
    h.tick();
    let pass = |h: &mut Replay, ticks: u64| {
        h.world().resource_mut::<TickCounter>().current += ticks;
        h.tick();
    };
    pass(&mut h, HELD_TICKS - 2);
    assert_eq!(waiting(&mut h), 1);
    pass(&mut h, 2);
    assert_eq!(waiting(&mut h), 0);
    h.route(input().into());
    h.tick();
    assert_eq!(slot(&mut h), 0);
}

/// Nobody attacks from the grave, nor after its respawn with what it sent before; the
/// slot its client selected is selected.
#[test]
fn the_dead_attack_nobody() {
    let mut h = replay();
    h.route(attack(99).into());
    h.route(switch(3).into());
    h.tick();
    assert_eq!(waiting(&mut h), 2);
    let player = h.player;
    crate::entity::player_life::kill_player(h.world(), player);
    h.tick();
    assert_eq!(waiting(&mut h), 1);
    h.route(input().into());
    h.tick();
    assert_eq!(slot(&mut h), 3);
}

/// A block is placed once the plugins have seen it: by then its player holds something
/// else, and still the block comes from the stack it was clicked with.
#[test]
fn a_switch_after_a_click_takes_nothing_else() {
    let mut h = replay();
    h.put(0, stack("minecraft:cobblestone", 16));
    h.put(1, stack("minecraft:dirt", 16));
    let named = stack("minecraft:cobblestone", 1)
        .item()
        .unwrap()
        .network_id();
    let mut click = ItemUseInventoryTransaction {
        action_type: Used::Place,
        face: 1,
        ..Default::default()
    };
    (click.position.x, click.position.y, click.position.z) = (2, -61, 0);
    click.item.id = named as i16;
    h.route(
        InventoryTransactionPacket {
            transaction: Transaction::ItemUseInventoryTransaction(Box::new(click)),
            ..Default::default()
        }
        .into(),
    );
    h.route(switch(1).into());
    h.route(input().into());
    h.tick();
    assert_eq!(slot(&mut h), 1);
    let player = h.player;
    let main = &h.world().get::<MainInventory>(player).unwrap().0;
    let left = [0, 1].map(|slot| main.item(slot).unwrap().count);
    assert_eq!(left, [15, 16]);
}

/// The input that starts a break does so with what was selected before it was sent (BDS
/// 1.26.51, `switch-break`).
#[test]
fn a_break_is_begun_with_the_tool_switched_to_before_it() {
    let at = IVec3::new(2, -60, 0);
    let progress = |switch_first: bool| {
        let mut h = replay();
        h.set(at, "minecraft:stone");
        h.put(1, stack("minecraft:diamond_pickaxe", 1));
        let mut start = input();
        start.player_block_actions = Some(vec![PlayerBlockActionData {
            player_action_type: EnumsPlayerActionType::Startdestroyblock,
            position: BlockPos {
                x: at.x,
                y: at.y,
                z: at.z,
            },
            facing: 4,
        }]);
        if switch_first {
            h.route(switch(1).into());
            h.route(start.into());
        } else {
            h.route(start.into());
            h.route(switch(1).into());
        }
        h.tick();
        let player = h.player;
        h.world().get::<BreakingState>(player).unwrap().progress
    };
    let (tool, hand) = (progress(true), progress(false));
    assert!(hand > 0.0, "the break began");
    assert!(tool > 5.0 * hand, "{tool} with the pickaxe, {hand} by hand");
}

/// An action that waits holds none of the data its client says an item has.
#[test]
fn what_waits_is_small() {
    let Some(Step::Actor(action)) = Step::of(McpePacket::from(attack(99)).data) else {
        panic!("an attack has its turn");
    };
    assert_eq!(action.item.id, 5);
    assert!(action.item.user_data_buffer.is_empty());
}

#[test]
fn the_latest_joiner_goes_first() {
    let (first, second) = (PlayerPackets::joined(), PlayerPackets::joined());
    assert!(second.turn() < first.turn());
}
