//! One test for each way items were doubled or lost, and for the ones that
//! come to mind first and never worked here. Each is an entry of
//! `docs/research/item-conservation-audit.md`.

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::EnumsContainerEnumName as Name;
use jolyne::valentine::types::{
    EnumsItemUseInventoryTransactionActionType as Use,
    EnumsItemUseOnActorInventoryTransactionActionType as Touch,
    InventoryTransactionPacketTransaction, ItemUseInventoryTransaction,
};

use super::{GROUND, Room, Slot, in_room, slot, state, take};
use crate::command::{CommandSource, execute};
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::components::{Health, Inventory, MainInventory, PlayerUi, ScreenKind};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::player_life::Dead;
use crate::server::game::explosion::{Blast, explode};
use crate::server::game::respawn_anchor::anchor_blast;
use crate::world::ecs::ChunkManager;

/// Where the tests put their block; players stand next to it.
const AT: IVec3 = IVec3::new(4, GROUND, 4);
const TOP: u8 = 1;
const HARMING: i16 = 23;

impl Room {
    /// `name` at [`AT`], with every player of the room beside it.
    fn with_block(&mut self, name: &str) {
        self.build(AT, state(name));
        for seat in 0..self.seats.len() {
            self.stand(seat, AT + IVec3::new(1, 0, 1));
        }
        self.tick();
    }

    /// Let `seat` hold `count` of `item`.
    fn equip(&mut self, seat: usize, item: &str, count: u8) {
        let stack = self.stack(item, count);
        self.give(seat, 0, stack);
        self.hold(seat, 0);
    }

    /// The player of `seat` finished breaking the block at [`AT`]: committed
    /// after the tick to come.
    fn break_it(&mut self, seat: usize) {
        let entity = self.player(seat);
        let block_id = self.block(AT);
        let broken = ServerEvent::BlockBreak {
            entity,
            player_id: String::new(),
            position: (AT.x, AT.y, AT.z),
            block_id,
        };
        self.world().resource_mut::<EventBuffer>().push(broken);
    }

    fn blow_it_up(&mut self) {
        let blast = Blast {
            causes_fire: false,
            ..anchor_blast(AT)
        };
        explode(self.world(), &blast);
    }

    fn open_it(&mut self, seat: usize) {
        self.click(seat, AT, TOP);
        self.tick();
        assert!(matches!(self.screen(seat), ScreenKind::Block(_)));
    }

    /// Slot 0 of the open container window, and the first free one of the
    /// player's inventory.
    fn chest_and_free(&mut self, seat: usize) -> (Slot, Slot) {
        let slots = self.slots(seat);
        let chest = slots
            .iter()
            .find(|slot| slot.name == Name::Levelentitycontainer);
        let free = slots.iter().find(|slot| {
            slot.name == Name::Combinedhotbarandinventorycontainer && slot.stack.is_empty()
        });
        (chest.unwrap().clone(), free.unwrap().clone())
    }

    /// Ask for the whole stack in slot 0 of the open container.
    fn take_all(&mut self, seat: usize) {
        let (chest, free) = self.chest_and_free(seat);
        let all = take(chest.stack.count, chest.info(), free.info());
        self.request(seat, &[], |_| vec![all]);
    }

    /// A chest at [`AT`] with 12 gold ingots in its first slot.
    fn with_gold_chest(&mut self) {
        self.with_block("minecraft:chest");
        let gold = self.stack("minecraft:gold_ingot", 12);
        let put = crate::server::game::command_set_container_slot(self.world(), AT, 0, gold);
        assert!(put);
    }

    fn pig(&mut self) -> Entity {
        let feet = AT.as_dvec3() + glam::DVec3::new(0.5, 0.0, 0.5);
        let world = self.world();
        let pig = spawn_mob(world, "minecraft:pig", feet, 0.0, SpawnCause::Spawned).unwrap();
        apply_pending_definitions(world);
        pig
    }
}

/// Units of 12 gold ingots.
const GOLD: i64 = 108;

