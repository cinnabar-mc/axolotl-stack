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
use crate::entity::components::{Health, MainInventory, PlayerUi, ScreenKind};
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

/// While a piston moves a chest, its contents are only in the actor of the block
/// in motion. A blast took that block, and all of them with it.
#[test]
fn a_chest_in_motion_outlasts_a_blast() {
    in_room(1, 9, |room| {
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
        let above = AT + IVec3::Y * 2;
        for _ in 0..10 {
            if room.block(above) == moving {
                break;
            }
            room.tick();
        }
        assert_eq!(room.block(above), moving, "the piston lifts the chest");
        assert_eq!(room.total("gold"), GOLD);
        room.blow_it_up();
        for _ in 0..5 {
            room.tick();
        }
        assert_eq!(room.block(above), chest);
        assert_eq!(room.total("gold"), GOLD);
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
