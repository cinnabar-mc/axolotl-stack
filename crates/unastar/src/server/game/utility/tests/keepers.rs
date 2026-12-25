//! Chiseled bookshelves, decorated pots and what a brush uncovers. No capture
//! shows one in use: these hold what their modules say.

use super::*;
use crate::item::enchant::durability_damage;

const AIR: &str = "minecraft:air";
const SAND: &str = "minecraft:suspicious_sand";

impl Arena {
    fn block(&mut self, pos: IVec3) -> String {
        at(self.world(), pos).unwrap().0.string_id
    }

    /// Suspicious sand at [`AT`] with a desert well's find in it.
    fn bury(&mut self) {
        self.0.set(AT, SAND);
        let mut actor = tag::Compound(block_actors::header("BrushableBlock", AT));
        let table = "loot_tables/entities/desert_well_brushable_block.json";
        actor
            .0
            .insert("LootTable".into(), block_actors::string(table));
        actor.0.insert("LootTableSeed".into(), block_actors::int(5));
        block_actors::write(self.world(), AT, actor).unwrap();
        self.settle();
    }

    fn progress(&mut self) -> StateValue {
        self.state(AT, "brushed_progress")
    }
}

#[test]
fn a_bookshelf_takes_books_and_gives_them_back() {
    let mut arena = Arena::with("minecraft:chiseled_bookshelf");
    let (shelf, front) = ("minecraft:chiseled_bookshelf", StateValue::Int(3));
    arena.put(AT, shelf, "direction", front);
    assert_eq!(arena.signal(AT), Some(0), "nothing was used yet");
    arena.hold("minecraft:book", 3);
    arena.click_front(AT, 0.1, 0.7);
    arena.click_front(AT, 0.9, 0.2);
    assert_eq!(arena.state(AT, "books_stored"), StateValue::Int(1 + 32));
    assert_eq!(arena.signal(AT), Some(6));
    assert_eq!(arena.held().unwrap().count, 1);
    arena.reload_chunk();
    arena.click_front(AT, 0.1, 0.7);
    assert_eq!(arena.held().unwrap().count, 2);
    assert_eq!(arena.state(AT, "books_stored"), StateValue::Int(32));
    assert_eq!(arena.signal(AT), Some(1));
    arena.break_block(AT);
    let books = arena.dropped_names();
    let books = books.iter().filter(|(item, _)| item == "minecraft:book");
    assert_eq!(books.count(), 1);
}

#[test]
fn a_pot_holds_one_kind_and_drops_it() {
    let mut arena = Arena::with("minecraft:decorated_pot");
    arena.hold("minecraft:stone", 2);
    arena.click(AT, TOP);
    assert_eq!(arena.held().unwrap().count, 1);
    assert_eq!(arena.signal(AT), Some(1));
    arena.0.drain();
    arena.hold("minecraft:diamond", 1);
    arena.click(AT, TOP);
    let packets = arena.0.drain();
    assert_eq!(sounds(&packets, "block.decorated_pot.insert_fail").len(), 1);
    assert_eq!(arena.held().unwrap().count, 1);
    arena.0.put(0, ItemStack::empty());
    arena.break_block(AT);
    let expected = ["decorated_pot", "stone"].map(|item| (format!("minecraft:{item}"), 1));
    assert_eq!(arena.dropped_names(), expected);
}

/// A pot keeps its sherds in the world; a pickaxe gives them back, and one that a
/// client made up of anything else is a plain pot.
#[test]
fn a_pot_shatters_into_its_sherds() {
    const SHERD: &str = "minecraft:angler_pottery_sherd";
    const BRICK: &str = "minecraft:brick";
    for (sides, expected) in [
        ([BRICK, SHERD, BRICK, BRICK], [SHERD, BRICK, BRICK, BRICK]),
        (["minecraft:diamond_block"; 4], [BRICK; 4]),
    ] {
        let mut arena = Arena::with(AIR);
        let pot =
            crate::server::game::world_stack(arena.world(), "minecraft:decorated_pot", 1).unwrap();
        let sides = sides.map(block_actors::string).to_vec();
        let sherds = compound(vec![("sherds", NBTTag::List(tag::List(sides)))]);
        arena.hold_stack(with_item_tag(&pot, sherds));
        arena.click(AT - IVec3::Y, TOP);
        assert_eq!(arena.block(AT), "minecraft:decorated_pot");
        arena.hold("minecraft:diamond_pickaxe", 1);
        arena.break_block(AT);
        let mut dropped = Vec::new();
        for (item, count) in arena.dropped_names() {
            dropped.extend(std::iter::repeat_n(item, usize::from(count)));
        }
        assert_eq!(dropped, expected);
    }
}