/// The window outlives the chunk of its chest when the player walks away. A
/// request into it stopped the server, and with it everything since the last
/// save.
#[test]
fn a_request_into_the_window_of_an_unloaded_chest_stops_nothing() {
    in_room(1, 1, |room| {
        room.with_block("minecraft:chest");
        room.open_it(0);
        room.equip(0, "minecraft:gold_ingot", 12);
        let ours = room.slots(0)[0].clone();
        let chest = slot(Name::Levelentitycontainer, 0, 0);
        room.world()
            .resource_mut::<ChunkManager>()
            .remove_by_coords(0, 0);
        room.request(0, &[], |_| vec![take(12, ours.info(), chest)]);
        room.server.tick();
        let player = room.player(0);
        let main = &room.world().get::<MainInventory>(player).unwrap().0;
        assert_eq!(main.item(0).unwrap().count, 12);
    });
}

/// The disc of a jukebox that nobody used since the server started was gone
/// when the jukebox broke.
#[test]
fn a_jukebox_gives_its_disc_back_after_a_restart() {
    for blown_up in [false, true] {
        in_room(1, 2, move |room| {
            room.with_block("minecraft:jukebox");
            room.equip(0, "minecraft:music_disc_cat", 1);
            room.click(0, AT, TOP);
            room.tick();
            assert!(room.held(0).1.is_empty(), "the disc is in the jukebox");
            assert_eq!(room.total("disc"), 1);
            room.reload();
            if blown_up {
                room.blow_it_up();
            } else {
                room.break_it(0);
            }
            room.tick();
            assert_eq!(room.total("disc"), 1, "blown up: {blown_up}");
        });
    }
}

/// A disc a hopper put into a jukebox is there once, whatever becomes of the jukebox.
#[test]
fn a_disc_from_a_hopper_is_neither_lost_nor_doubled() {
    for blown_up in [false, true] {
        in_room(1, 4, move |room| {
            room.with_block("minecraft:jukebox");
            room.build(AT + IVec3::Y, state("minecraft:hopper"));
            let disc = room.stack("minecraft:music_disc_cat", 1);
            let above = AT + IVec3::Y;
            let put = crate::server::game::command_set_container_slot(room.world(), above, 0, disc);
            assert!(put);
            for _ in 0..20 {
                room.tick();
            }
            assert_eq!(room.total("disc"), 1);
            let read = crate::server::game::jukebox::comparator_signal(room.world(), AT);
            assert_eq!(read, Some(2), "the disc is in the jukebox");
            room.reload();
            if blown_up {
                room.blow_it_up();
            } else {
                room.break_it(0);
            }
            room.tick();
            assert_eq!(room.total("disc"), 1, "blown up: {blown_up}");
        });
    }
}

/// A broken flower pot dropped itself only.
#[test]
fn a_flower_pot_gives_its_plant_back() {
    in_room(1, 3, |room| {
        room.with_block("minecraft:flower_pot");
        room.equip(0, "minecraft:dandelion", 1);
        room.click(0, AT, TOP);
        room.tick();
        assert!(room.held(0).1.is_empty(), "the flower is in the pot");
        room.break_it(0);
        room.tick();
        assert_eq!(room.total("flower"), 1);
    });
}

/// A potion acted before it was used up: the one that killed its drinker
/// dropped with the rest of the inventory and left a bottle behind as well.
#[test]
fn a_deadly_potion_is_used_up() {
    in_room(1, 4, |room| {
        let potion = room.stack("minecraft:potion", 1).with_damage(HARMING);
        room.give(0, 0, potion);
        room.hold(0, 0);
        let player = room.player(0);
        let drink = ItemUseInventoryTransaction {
            action_type: Use::Use,
            ..Default::default()
        };
        room.transact(
            0,
            InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(Box::new(drink)),
        );
        for _ in 0..60 {
            if room.world().get::<Dead>(player).is_some() {
                break;
            }
            room.world().get_mut::<Health>(player).unwrap().current = 1.0;
            room.tick();
        }
        assert!(room.world().get::<Dead>(player).is_some(), "it is deadly");
        assert_eq!(room.total("bottle"), 1);
    });
}

