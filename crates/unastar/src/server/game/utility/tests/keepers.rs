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
    // What BDS sends as a pot takes its first item: the pitch of a pot with one of 64,
    // and dust over its middle.
    let packets = arena.0.drain();
    let heard = sounds(&packets, "block.decorated_pot.insert");
    assert_eq!(heard.len(), 1);
    let plume = packets.iter().find_map(|packet| match packet {
        McpePacketData::LevelEventGenericPacket(event) => Some(event.event_id),
        McpePacketData::LevelSoundEventPacket(sound)
            if sound.sound_event == "block.decorated_pot.insert" =>
        {
            assert_eq!(sound.data, 707);
            let at = &sound.position;
            assert_eq!(
                DVec3::new(at.x.into(), at.y.into(), at.z.into()),
                AT.as_dvec3()
            );
            None
        }
        _ => None,
    });
    assert_eq!(plume, Some(2040));
    assert_eq!(arena.held().unwrap().count, 1);
    assert_eq!(arena.signal(AT), Some(1));
    arena.hold("minecraft:diamond", 1);
    arena.click(AT, TOP);
    let packets = arena.0.drain();
    assert_eq!(sounds(&packets, "block.decorated_pot.insert_fail").len(), 1);
    assert_eq!(arena.held().unwrap().count, 1);
    arena.0.put(0, ItemStack::empty());
    arena.0.drain();
    arena.break_block(AT);
    assert_eq!(sounds(&arena.0.drain(), "break_pot").len(), 1);
    let expected = ["decorated_pot", "stone"].map(|item| (format!("minecraft:{item}"), 1));
    assert_eq!(arena.dropped_names(), expected);
}

/// A survival player that clicks with a block that rules who builds is told so in red, as
/// BDS tells it, and the block stays in its hand.
#[test]
fn a_block_for_world_builders_is_refused_with_a_word() {
    use jolyne::valentine::types::TextPacketBody;
    for (block, line) in [
        ("minecraft:border_block", true),
        ("minecraft:deny", true),
        ("minecraft:command_block", false),
    ] {
        let mut arena = Arena::with(AIR);
        arena.hold(block, 1);
        arena.0.drain();
        arena.click(AT - IVec3::Y, TOP);
        assert_eq!(arena.block(AT), AIR);
        assert_eq!(arena.held().unwrap().count, 1);
        let told = arena.0.drain().into_iter().filter(|packet| {
            matches!(packet, McpePacketData::TextPacket(text)
                if matches!(&text.body, TextPacketBody::MessageOnly(only)
                    if *only.message == *"{\"rawtext\":[{\"text\":\"\u{a7}c\"},{\"translate\":\"item.worldbuilder.block.failed\"}]}\n"))
        });
        assert_eq!(told.count(), usize::from(line), "{block}");
    }
}

/// A click makes the pot wobble before those who see it, once a tick; what is stored
/// stands still.
#[test]
fn a_clicked_pot_wobbles() {
    let how = |packets: &[McpePacketData]| -> Vec<u8> {
        (packets.iter())
            .filter_map(|packet| {
                let McpePacketData::BlockActorDataPacket(data) = packet else {
                    return None;
                };
                let NBTTag::Compound(actor) = actor_tag(data) else {
                    return None;
                };
                match actor.0.get("animation") {
                    Some(NBTTag::Byte(how)) => Some(how.0),
                    _ => None,
                }
            })
            .collect()
    };
    let mut arena = Arena::with("minecraft:decorated_pot");
    arena.0.drain();
    for (item, wobble) in [("minecraft:stone", 1), ("minecraft:diamond", 2)] {
        arena.hold(item, 5);
        arena.click(AT, TOP);
        assert_eq!(how(&arena.0.drain()), [wobble], "{item}");
        let stored = block_actors::read(arena.world(), AT).unwrap();
        let still = stored.0.get("animation");
        assert!(matches!(still, None | Some(NBTTag::Byte(tag::Byte(0)))));
    }
    for _ in 0..20 {
        arena.send_click(AT, TOP);
    }
    arena.ticks(1);
    assert_eq!(how(&arena.0.drain()), [2]);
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
        arena.0.drain();
        arena.break_block(AT);
        assert_eq!(sounds(&arena.0.drain(), "shatter_pot").len(), 1);
        let mut dropped = Vec::new();
        for (item, count) in arena.dropped_names() {
            dropped.extend(std::iter::repeat_n(item, usize::from(count)));
        }
        assert_eq!(dropped, expected);
    }
}