#[test]
fn a_brush_frees_what_the_sand_hides_and_wears() {
    let mut arena = Arena::with(AIR);
    arena.bury();
    arena.hold("minecraft:brush", 1);
    // Clicking faster does not brush faster.
    for _ in 0..5 {
        arena.click(AT, TOP);
    }
    assert_eq!(arena.progress(), StateValue::Int(1));
    let actor = block_actors::read(arena.world(), AT).unwrap();
    assert!(actor.0.contains_key("item") && !actor.0.contains_key("LootTable"));
    arena.ticks(5);
    for stroke in 2..=10 {
        assert_eq!(arena.block(AT), SAND, "before stroke {stroke}");
        assert!(arena.dropped_names().is_empty());
        arena.click(AT, TOP);
        if stroke < 10 {
            arena.ticks(9);
        }
    }
    assert_eq!(arena.block(AT), "minecraft:sand");
    assert_eq!(arena.dropped_names().len(), 1);
    assert_eq!(durability_damage(&arena.held().unwrap()), 1);
}

/// Left alone the sand runs back, and the find is still there; broken or fallen it
/// is lost.
#[test]
fn suspicious_sand_covers_its_find_again_and_loses_it_when_broken() {
    let mut arena = Arena::with(AIR);
    arena.bury();
    arena.hold("minecraft:brush", 1);
    arena.click(AT, TOP);
    assert_eq!(arena.progress(), StateValue::Int(1));
    arena.ticks(45);
    assert_eq!(arena.progress(), StateValue::Int(0));
    let actor = block_actors::read(arena.world(), AT).unwrap();
    assert!(actor.0.contains_key("item"));
    arena.break_block(AT);
    assert!(arena.dropped_names().is_empty());

    arena.0.set(AT + IVec3::Y * 2, SAND);
    arena.ticks(40);
    for up in 0..=2 {
        assert_eq!(arena.block(AT + IVec3::Y * up), AIR);
    }
    assert!(arena.dropped_names().is_empty());
}

/// A chunk that goes in the middle of it, or a restart, keeps the strokes, and the
/// sand runs back once it is there again.
#[test]
fn half_brushed_sand_runs_back_after_its_chunk_was_gone() {
    let mut arena = Arena::with(AIR);
    arena.bury();
    arena.hold("minecraft:brush", 1);
    for _ in 0..3 {
        arena.click(AT, TOP);
        arena.ticks(9);
    }
    assert_eq!(arena.progress(), StateValue::Int(2));
    arena
        .world()
        .insert_resource(brushable::Brushing::default());
    arena.reload_chunk();
    arena.ticks(20);
    assert_eq!(arena.progress(), StateValue::Int(2));
    arena.ticks(40);
    assert_eq!(arena.progress(), StateValue::Int(0));
}

/// A table saved without a seed is not the same find every time.
#[test]
fn finds_without_a_seed_differ() {
    let mut arena = Arena::with(AIR);
    let mut finds = std::collections::HashSet::new();
    for _ in 0..20 {
        arena.bury();
        let mut actor = block_actors::read(arena.world(), AT).unwrap();
        actor.0.remove("LootTableSeed");
        block_actors::write(arena.world(), AT, actor).unwrap();
        arena.hold("minecraft:brush", 1);
        arena.click(AT, TOP);
        let mut actor = block_actors::read(arena.world(), AT).unwrap();
        let Some(NBTTag::Compound(mut find)) = actor.0.remove("item") else {
            panic!("a find")
        };
        let Some(NBTTag::String(name)) = find.0.remove("Name") else {
            panic!("a name")
        };
        finds.insert(name.0);
        arena.0.set(AT, AIR);
        arena.settle();
    }
    assert!(finds.len() > 1, "{finds:?}");
}

/// The chance is in the item's own component; an empty composter takes the first
/// one whatever it is.
#[test]
fn items_with_a_compostable_component_compost() {
    for item in ["minecraft:red_shrub", "minecraft:shelf_mushroom"] {
        let mut arena = Arena::with("minecraft:composter");
        arena.hold(item, 2);
        arena.click(AT, TOP);
        let level = arena.state(AT, "composter_fill_level");
        assert_eq!(level, StateValue::Int(1), "{item}");
        assert_eq!(arena.held().unwrap().count, 1);
    }
}