/// Two players ask for the same stack in one tick; the second one's request
/// names a stack that is no longer there.
#[test]
fn two_players_taking_one_stack_get_it_once() {
    in_room(2, 5, |room| {
        room.with_gold_chest();
        room.open_it(0);
        room.open_it(1);
        room.take_all(0);
        room.take_all(1);
        room.tick();
        assert_eq!(room.total("gold"), GOLD);
        let [first, second] = [0, 1].map(|seat| {
            let player = room.player(seat);
            let main = &room.world().get::<MainInventory>(player).unwrap().0;
            main.items().map(|(_, stack)| stack.count).sum::<u8>()
        });
        assert_eq!((first, second), (12, 0));
    });
}

/// A chest goes, by hand or by an explosion, while a request for what is in it
/// is on the way.
#[test]
fn a_chest_that_goes_in_the_tick_of_a_request_gives_its_items_once() {
    for blown_up in [false, true] {
        in_room(2, 6, move |room| {
            room.with_gold_chest();
            room.open_it(0);
            room.take_all(0);
            if blown_up {
                room.blow_it_up();
            } else {
                room.break_it(1);
            }
            room.tick();
            room.tick();
            assert_eq!(room.total("gold"), GOLD, "blown up: {blown_up}");
        });
    }
}

/// A piston that lifts a chest with gold, in the first tick of the move; the chest.
fn with_chest_in_motion(room: &mut Room) -> u32 {
    for command in [
        r#"/setblock 4 64 4 piston ["facing_direction"=1]"#,
        "/setblock 4 65 4 chest",
        "/replaceitem block 4 65 4 slot.container 0 gold_ingot 12",
        "/setblock 5 64 4 redstone_block",
    ] {
        let output = execute(room.world(), CommandSource::server(), command);
        assert!(output.is_success(), "{command}");
    }
    // `/setblock` turns it as BDS does, not as its first state.
    let chest = room.block(AT + IVec3::Y);
    let moving = state("minecraft:moving_block");
    for _ in 0..10 {
        if room.block(AT + IVec3::Y * 2) == moving {
            break;
        }
        room.tick();
    }
    assert_eq!(
        room.block(AT + IVec3::Y * 2),
        moving,
        "the piston lifts the chest"
    );
    assert_eq!(room.total("gold"), GOLD);
    chest
}

/// While a piston moves a chest, its contents are only in the actor of the block
/// in motion. A blast took that block, and all of them with it.
#[test]
fn a_chest_in_motion_outlasts_a_blast() {
    in_room(1, 9, |room| {
        let chest = with_chest_in_motion(room);
        room.blow_it_up();
        for _ in 0..5 {
            room.tick();
        }
        assert_eq!(room.block(AT + IVec3::Y * 2), chest);
        assert_eq!(room.total("gold"), GOLD);
    });
}

/// Another block in its place lets it fall with its gold; without its piston it is set
/// down at once.
#[test]
fn a_chest_in_motion_is_not_lost_with_its_place_or_its_piston() {
    in_room(1, 9, |room| {
        with_chest_in_motion(room);
        let glass = "/setblock 4 66 4 glass";
        assert!(execute(room.world(), CommandSource::server(), glass).is_success());
        assert_eq!(room.total("gold"), GOLD);
        for _ in 0..5 {
            room.tick();
            assert_eq!(room.total("gold"), GOLD);
        }
        assert_eq!(room.block(AT + IVec3::Y * 2), state("minecraft:glass"));
    });
    in_room(1, 9, |room| {
        let chest = with_chest_in_motion(room);
        let air = "/setblock 4 64 4 air";
        assert!(execute(room.world(), CommandSource::server(), air).is_success());
        for _ in 0..5 {
            assert_eq!(room.block(AT + IVec3::Y * 2), chest);
            assert_eq!(room.total("gold"), GOLD);
            room.tick();
        }
    });
}