/// A plant taken out of a flower pot and the candle of an eaten cake name their block,
/// as any other stack of theirs.
#[test]
fn what_a_pot_and_a_cake_give_back_names_its_block() {
    let block = |arena: &mut Arena, item: &str| {
        let stack = crate::server::game::world_stack(arena.world(), item, 1).unwrap();
        assert_ne!(stack.runtime_id, 0);
        stack.runtime_id
    };
    let mut arena = Arena::with("minecraft:flower_pot");
    arena.hold("minecraft:poppy", 1);
    arena.click(AT, TOP);
    assert!(arena.held().is_none());
    arena.click(AT, TOP);
    let poppy = arena.held().unwrap();
    assert_eq!(poppy.item_id(), "minecraft:poppy");
    assert_eq!(poppy.runtime_id, block(&mut arena, "minecraft:poppy"));

    let mut arena = Arena::with("minecraft:candle_cake");
    // A full player eats no cake.
    let player = arena.0.player;
    let hungry = crate::entity::components::Hunger {
        food_level: 10,
        ..Default::default()
    };
    arena.world().entity_mut(player).insert(hungry);
    arena.click(AT, TOP);
    let dropped = arena.dropped();
    let [(candle, _)] = &dropped[..] else {
        panic!("{dropped:?}");
    };
    assert_eq!(candle.item_id(), "minecraft:candle");
    assert_eq!(candle.runtime_id, block(&mut arena, "minecraft:candle"));
}

#[test]
fn frog_spawn_is_heard_as_it_breaks() {
    let mut arena = Arena::with(AIR);
    arena.0.set(AT, "minecraft:frog_spawn");
    arena.0.drain();
    arena.break_block(AT);
    let packets = arena.0.drain();
    assert_eq!(sounds(&packets, "block.frog_spawn.break").len(), 1);
}

/// Turtle eggs that a player sets down on sand glitter at the corner of their block, and
/// on stone they do not.
#[test]
fn turtle_eggs_glitter_on_sand() {
    for (ground, glitters) in [("minecraft:sand", true), ("minecraft:stone", false)] {
        let mut arena = Arena::with(AIR);
        arena.0.set(AT - IVec3::Y * 2, "minecraft:stone");
        arena.0.set(AT - IVec3::Y, ground);
        arena.hold("minecraft:turtle_egg", 1);
        arena.0.drain();
        arena.click(AT - IVec3::Y, TOP);
        assert_eq!(arena.block(AT), "minecraft:turtle_egg");
        let shown: Vec<_> = arena
            .0
            .drain()
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::LevelEventPacket(event) if event.event_id == 2034 => {
                    let at = event.position;
                    Some((
                        DVec3::new(at.x.into(), at.y.into(), at.z.into()),
                        event.data,
                    ))
                }
                _ => None,
            })
            .collect();
        let world = arena.world();
        let eggs = at(world, AT).unwrap().1;
        let data = crate::server::game::types::block_network_ids(world).to_wire(eggs) as i32;
        let expected = glitters.then_some((AT.as_dvec3(), data));
        assert_eq!(shown, Vec::from_iter(expected), "{ground}");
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

