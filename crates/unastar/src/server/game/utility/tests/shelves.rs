//! Shelves. No capture shows one in use: these hold what [`super::shelf`] says.

use super::*;

const SHELF: &str = "minecraft:oak_shelf";
/// The shelves face the player's side, east: north is to the right.
const FACING: (&str, StateValue) = ("minecraft:cardinal_direction", StateValue::Str("east"));

impl Arena {
    fn shelf(&mut self, pos: IVec3) {
        self.put(pos, SHELF, FACING.0, FACING.1);
    }

    /// Click the front of the shelf at `pos`, `along` it from the left and `up`.
    pub(super) fn click_front(&mut self, pos: IVec3, along: f32, up: f32) {
        self.send_click_at(pos, EAST, [1.0, up, 1.0 - along]);
        self.0.tick();
    }

    fn shelved(&mut self, pos: IVec3) -> Vec<u8> {
        let held = shelf::slots(self.world(), pos).expect("readable");
        held.iter().map(|stack| stack.count).collect()
    }

    fn hotbar(&mut self) -> Vec<u8> {
        let player = self.0.player;
        let main = self.world().get::<MainInventory>(player).unwrap();
        main.0.slots()[..9]
            .iter()
            .map(|stack| stack.count)
            .collect()
    }

    fn joints(&mut self, shelves: [IVec3; 3]) -> [StateValue; 3] {
        shelves.map(|pos| self.state(pos, "powered_shelf_type"))
    }
}

#[test]
fn a_click_swaps_the_hand_with_a_third_of_the_shelf() {
    let mut arena = Arena::with(SHELF);
    arena.shelf(AT);
    assert_eq!(arena.signal(AT), Some(0));
    arena.hold("minecraft:stone", 5);
    arena.0.drain();
    arena.click_front(AT, 0.1, 0.5);
    arena.0.tick();
    assert_eq!((arena.held(), arena.shelved(AT)), (None, vec![5, 0, 0]));
    let packets = arena.0.drain();
    assert_eq!(sounds(&packets, "block.shelf.place_item").len(), 1);
    assert_eq!(actor_sizes(&packets).len(), 1, "everyone sees it");

    arena.hold("minecraft:diamond", 2);
    arena.click_front(AT, 0.1, 0.5);
    assert_eq!(arena.held().unwrap().item_id(), "minecraft:stone");
    // Above what holds the items; with nothing in the hand nothing is placed.
    arena.click_front(AT, 0.9, 0.5);
    arena.click_front(AT, 0.9, 0.9);
    assert_eq!(arena.shelved(AT), [2, 0, 5]);
    assert_eq!(arena.signal(AT), Some(1 + 4));

    arena.reload_chunk();
    arena.break_block(AT);
    let dropped = arena.dropped_names();
    let expected = [("diamond", 2), ("oak_shelf", 1), ("stone", 5)];
    let expected = expected.map(|(item, count)| (format!("minecraft:{item}"), count));
    assert_eq!(dropped, expected);
}

/// What everybody would be sent with every change is bounded.
#[test]
fn a_shelf_takes_no_item_with_too_much_data() {
    let mut arena = Arena::with(SHELF);
    arena.shelf(AT);
    let text = NBTTag::String(tag::String("x".repeat(40_000)));
    let stack = crate::server::game::world_stack(arena.world(), "minecraft:stone", 3).unwrap();
    arena.hold_stack(with_item_tag(&stack, compound(vec![("t", text)])));
    arena.click_front(AT, 0.1, 0.5);
    assert_eq!(arena.shelved(AT), [0; 3]);
    assert_eq!(arena.held().unwrap().count, 3);
}

#[test]
fn powered_shelves_join_and_swap_with_the_end_of_the_hotbar() {
    let joint = StateValue::Int;
    let mut arena = Arena::with(SHELF);
    let shelves = [AT + IVec3::Z, AT, AT - IVec3::Z];
    for pos in shelves {
        arena.shelf(pos);
        arena.0.set(pos + IVec3::Y, "minecraft:redstone_block");
        arena.ticks(6);
    }
    assert_eq!(arena.joints(shelves), [joint(3), joint(2), joint(1)]);

    for slot in 0..9 {
        let stack = crate::server::game::world_stack(arena.world(), "minecraft:stone", slot + 1);
        arena.0.put(usize::from(slot), stack.unwrap().into_slot());
    }
    arena.0.select(0);
    arena.click_front(AT, 0.5, 0.5);
    assert_eq!(arena.hotbar(), [0; 9]);
    let shelved = shelves.map(|pos| arena.shelved(pos));
    assert_eq!(shelved, [vec![1, 2, 3], vec![4, 5, 6], vec![7, 8, 9]]);

    // Without power the right one stands alone, and two swap six slots.
    arena.0.set(shelves[2] + IVec3::Y, "minecraft:air");
    arena.ticks(6);
    assert_eq!(arena.joints(shelves), [joint(3), joint(1), joint(0)]);
    arena.click_front(shelves[0], 0.5, 0.5);
    assert_eq!(arena.hotbar(), [0, 0, 0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(arena.shelved(shelves[2]), [7, 8, 9]);

    arena.break_block(shelves[0]);
    assert_eq!(arena.joints([AT; 3]), [joint(0); 3]);
}
