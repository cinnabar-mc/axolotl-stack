//! Bees in their hives. What a harvest gives is in the capture
//! (`utility_blocks_answer_like_bds`), how long they stay is measured on BDS
//! 1.26.71 (`bees_stay_as_long_as_on_bds`).

use super::*;
use crate::entity::components::{Health, PhysicsBody, Position};
use crate::entity::mob::components::{GoHomeGoal, Home, PanicGoal};
use crate::entity::mob::persistence::MobUniqueId;
use crate::entity::mob::state::{AttackTarget, BreedCooldown};
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::item::enchant::with_enchantments;
use crate::world::ecs::ChunkStateFlags;
use crate::world::rules::{Difficulty, GameRules};
use unastar_data::game_rules::GameRuleValue;
use unastar_rules::ids::Enchantment;

const HIVE: &str = "minecraft:beehive";
const NEST: &str = "minecraft:bee_nest";
const MORNING: i64 = 1_000;

/// A survival player beside an empty hive at [`AT`] with `honey`, in the
/// morning. The player outlives any sting, no monster comes by night, and no
/// rain sets in to keep the bees indoors.
fn hive(honey: i32) -> Arena {
    let mut arena = Arena(Replay::with_difficulty(Difficulty::Normal));
    crate::world::clock::set_time(arena.world(), MORNING);
    let mut rules = arena.world().resource_mut::<GameRules>();
    rules.do_mob_spawning = false;
    rules
        .set_value("doWeatherCycle", GameRuleValue::Bool(false))
        .unwrap();
    let player = arena.0.player;
    *arena.world().get_mut::<Health>(player).unwrap() = Health::new(10_000.0);
    arena.put(AT, HIVE, "honey_level", StateValue::Int(honey));
    arena
}

/// Every bee in the world.
fn bees(arena: &mut Arena) -> Vec<Entity> {
    let world = arena.world();
    world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .filter(|(_, kind)| &*kind.0.identifier == "minecraft:bee")
        .map(|(bee, _)| bee)
        .collect()
}

/// A grown bee beside the hive.
fn bee(arena: &mut Arena) -> Entity {
    let feet = DVec3::new(2.5, -58.0, 2.5);
    let world = arena.world();
    loop {
        let bee = spawn_mob(world, "minecraft:bee", feet, 0.0, SpawnCause::Spawned).unwrap();
        crate::entity::definition::apply_pending_definitions(world);
        let grown = world.get::<PhysicsBody>(bee).unwrap().width > 0.5;
        if grown {
            return bee;
        }
        world.despawn(bee);
    }
}

/// `count` bees go into the hive at [`AT`].
fn move_in(arena: &mut Arena, count: usize) {
    for _ in 0..count {
        let bee = bee(arena);
        bee_returned(arena.world(), bee, AT);
    }
    assert_eq!(bees(arena).len(), 0, "they are indoors");
}