/// A saddle goes on with the first click and comes off with the second, in one
/// tick: the pig changes only at the end of it.
#[test]
fn a_pig_clicked_twice_in_a_tick_has_one_saddle() {
    for second in ["minecraft:saddle", "minecraft:shears"] {
        in_room(2, 7, move |room| {
            room.equip(0, "minecraft:saddle", 1);
            room.equip(1, second, 1);
            let saddles = room.total("saddle");
            for seat in [0, 1] {
                room.stand(seat, AT + IVec3::new(1, 0, 1));
            }
            let pig = room.pig();
            for seat in [0, 1] {
                room.touch(seat, pig, Touch::Interact);
            }
            for _ in 0..3 {
                room.tick();
                assert_eq!(room.total("saddle"), saddles, "then {second}");
            }
        });
    }
}

/// What a player holds on its cursor and in a crafting grid is saved with it
/// when it leaves, and is in no second place when it comes back.
#[test]
fn a_player_that_leaves_with_a_window_open_keeps_what_was_in_it() {
    in_room(1, 8, |room| {
        room.with_block("minecraft:crafting_table");
        room.equip(0, "minecraft:gold_ingot", 12);
        room.click(0, AT, TOP);
        room.tick();
        assert_eq!(room.screen(0), ScreenKind::Workbench);
        let ours = room.slots(0)[0].clone();
        let cell = |index| slot(Name::Craftinginputcontainer, index, 0);
        let cursor = slot(Name::Cursorcontainer, 0, 0);
        room.request(0, &[], |_| {
            vec![
                take(3, ours.info(), cell(32)),
                take(4, ours.info(), cell(33)),
                take(2, ours.info(), cursor),
            ]
        });
        room.tick();
        let player = room.player(0);
        let ui = &room.world().get::<PlayerUi>(player).unwrap().0;
        assert_eq!(ui.items().count(), 3);
        room.leave(0);
        assert_eq!(room.total("gold"), GOLD);
        room.join(0);
        room.tick();
        assert_eq!(room.total("gold"), GOLD);
    });
}

// What a player left in a closed screen (`a_closed_screen_keeps_what_lies_in_it_like_bds`)
// is in one place, whatever happens next.

/// Slot, stack size: the cursor, the player's own grid and a crafting table's.
const LEFT: [(usize, u8); 3] = [(0, 5), (28, 3), (36, 4)];
const INGOT: &str = "minecraft:gold_ingot";

type Stacks = Vec<(usize, u8)>;

fn stacks_of(inventory: &Inventory, item: &str) -> Stacks {
    inventory
        .items()
        .filter(|(_, stack)| !stack.is_empty() && stack.item_id() == item)
        .map(|(slot, stack)| (slot, stack.count))
        .collect()
}

impl Room {
    /// [`LEFT`] is in the slots of the first player, whose table is open.
    fn leave_gold_in_screens(&mut self) {
        self.with_block("minecraft:crafting_table");
        self.open_table();
        for (slot, count) in LEFT {
            let gold = self.stack(INGOT, count);
            let player = self.player(0);
            let mut ui = self.world().get_mut::<PlayerUi>(player).unwrap();
            ui.0.set_item(slot, gold).unwrap();
        }
    }

    fn open_table(&mut self) {
        self.click(0, AT, TOP);
        self.tick();
        assert_eq!(self.screen(0), ScreenKind::Workbench);
    }

    fn open_inventory(&mut self) {
        let open = jolyne::valentine::InteractPacket {
            action: jolyne::valentine::EnumsInteractPacketPayloadAction::Openinventory,
            ..Default::default()
        };
        self.send(0, open);
        self.tick();
        assert_eq!(self.screen(0), ScreenKind::Inventory);
    }

    fn close_it(&mut self) {
        self.close(0);
        self.tick();
        assert_eq!(self.screen(0), ScreenKind::None);
    }

    fn command(&mut self, command: &str) {
        let output = execute(self.world(), CommandSource::server(), command);
        assert!(output.is_success(), "{command}");
        self.tick();
    }

