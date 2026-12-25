//! Potions, dyes and washing in a cauldron: what `cauldron::mixed` says, no capture.

use super::*;

const LEVEL: &str = "fill_level";
const HEALING: i16 = 21;

impl Arena {
    /// Click the cauldron with `count` of `item`; the level after it and the events.
    fn dip(&mut self, item: &str, count: u8, data: i16) -> (StateValue, Vec<i32>) {
        let stack = crate::server::game::world_stack(self.world(), item, count).unwrap();
        self.dip_stack(stack.with_damage(data))
    }

    fn dip_stack(&mut self, stack: ItemStack) -> (StateValue, Vec<i32>) {
        self.hold_stack(stack);
        self.dip_again()
    }

    fn dip_again(&mut self) -> (StateValue, Vec<i32>) {
        self.0.drain();
        self.click(AT, TOP);
        let mut events = level_events(&self.0.drain());
        events.retain(|event| (3500..3520).contains(event));
        (self.state(AT, LEVEL), events)
    }

    /// The held item, how many and its data value.
    fn hand(&mut self) -> (String, u8, i16) {
        let held = self.held().unwrap();
        (held.item_id().to_owned(), held.count, held.damage)
    }

    fn forget_items(&mut self) {
        self.0.clear();
    }
}

fn full(level: i32, event: i32) -> (StateValue, Vec<i32>) {
    (StateValue::Int(level), vec![event])
}

fn named(item: &str, count: u8, data: i16) -> (String, u8, i16) {
    (format!("minecraft:{item}"), count, data)
}

#[test]
fn a_cauldron_keeps_a_potion_and_gives_it_back() {
    let mut arena = Arena::with("minecraft:cauldron");
    let splash = "minecraft:splash_potion";
    for level in [2, 4, 6] {
        assert_eq!(arena.dip(splash, 1, HEALING), full(level, 3504));
        assert_eq!(arena.hand(), named("glass_bottle", 1, 0));
    }
    let nothing = (StateValue::Int(6), Vec::new());
    assert_eq!(arena.dip(splash, 1, HEALING), nothing, "it is full");
    assert_eq!(arena.dip("minecraft:bucket", 1, 0), nothing);
    assert_eq!(arena.dip("minecraft:glass_bottle", 1, 0), full(4, 3505));
    assert_eq!(arena.hand(), named("splash_potion", 1, HEALING));
    // The same healing to drink is another potion.
    let drink = "minecraft:potion";
    assert_eq!(arena.dip(drink, 1, HEALING), full(0, 3501));
    assert_eq!(arena.dip(drink, 1, HEALING), full(2, 3504));
    assert_eq!(arena.dip("minecraft:water_bucket", 1, 0), full(0, 3501));
    assert_eq!(arena.hand(), named("bucket", 1, 0));
    // Nothing of it is left in the next water.
    arena.dip("minecraft:water_bucket", 1, 0);
    arena.dip("minecraft:glass_bottle", 1, 0);
    assert_eq!(arena.hand(), named("potion", 1, 0));
}

#[test]
fn arrows_are_tipped_by_the_bottle_and_none_is_lost() {
    let mut arena = Arena::with("minecraft:cauldron");
    for (count, bottles, left, tipped) in [(10, 3, 4, 10), (40, 2, 0, 32), (64, 3, 0, 64)] {
        arena.0.set(AT, "minecraft:cauldron");
        for _ in 0..bottles {
            arena.dip("minecraft:potion", 1, HEALING);
        }
        arena.forget_items();
        assert_eq!(arena.dip("minecraft:arrow", count, 0), full(left, 3505));
        let player = arena.0.player;
        let main = arena.world().get::<MainInventory>(player).unwrap();
        let arrows = |data: i16| -> u32 {
            let slots = main.0.slots().iter();
            let arrows = slots.filter(|stack| stack.item_id() == "minecraft:arrow");
            arrows
                .filter(|stack| stack.damage == data)
                .map(|stack| u32::from(stack.count))
                .sum()
        };
        let found = (arrows(HEALING + 1), arrows(0));
        assert_eq!(found, (tipped, u32::from(count) - tipped));
        arena.0.set(AT, "minecraft:air");
        arena.forget_items();
    }
}

#[test]
fn dyed_water_colours_leather_and_clear_water_washes() {
    let mut arena = Arena::with("minecraft:cauldron");
    arena.dip("minecraft:water_bucket", 1, 0);
    assert_eq!(arena.dip("minecraft:red_dye", 2, 0), full(6, 3508));
    assert_eq!(arena.hand(), named("red_dye", 1, 0));
    arena.dip("minecraft:leather_boots", 1, 0);
    let colour = |arena: &mut Arena| {
        let tag = item_tag(&arena.held().unwrap())?;
        tag.0.get("customColor").cloned()
    };
    let red = block_actors::int(0xffb0_2e26_u32 as i32);
    assert_eq!(colour(&mut arena), Some(red));
    assert_eq!(arena.state(AT, LEVEL), StateValue::Int(5));
    let boots = arena.held().unwrap();
    // A bucket of water takes the dye out.
    assert_eq!(arena.dip("minecraft:water_bucket", 1, 0), full(6, 3506));
    assert_eq!(arena.dip_stack(boots), full(5, 3503));
    assert_eq!(colour(&mut arena), None);
    assert_eq!(arena.dip_again(), (StateValue::Int(5), Vec::new()));

    let banner = banner(arena.world(), 4, 2);
    let patterns = |arena: &mut Arena| {
        let tag = item_tag(&arena.held().unwrap()).unwrap();
        match tag.0.get("Patterns") {
            Some(NBTTag::List(patterns)) => patterns.0.len(),
            _ => 0,
        }
    };
    assert_eq!(arena.dip_stack(banner), full(4, 3509));
    assert_eq!(patterns(&mut arena), 1);
    assert_eq!(arena.dip_again(), full(3, 3509));
    assert_eq!(patterns(&mut arena), 0);
    assert_eq!(arena.dip_again().1, Vec::<i32>::new());

    // What is in a shulker box stays in it.
    let boxed = crate::server::game::world_stack(arena.world(), "minecraft:red_shulker_box", 1);
    let marked = compound(vec![("Items", block_actors::int(9))]);
    arena.dip_stack(with_item_tag(&boxed.unwrap(), marked));
    assert_eq!(arena.hand(), named("undyed_shulker_box", 1, 0));
    let tag = item_tag(&arena.held().unwrap()).unwrap();
    assert_eq!(tag.0.get("Items"), Some(&block_actors::int(9)));
}