/// A pot takes one kind from any side and a composter only from above; each gives
/// what it has to a hopper below, one at a time, and neither when that is full.
#[test]
fn hoppers_fill_and_empty_pots_and_composters() {
    use crate::server::game::utility::{emptied, fed};
    let one = |arena: &mut Arena, item: &str| {
        crate::server::game::world_stack(arena.world(), item, 5).unwrap()
    };
    let mut arena = Arena::with("minecraft:decorated_pot");
    let (stone, dirt) = (
        one(&mut arena, "minecraft:stone"),
        one(&mut arena, "minecraft:dirt"),
    );
    for from_above in [true, false] {
        assert_eq!(fed(arena.world(), AT, &stone, from_above), Some(true));
    }
    assert_eq!(fed(arena.world(), AT, &dirt, true), Some(false));
    assert_eq!(emptied(arena.world(), AT, |_| false), Some(false));
    for left in [Some(1), None] {
        let took = emptied(arena.world(), AT, |held| {
            held.item_id() == "minecraft:stone"
        });
        assert_eq!(took, Some(true));
        let held = pot::held(arena.world(), AT).map(|held| held.count);
        assert_eq!(held, left);
    }
    assert_eq!(emptied(arena.world(), AT, |_| true), Some(false));

    let mut arena = Arena::with("minecraft:composter");
    let seeds = one(&mut arena, "minecraft:wheat_seeds");
    assert_eq!(fed(arena.world(), AT, &stone, true), Some(false));
    assert_eq!(fed(arena.world(), AT, &seeds, false), Some(false));
    assert_eq!(emptied(arena.world(), AT, |_| true), Some(false));
    for _ in 0..1_000 {
        if fed(arena.world(), AT, &seeds, true) == Some(false) {
            break;
        }
    }
    let level = |arena: &mut Arena| arena.state(AT, "composter_fill_level");
    assert_eq!(level(&mut arena), StateValue::Int(7), "it rots first");
    assert_eq!(emptied(arena.world(), AT, |_| true), Some(false));
    arena.ticks(21);
    assert_eq!(level(&mut arena), StateValue::Int(8));
    assert_eq!(emptied(arena.world(), AT, |_| false), Some(false));
    let meal = |stack: &ItemStack| stack.item_id() == "minecraft:bone_meal" && stack.count == 1;
    assert_eq!(emptied(arena.world(), AT, meal), Some(true));
    assert_eq!(level(&mut arena), StateValue::Int(0));

    let mut arena = Arena::with("minecraft:stone");
    assert_eq!(fed(arena.world(), AT, &stone, true), None);
    assert_eq!(emptied(arena.world(), AT, |_| true), None);
}

/// The dragon's head moves its jaw while it has power.
#[test]
fn a_powered_dragon_head_moves() {
    let mut arena = Arena::with("minecraft:dragon_head");
    let moves = |arena: &mut Arena| {
        let actor = block_actors::read(arena.world(), AT)?;
        match actor.0.get("DoingAnimation") {
            Some(NBTTag::Byte(moves)) => Some(moves.0),
            _ => None,
        }
    };
    arena.0.set(AT - IVec3::X, "minecraft:redstone_block");
    arena.ticks(4);
    assert_eq!(moves(&mut arena), Some(1));
    arena.0.set(AT - IVec3::X, AIR);
    arena.ticks(4);
    assert_eq!(moves(&mut arena), Some(0));
}

/// Compost that was saved before it was ready becomes bone meal all the same.
#[test]
fn compost_ripens_after_its_chunk_loaded() {
    let level = "composter_fill_level";
    let mut arena = Arena::with(AIR);
    arena.put(AT, "minecraft:composter", level, StateValue::Int(7));
    arena.reload_chunk();
    arena.ticks(22);
    assert_eq!(arena.state(AT, level), StateValue::Int(8));

    // A hopper that finds one waiting starts it too.
    arena.put(AT, "minecraft:composter", level, StateValue::Int(7));
    let seeds =
        crate::server::game::world_stack(arena.world(), "minecraft:wheat_seeds", 1).unwrap();
    let fed = crate::server::game::utility::fed(arena.world(), AT, &seeds, true);
    assert_eq!(fed, Some(false));
    arena.ticks(22);
    assert_eq!(arena.state(AT, level), StateValue::Int(8));
}

/// An item this server does not know falls out of its block like those beside it.
#[test]
fn an_unknown_item_falls_out_with_the_others() {
    for (block, item) in [
        ("minecraft:oak_shelf", "minecraft:diamond"),
        ("minecraft:chiseled_bookshelf", "minecraft:book"),
    ] {
        let mut arena = Arena::with(block);
        let known = crate::server::game::world_stack(arena.world(), item, 1).unwrap();
        let known = crate::block_entity::item_to_nbt(&known);
        let mut unknown = known.clone();
        let name = block_actors::string("addon:gem");
        unknown.0.insert("Name".to_owned(), name);
        let mut actor = block_actors::default_compound(block, AT).unwrap();
        let items = [unknown, known].map(NBTTag::Compound).to_vec();
        let items = NBTTag::List(tag::List(items));
        actor.0.insert("Items".to_owned(), items);
        block_actors::write(arena.world(), AT, actor).unwrap();
        arena.break_block(AT);
        let dropped = arena.dropped_names();
        for name in [item, "addon:gem"] {
            let one = (name.to_owned(), 1);
            assert!(dropped.contains(&one), "{block}: {dropped:?}");
        }
    }
}