    /// The gold in the UI slots and in the inventory of the first player.
    fn gold(&mut self) -> [Stacks; 2] {
        let player = self.player(0);
        let world = self.world();
        [
            stacks_of(&world.get::<PlayerUi>(player).unwrap().0, INGOT),
            stacks_of(&world.get::<MainInventory>(player).unwrap().0, INGOT),
        ]
    }

    /// Ask for what is in UI slot `from`, by the ID the server gave it, into the main slot
    /// `to`.
    fn fetch(&mut self, from: usize, to: u8) {
        let player = self.player(0);
        let ui = &self.world().get::<PlayerUi>(player).unwrap().0;
        let stack = ui.item(from).unwrap().clone();
        let name = if from == 0 {
            Name::Cursorcontainer
        } else {
            Name::Craftinginputcontainer
        };
        let source = slot(name, from as u8, stack.net_id);
        let target = slot(Name::Combinedhotbarandinventorycontainer, to, 0);
        self.request(0, &[], |_| vec![take(stack.count.max(1), source, target)]);
        self.tick();
    }

    fn fill_inventory(&mut self) {
        for slot in 0..36 {
            let sand = self.stack("minecraft:sand", 64);
            self.give(0, slot, sand);
        }
    }
}

/// Without `keepInventory` all of it lies on the ground, with it all of it stays in its
/// slots (on BDS too: `technical/trade_left.json`).
#[test]
fn a_death_drops_or_keeps_what_was_left_in_screens() {
    for keep in [false, true] {
        in_room(1, 21, move |room| {
            room.leave_gold_in_screens();
            room.close_it();
            room.world()
                .resource_mut::<crate::world::rules::GameRules>()
                .keep_inventory = keep;
            room.command("/kill Player1");
            let player = room.player(0);
            assert!(room.world().get::<Dead>(player).is_some());
            let left = if keep { LEFT.to_vec() } else { Vec::new() };
            assert_eq!(room.gold(), [left.clone(), Vec::new()]);
            assert_eq!(room.total("gold"), GOLD);
            // Saved while dead, too.
            room.leave(0);
            assert_eq!(room.total("gold"), GOLD);
            room.join(0);
            room.tick();
            assert_eq!(room.total("gold"), GOLD);
        });
    }
}

/// `/clear` takes the cursor and not the grids, as on BDS (`technical/crafts.json`).
#[test]
fn clear_takes_the_cursor_and_leaves_the_grids() {
    in_room(1, 22, |room| {
        room.leave_gold_in_screens();
        room.close_it();
        room.command("/clear Player1");
        assert_eq!(room.gold(), [LEFT[1..].to_vec(), Vec::new()]);
        assert_eq!(room.total("gold"), GOLD - 9 * i64::from(LEFT[0].1));
    });
}

/// Also when the change closes the screen (spectator).
#[test]
fn a_gamemode_change_leaves_screens_alone() {
    in_room(1, 23, |room| {
        room.leave_gold_in_screens();
        for mode in ["creative", "adventure", "spectator", "survival"] {
            room.command(&format!("/gamemode {mode} Player1"));
            assert_eq!(room.gold(), [LEFT.to_vec(), Vec::new()], "{mode}");
            assert_eq!(room.total("gold"), GOLD, "{mode}");
        }
        assert_eq!(room.screen(0), ScreenKind::None);
    });
}

/// An autosave writes this record; the server dies before the next one. The player comes
/// back with all of it: the cursor's on the cursor, the rest in the inventory or, if
/// that is full, in the slots where it was.
#[test]
fn a_crash_after_an_autosave_brings_back_what_was_left_in_screens() {
    for full in [false, true] {
        in_room(1, 24, move |room| {
            room.leave_gold_in_screens();
            room.close_it();
            if full {
                room.fill_inventory();
            }
            let player = room.player(0);
            let (_, record) = crate::server::game::player_record(room.world(), player).unwrap();
            let record = serde_json::to_vec(&record).unwrap();
            // What happens after the save is forgotten with it.
            room.command("/clear Player1");
            room.leave(0);
            room.seats[0].record = Some(serde_json::from_slice(&record).unwrap());
            assert_eq!(room.total("gold"), GOLD);
            room.join(0);
            room.tick();
            let [ui, main] = room.gold();
            if full {
                assert_eq!((ui, main), (LEFT.to_vec(), Vec::new()));
            } else {
                assert_eq!((ui, main), (vec![LEFT[0]], vec![(0, 3 + 4)]));
            }
            assert_eq!(room.total("gold"), GOLD);
        });
    }
}