/// The `Occupants` in `compound`.
fn occupants(compound: &tag::Compound) -> Vec<tag::Compound> {
    match compound.0.get("Occupants") {
        Some(NBTTag::List(list)) => list
            .0
            .iter()
            .map(|entry| match entry {
                NBTTag::Compound(entry) => entry.clone(),
                other => panic!("an occupant is a compound, not {other:?}"),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The bees in the block actor at `pos`.
fn residents(arena: &mut Arena, pos: IVec3) -> Vec<tag::Compound> {
    block_actors::read(arena.world(), pos)
        .map(|actor| occupants(&actor))
        .unwrap_or_default()
}

/// Tick until `done`, at most `ticks` times; how long it took.
fn until(
    arena: &mut Arena,
    ticks: usize,
    mut done: impl FnMut(&mut Arena) -> bool,
) -> Option<usize> {
    (0..ticks).find(|_| {
        arena.ticks(1);
        done(arena)
    })
}

/// A bee with nectar flies home, goes in and is kept in the block actor as the
/// level format describes it. After its two minutes it comes out, leaves a
/// level of honey and still knows its home.
#[test]
fn a_bee_brings_honey_home_and_comes_out_again() {
    let mut arena = hive(0);
    let bee = bee(&mut arena);
    let home = Home(AT.as_dvec3() + DVec3::new(0.5, 0.0, 0.5));
    let event = crate::entity::mob::components::SelfEvent("collected_nectar".into());
    let world = arena.world();
    world.entity_mut(bee).insert(home);
    crate::entity::mob::events::fire_named(world, bee, &event, None, "test");
    // It bred a moment ago, and must wait for it indoors as well.
    let bred = world.resource::<crate::ecs::TickCounter>().current + 6_000;
    world
        .entity_mut(bee)
        .insert(BreedCooldown { until_tick: bred });
    let indoors = until(&mut arena, 600, |arena| bees(arena).is_empty());
    assert!(indoors.is_some(), "the bee did not go home");

    let [resident] = &residents(&mut arena, AT)[..] else {
        panic!("one bee lives in the hive");
    };
    let name = NBTTag::String(tag::String("minecraft:bee<>".to_owned()));
    assert_eq!(resident.0.get("ActorIdentifier"), Some(&name));
    let Some(NBTTag::Int(stay)) = resident.0.get("TicksLeftToStay") else {
        panic!("no stay in {resident:?}");
    };
    assert!((2_300..=2_400).contains(&stay.0), "{}", stay.0);
    let Some(NBTTag::Compound(record)) = resident.0.get("SaveData") else {
        panic!("no record in {resident:?}");
    };
    assert!(record.0.contains_key("definitions") && record.0.contains_key("UniqueID"));

    let out = until(&mut arena, 2_700, |arena| !bees(arena).is_empty());
    assert!(out.is_some_and(|ticks| ticks >= 2_300), "out after {out:?}");
    // Once in a hundred times it is two levels.
    let honey = arena.state(AT, "honey_level");
    assert!(matches!(honey, StateValue::Int(1 | 2)), "{honey:?}");
    assert!(residents(&mut arena, AT).is_empty());
    let [bee] = bees(&mut arena)[..] else {
        panic!("one bee came out");
    };
    arena.ticks(2);
    let world = arena.world();
    assert_eq!(world.get::<Home>(bee), Some(&home));
    assert!(world.get::<GoHomeGoal>(bee).is_none(), "its nectar is gone");
    let now = world.resource::<crate::ecs::TickCounter>().current;
    let cooldown = world.get::<BreedCooldown>(bee).unwrap();
    assert!((5_000..6_000).contains(&(cooldown.until_tick - now)));
}

/// The running stay is written now and then, not every tick, and never once it
/// is over: bees that sleep through the night leave their chunk alone, or every
/// autosave would write it.
#[test]
fn sleeping_bees_do_not_dirty_their_chunk() {
    let mut arena = hive(0);
    crate::world::clock::set_time(arena.world(), 14_000);
    move_in(&mut arena, 1);
    let chunk = block_actors::chunk_entity(arena.world(), AT).unwrap();
    let written = |arena: &mut Arena| {
        let world = arena.world();
        let mut flags = world.get_mut::<ChunkStateFlags>(chunk).unwrap();
        let dirty = flags.is_dirty();
        flags.clear_dirty();
        dirty
    };
    let stay = |arena: &mut Arena| match residents(arena, AT)[0].0.get("TicksLeftToStay") {
        Some(NBTTag::Int(left)) => left.0,
        other => panic!("stay {other:?}"),
    };
    written(&mut arena);
    let mut writes = 0;
    for _ in 0..1_300 {
        arena.ticks(1);
        writes += u32::from(written(&mut arena));
    }
    assert!((1..=2).contains(&writes), "{writes} writes in one stay");
    assert_eq!(stay(&mut arena), 0);
    for _ in 0..1_300 {
        arena.ticks(1);
        assert!(!written(&mut arena), "nothing changed");
    }
}

/// The hives of a big farm are not all written in the same tick.
#[test]
fn hives_are_written_apart() {
    let mut in_a_tick = std::collections::HashMap::<u64, u32>::new();
    for x in 0..20 {
        for y in 0..5 {
            for z in 0..10 {
                *in_a_tick
                    .entry(beehive::phase(IVec3::new(x, y + 64, z)))
                    .or_default() += 1;
            }
        }
    }
    let most = in_a_tick.values().max().unwrap();
    assert!(*most <= 20, "{most} of 1000 hives in one tick");
}

#[derive(serde::Deserialize)]
struct Measured {
    bees: MeasuredBees,
}

#[derive(serde::Deserialize)]
struct MeasuredBees {
    /// Ticks from going in to coming out, in order.
    stays: std::collections::BTreeMap<String, Vec<usize>>,
    #[serde(rename = "comes out at")]
    exits: Vec<[f64; 3]>,
    /// Whether a bee beside a hive minded who broke it.
    #[serde(rename = "angry when broken by")]
    angry: std::collections::BTreeMap<String, bool>,
}

/// A bee beside a hive minds that a player breaks it, not that a command does.
#[test]
fn only_players_anger_bees_by_breaking_a_hive() {
    let on_bds: Measured = serde_json::from_str(include_str!(
        "../../../../entity/mob/testdata/bds-1.26.71-flyers.json"
    ))
    .expect("the flyers of BDS");
    assert!(!on_bds.bees.angry["an explosion"]);
    for (who, angry) in [("the player", true), ("a command", false)] {
        assert_eq!(on_bds.bees.angry[who], angry, "{who}");
        let mut arena = hive(0);
        let outside = bee(&mut arena);
        if angry {
            arena.break_block(AT);
        } else {
            crate::server::game::blocks::destroy_block(arena.world(), AT);
        }
        let minds = until(&mut arena, 200, |arena| {
            arena.world().get::<AttackTarget>(outside).is_some()
        });
        assert_eq!(minds.is_some(), angry, "{who}");
    }
}

/// A bee is in for 600 ticks and comes out by chance soon after, in the middle
/// of the cell before the hive, as on BDS 1.26.71.
#[test]
fn bees_stay_as_long_as_on_bds() {
    let on_bds: Measured = serde_json::from_str(include_str!(
        "../../../../entity/mob/testdata/bds-1.26.71-flyers.json"
    ))
    .expect("the flyers of BDS");
    let average = |stays: &[usize]| stays.iter().sum::<usize>() as f64 / stays.len() as f64;
    let idle = &on_bds.bees.stays["none"];
    assert!(idle.len() >= 30 && idle[0] >= 600);
    let nectar = &on_bds.bees.stays["nectar"];
    assert!(nectar.iter().all(|stay| *stay >= 2_400));
    let mut arena = hive(0);
    let mut stays = Vec::new();
    for _ in 0..40 {
        crate::world::clock::set_time(arena.world(), MORNING);
        move_in(&mut arena, 1);
        let out = until(&mut arena, 1_000, |arena| !bees(arena).is_empty());
        stays.push(out.expect("it comes out") + 1);
        let bee = bees(&mut arena)[0];
        let feet = arena.world().get::<Position>(bee).unwrap().0;
        // The hive of the recording is at (12, 1, 8) and faces west, ours south.
        let [x, y, z] = on_bds.bees.exits[0];
        let before = DVec3::new(x - 11.0, y - 1.0, z - 8.0);
        let ours = feet - (AT + IVec3::Z).as_dvec3();
        assert!(ours.distance(before) < 0.2, "{ours}, on BDS {before}");
        arena.world().despawn(bee);
    }
    assert!(stays.iter().all(|stay| *stay >= 600), "{stays:?}");
    let gap = average(&stays) - average(idle);
    assert!(gap.abs() < 9.0, "{} and {}", average(&stays), average(idle));
}

/// Three bees fill a hive; a fourth stays out, and no bee is lost or doubled.
#[test]
fn a_hive_holds_three_bees() {
    let mut arena = hive(0);
    move_in(&mut arena, 3);
    let fourth = bee(&mut arena);
    bee_returned(arena.world(), fourth, AT);
    assert_eq!(bees(&mut arena), [fourth]);
    assert_eq!(residents(&mut arena, AT).len(), 3);
    // A bee that is indoors cannot come home again, nor to a block that is no
    // hive.
    bee_returned(arena.world(), fourth, AT - IVec3::Y);
    assert_eq!(bees(&mut arena), [fourth]);
}

/// Bees sleep through the night and come out one after the other by day.
#[test]
fn bees_stay_in_at_night() {
    let mut arena = hive(0);
    move_in(&mut arena, 3);
    crate::world::clock::set_time(arena.world(), 14_000);
    arena.ticks(700);
    assert_eq!(bees(&mut arena).len(), 0);
    crate::world::clock::set_time(arena.world(), MORNING);
    let out = until(&mut arena, 400, |arena| bees(arena).len() == 3);
    assert!(out.is_some(), "{} came out", bees(&mut arena).len());
}

/// Shears take the honey and let every bee out, angry at the player; over a lit
/// campfire they stay in and calm, over one that is out they do not.
#[test]
fn a_harvest_angers_the_hive_unless_it_is_smoked() {
    for (campfire, extinguished, angry) in [(false, 0, true), (true, 0, false), (true, 1, true)] {
        let mut arena = hive(5);
        let above = AT + IVec3::Y * 2;
        arena.0.set(AT, "minecraft:air");
        if campfire {
            let state = StateValue::Byte(extinguished);
            arena.put(AT, "minecraft:campfire", "extinguished", state);
        }
        arena.put(above, HIVE, "honey_level", StateValue::Int(5));
        for _ in 0..3 {
            let bee = bee(&mut arena);
            bee_returned(arena.world(), bee, above);
        }
        arena.hold("minecraft:shears", 1);
        arena.click(above, EAST);
        let name = format!("campfire {campfire}, extinguished {extinguished}");
        assert_eq!(arena.state(above, "honey_level"), StateValue::Int(0));
        let combs = ("minecraft:honeycomb".to_owned(), 1);
        assert_eq!(arena.dropped_names(), vec![combs; 3], "{name}");
        let out = if angry { 3 } else { 0 };
        assert_eq!(bees(&mut arena).len(), out, "{name}");
        assert_eq!(residents(&mut arena, above).len(), 3 - out, "{name}");
        if angry {
            let player = arena.0.player;
            let hunting = until(&mut arena, 200, |arena| {
                let hive = bees(arena);
                let world = arena.world();
                hive.iter().any(|bee| {
                    world
                        .get::<AttackTarget>(*bee)
                        .is_some_and(|t| t.0 == player)
                })
            });
            assert!(hunting.is_some(), "{name}: no bee is after the player");
        }
    }
}

/// Broken by hand a hive drops without its bees: they come out, none stays in
/// the item as well, and a bee outside that sees it is angry too
/// (`block_sensor`).
#[test]
fn a_broken_hive_lets_its_bees_out() {
    let mut arena = hive(0);
    move_in(&mut arena, 2);
    let outside = bee(&mut arena);
    arena.break_block(AT);
    let [(item, _)] = &arena.dropped()[..] else {
        panic!("one hive dropped");
    };
    assert_eq!(item.item_id(), HIVE);
    assert!(item_tag(item).is_none_or(|tag| occupants(&tag).is_empty()));
    assert_eq!(bees(&mut arena).len(), 3);
    let player = arena.0.player;
    let hunting = until(&mut arena, 200, |arena| {
        let target = arena.world().get::<AttackTarget>(outside);
        target.is_some_and(|target| target.0 == player)
    });
    assert!(hunting.is_some(), "the bee outside did not mind");
}

/// Broken with silk touch the hive drops with its bees, which angers no one,
/// and they live on where it is placed.
#[test]
fn silk_touch_takes_a_hive_with_its_bees() {
    let mut arena = hive(0);
    move_in(&mut arena, 2);
    let outside = bee(&mut arena);
    let axe = crate::server::game::world_stack(arena.world(), "minecraft:iron_axe", 1).unwrap();
    arena.hold_stack(with_enchantments(&axe, [(Enchantment::SilkTouch, 1)]));
    arena.break_block(AT);
    assert_eq!(bees(&mut arena), [outside]);
    let [(item, _)] = &arena.dropped()[..] else {
        panic!("one hive dropped");
    };
    assert_eq!(item.item_id(), HIVE);
    assert_eq!(occupants(&item_tag(item).unwrap()).len(), 2);
    arena.ticks(60);
    assert!(arena.world().get::<AttackTarget>(outside).is_none());

    let item = item.clone();
    arena.hold_stack(item);
    arena.click(AT - IVec3::Y, TOP);
    let (block, _) = at(arena.world(), AT).unwrap();
    assert_eq!(block.string_id, HIVE);
    assert_eq!(residents(&mut arena, AT).len(), 2);
    arena.world().despawn(outside);
    let out = until(&mut arena, 1_000, |arena| bees(arena).len() == 2);
    assert!(out.is_some(), "they moved in and stayed for good");
}

/// Fire beside a hive drives its bees out, who flee.
#[test]
fn fire_beside_a_hive_drives_the_bees_out() {
    let mut arena = hive(0);
    // Or it may burn the hive, whose bees are angry then and do not flee.
    let off = unastar_data::game_rules::GameRuleValue::Bool(false);
    let mut rules = arena.world().resource_mut::<GameRules>();
    rules.set_value("doFireTick", off).unwrap();
    move_in(&mut arena, 2);
    arena
        .0
        .set(AT + IVec3::new(1, -1, 0), "minecraft:netherrack");
    arena.0.set(AT + IVec3::X, "minecraft:fire");
    let out = until(&mut arena, 30, |arena| bees(arena).len() == 2);
    assert!(out.is_some());
    // The first may be done with it when the second comes out.
    let flees = until(&mut arena, 5, |arena| {
        let bees = bees(arena);
        let mut bees = bees.iter();
        bees.any(|&bee| arena.world().get::<PanicGoal>(bee).is_some())
    });
    assert!(flees.is_some());
}

/// A nest the world generator left without an actor has bees once its chunk
/// loads; a hive has not, nor a nest a command set.
#[test]
fn only_a_generated_nest_comes_with_bees() {
    let mut arena = hive(0);
    let set = AT + IVec3::new(0, 0, 2);
    arena.0.set(set, NEST);
    arena.settle();
    let generated = AT + IVec3::new(0, 0, 3);
    let made = AT + IVec3::new(0, 0, -3);
    for (pos, block) in [(generated, NEST), (made, HIVE)] {
        let state = BlockRegistry::vanilla()
            .default_state_id_by_name(block)
            .unwrap();
        let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
        let world = arena.world();
        let chunk = block_actors::chunk_entity(world, pos).unwrap();
        let mut data = world.entity_mut(chunk).take::<ChunkData>().unwrap();
        data.inner.set_block(x, y, z, state);
        world.entity_mut(chunk).insert(data);
    }
    arena.ticks(1);
    assert_eq!(residents(&mut arena, generated).len(), 3);
    for empty in [made, set, AT] {
        assert_eq!(residents(&mut arena, empty).len(), 0, "{empty}");
    }
    let out = until(&mut arena, 700, |arena| bees(arena).len() == 3);
    assert!(out.is_some(), "the nest's bees never came out");
}

/// The bees indoors are part of the chunk: they are there after a restart, and
/// come out under an id of their own.
#[test]
fn bees_outlive_a_restart_indoors() {
    let mut arena = hive(0);
    move_in(&mut arena, 2);
    // All a new server knows is the chunk.
    arena.world().remove_resource::<beehive::Hives>();
    arena.reload_chunk();
    let out = until(&mut arena, 1_000, |arena| bees(arena).len() == 2);
    assert!(out.is_some());
    let [one, other] = bees(&mut arena)[..] else {
        panic!("two bees");
    };
    let world = arena.world();
    let id = |bee| world.get::<MobUniqueId>(bee).unwrap().0;
    assert_ne!(id(one), id(other));
}

/// What an item says lives in it is read as bees only, at most three.
#[test]
fn a_made_up_hive_item_holds_three_bees_at_most() {
    let mut arena = hive(0);
    arena.0.set(AT, "minecraft:air");
    let occupant = |name: &str| {
        NBTTag::Compound(compound(vec![
            ("ActorIdentifier", block_actors::string(name)),
            ("TicksLeftToStay", block_actors::int(i32::MAX)),
        ]))
    };
    let mut entries = vec![occupant("minecraft:ender_dragon")];
    entries.extend((0..50).map(|_| occupant("minecraft:bee<minecraft:spawn_adult>")));
    let tag = compound(vec![("Occupants", NBTTag::List(tag::List(entries)))]);
    let stack = crate::server::game::world_stack(arena.world(), HIVE, 1).unwrap();
    arena.hold_stack(with_item_tag(&stack, tag));
    arena.click(AT - IVec3::Y, TOP);
    let living = residents(&mut arena, AT);
    assert_eq!(living.len(), 3);
    for bee in living {
        let Some(NBTTag::Int(stay)) = bee.0.get("TicksLeftToStay") else {
            panic!("no stay in {bee:?}");
        };
        assert!(stay.0 <= 2_400, "{}", stay.0);
    }
}