/// With no room in the inventory it stays where it was, and is taken once there is some.
#[test]
fn what_was_left_in_a_screen_waits_for_room_in_the_inventory() {
    in_room(1, 25, |room| {
        room.leave_gold_in_screens();
        room.close_it();
        room.fill_inventory();
        room.open_table();
        room.fetch(36, 9);
        room.fetch(0, 9);
        assert_eq!(room.gold(), [LEFT.to_vec(), Vec::new()]);
        room.give(0, 9, crate::item::ItemStack::empty());
        room.fetch(36, 9);
        room.fetch(36, 9);
        assert_eq!(room.gold(), [LEFT[..2].to_vec(), vec![(9, 4)]]);
        assert_eq!(room.total("gold"), GOLD);
    });
}

/// The two grids have slots of their own and share the cursor: each screen gives out its
/// own grid, and what one took off the cursor is not there in the other.
#[test]
fn the_inventory_and_a_table_do_not_share_what_was_left_in_them() {
    in_room(1, 26, |room| {
        room.leave_gold_in_screens();
        room.close_it();
        // A closed screen gives out nothing.
        for (slot, _) in LEFT {
            room.fetch(slot, 9);
        }
        assert_eq!(room.gold(), [LEFT.to_vec(), Vec::new()]);

        room.open_inventory();
        room.fetch(36, 9);
        assert_eq!(room.gold(), [LEFT.to_vec(), Vec::new()]);
        room.fetch(28, 9);
        room.fetch(0, 10);
        assert_eq!(room.gold(), [vec![LEFT[2]], vec![(9, 3), (10, 5)]]);
        room.close_it();

        room.open_table();
        room.fetch(28, 11);
        room.fetch(0, 11);
        room.fetch(36, 11);
        let all = vec![(9, 3), (10, 5), (11, 4)];
        assert_eq!(room.gold(), [Vec::new(), all]);
        assert_eq!(room.total("gold"), GOLD);
    });
}

/// A client that asks to move none or more than 64 items is disconnected
/// (`network::packet_limits`): its packet reaches no inventory, and what it had on the
/// cursor and in its grids, with the table open, is there once when it comes back.
#[test]
fn a_client_disconnected_for_an_amount_loses_nothing() {
    for amount in [0, 65, 152] {
        in_room(1, 27, move |room| {
            room.leave_gold_in_screens();
            let gold = slot(Name::Craftinginputcontainer, 36, 0);
            let packet = jolyne::valentine::ItemStackRequestPacket {
                requests: vec![jolyne::valentine::ItemStackRequestPacketDataRequestData {
                    actions: vec![take(amount, gold, slot(Name::Hotbarcontainer, 0, 0))],
                    ..Default::default()
                }],
            };
            let mut buf = bytes::BytesMut::new();
            let packet = jolyne::valentine::McpePacket::from(packet);
            packet.data.encode_inner(&mut buf, 0, 0).unwrap();
            let read = jolyne::valentine::BorrowedMcpePacket::decode_inner(&mut buf.freeze());
            let refused = crate::network::packet_limits::field_violation(&read.unwrap());
            assert!(refused.is_some(), "{amount}");
            room.leave(0);
            assert_eq!(room.total("gold"), GOLD);
            room.join(0);
            room.tick();
            assert_eq!(room.gold(), [vec![LEFT[0]], vec![(0, 3 + 4)]]);
            assert_eq!(room.total("gold"), GOLD);
        });
    }
}
