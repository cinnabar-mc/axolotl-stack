//! Where in a tick each kind of work is done, against the BDS 1.26.51 recordings
//! `technical/order.json`, `order_redstone.json` and `order_campfire.json`. There
//! instruments at different points of the tick noted when each first saw a change: the
//! command block of a later chunk sees what a chunk did, a tick function sees all that
//! happened in the tick. The scenes are those of
//! `tools/bds-sweep/technical/scenarios/`.

use std::collections::BTreeMap;

use super::machines::{Offset, Scene, cases};
use super::*;
use crate::entity::components::{DroppedItem, FallingBlock, ItemEntityStack};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::server::game::utility::campfire;
use crate::server::game::world_stack;

/// The scenes lie in chunk (0, 0), on a floor of stone.
const FLOOR: i32 = 69;

fn at([x, y, z]: Offset) -> IVec3 {
    IVec3::new(x, FLOOR + 1 + y, z)
}

/// The state of `minecraft:<name>` with `states`.
fn state(name: &str, states: &[(&str, StateValue)]) -> u32 {
    let entry = BlockRegistry::vanilla()
        .get_by_name(&format!("minecraft:{name}"))
        .unwrap();
    states
        .iter()
        .fold(entry.default_state_id, |state, (property, value)| {
            entry.with_state_value(state, property, *value).unwrap()
        })
}

fn put(world: &mut World, spot: Offset, state: u32) {
    set_block(world, at(spot), state, false);
}

/// Whether `minecraft:<name>`, with `is` if given, stands at `spot`.
fn stands(world: &World, spot: Offset, name: &str, is: Option<(&str, StateValue)>) -> bool {
    let found = world.block_at(at(spot)).unwrap();
    let entry = world.registry().get_by_runtime_id(found).unwrap();
    entry.string_id.strip_prefix("minecraft:") == Some(name)
        && is.is_none_or(|(property, value)| entry.state_value(found, property) == Some(value))
}

fn on_a_floor(seed: u64) -> Scene {
    let mut scene = Scene::new(seed);
    for x in 0..16 {
        for z in 0..16 {
            put(scene.world(), [x, -1, z], state("stone", &[]));
        }
    }
    scene
}

/// For each change of a recording: the tick it was made in, and whether in the turn of
/// its chunk. A change made there is seen by the next chunk in the same tick, one of
/// the entities only by the tick function.
fn recorded(file: &str) -> BTreeMap<String, (u64, bool)> {
    let mut seen: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    for row in cases(file)[file]["rows"].as_array().unwrap() {
        let mut words = row[1].as_str().unwrap().split(' ');
        if let (Some(what), Some(who), None, Some(tick)) =
            (words.next(), words.next(), words.next(), row[2].as_u64())
        {
            let seen = seen.entry(what.to_owned()).or_default();
            seen.insert(who.to_owned(), tick);
        }
    }
    seen.into_iter()
        .map(|(what, seen)| {
            let made = seen["function"];
            // The script looks before anything happens.
            assert_eq!(seen["script"], made + 1, "{what}");
            (what, (made, seen["block_east"] == made))
        })
        .collect()
}

const WEST: (&str, StateValue) = ("minecraft:cardinal_direction", StateValue::Str("west"));

/// What stands in the scene of `order.js` before tick 4.
fn build_order(world: &mut World) {
    put(
        world,
        [6, 0, 1],
        state(
            "unpowered_repeater",
            &[WEST, ("repeater_delay", StateValue::Int(1))],
        ),
    );
    put(world, [7, 0, 1], state("redstone_lamp", &[]));
    let up = [("facing_direction", StateValue::Int(1))];
    put(world, [1, 0, 4], state("piston", &up));
    put(world, [1, 1, 4], state("stone", &[]));
    put(world, [4, 0, 4], state("furnace", &[]));
    for x in 9..=12 {
        for z in 3..=5 {
            put(world, [x, 0, z], state("glass", &[]));
        }
    }
    put(world, [10, 0, 4], state("air", &[]));
    put(world, [11, 0, 4], state("air", &[]));
    put(world, [9, 0, 8], state("dispenser", &up));
    give(world, [9, 0, 8], 0, "stone", 5);
    put(world, [9, 0, 11], state("chest", &[]));
    put(world, [10, 0, 11], state("unpowered_comparator", &[WEST]));
}

fn give(world: &mut World, spot: Offset, slot: usize, item: &str, count: u8) {
    let stack = world_stack(world, &format!("minecraft:{item}"), count).unwrap();
    assert!(containers::command_set_container_slot(
        world,
        at(spot),
        slot,
        stack
    ));
}

/// What happens in tick 4 of that scene.
fn start_order(world: &mut World) {
    put(world, [1, 0, 1], state("tube_coral_block", &[]));
    put(world, [3, 5, 1], state("sand", &[]));
    put(world, [5, 0, 1], state("redstone_block", &[]));
    put(world, [0, 0, 4], state("redstone_block", &[]));
    give(world, [4, 0, 4], 0, "raw_iron", 1);
    give(world, [4, 0, 4], 1, "coal", 1);
    put(world, [10, 0, 4], state("water", &[]));
    put(world, [10, 1, 4], state("glass", &[]));
    put(world, [8, 0, 8], state("redstone_block", &[]));
    give(world, [9, 0, 11], 0, "stone", 64);
}

/// Whether `what` of that scene has happened.
fn happened(world: &mut World, what: &str) -> bool {
    match what {
        "coral" => stands(world, [1, 0, 1], "dead_tube_coral_block", None),
        "sand" => stands(world, [3, 5, 1], "air", None),
        "landed" => stands(world, [3, 0, 1], "sand", None),
        "lamp" => stands(world, [7, 0, 1], "lit_redstone_lamp", None),
        "left" => !stands(world, [1, 1, 4], "stone", None),
        "pushed" => stands(world, [1, 2, 4], "stone", None),
        "furnace" => stands(world, [4, 0, 4], "lit_furnace", None),
        "water" => !stands(world, [11, 0, 4], "air", None),
        "comparator" => stands(world, [10, 0, 11], "powered_comparator", None),
        "shot" => {
            let mut items = world.query_filtered::<(), With<DroppedItem>>();
            items.iter(world).next().is_some()
        }
        other => panic!("{other}"),
    }
}

/// Everything blocks do is done in the turn of their chunk, in the tick BDS does it in;
/// entities have no part in it.
#[test]
fn the_work_of_blocks_is_done_in_the_turn_of_their_chunk_as_on_bds() {
    let bds = recorded("order");
    let blocks = [
        "coral",
        "sand",
        "lamp",
        "left",
        "pushed",
        "furnace",
        "water",
        "comparator",
        "shot",
    ];
    let mut scene = on_a_floor(1);
    build_order(scene.world());
    scene.settle();
    let mut ours: BTreeMap<&str, u64> = BTreeMap::new();
    for tick in 0..60 {
        if tick == 4 {
            start_order(scene.world());
        }
        scene.do_blocks();
        for what in blocks {
            if tick >= 4 && !ours.contains_key(what) && happened(scene.world(), what) {
                ours.insert(what, tick);
            }
        }
        scene.decide();
    }
    for what in blocks {
        let (tick, in_turn) = bds[what];
        assert!(in_turn, "{what}");
        assert_eq!(ours.get(what), Some(&tick), "{what}");
    }
}

/// Falling sand lands with the entities, after the turns of all chunks, in the tick BDS
/// lands it in: the whole server ticks here.
#[test]
fn sand_lands_with_the_entities_as_on_bds() {
    let bds = recorded("order");
    assert!(!bds["landed"].1);
    let mut scene = on_a_floor(1);
    for _ in 0..30 {
        scene.server_tick();
    }
    for tick in 4..40 {
        if tick == 4 {
            put(scene.world(), [3, 5, 1], state("sand", &[]));
        }
        scene.server_tick();
        let falls = |world: &mut World| {
            let mut falling = world.query::<&FallingBlock>();
            falling.iter(world).count()
        };
        let (sand, landed) = (bds["sand"].0, bds["landed"].0);
        let world = scene.world();
        assert_eq!(happened(world, "sand"), tick >= sand, "tick {tick}");
        assert_eq!(happened(world, "landed"), tick >= landed, "tick {tick}");
        assert_eq!(falls(world), usize::from((sand..landed).contains(&tick)));
    }
}

/// Every part of a circuit changes in the turn of its chunk, a tick after the update;
/// bulbs and pistons a tick later.
#[test]
fn circuits_are_carried_out_in_the_turn_of_their_chunk_as_on_bds() {
    let bds = recorded("order_redstone");
    let on = StateValue::Byte(1);
    let up = ("facing_direction", StateValue::Int(1));
    /// The part, its block and states, and what it becomes.
    type Part<'a> = (
        &'a str,
        &'a str,
        &'a [(&'a str, StateValue)],
        &'a str,
        Option<&'a str>,
    );
    let parts: [Part; 11] = [
        ("dust", "redstone_wire", &[], "redstone_wire", None),
        ("dust2", "redstone_wire", &[], "redstone_wire", None),
        (
            "repeater",
            "unpowered_repeater",
            &[WEST],
            "powered_repeater",
            None,
        ),
        (
            "comparator",
            "unpowered_comparator",
            &[WEST],
            "powered_comparator",
            None,
        ),
        ("lamp", "redstone_lamp", &[], "lit_redstone_lamp", None),
        ("trapdoor", "trapdoor", &[], "trapdoor", Some("open_bit")),
        (
            "rail",
            "golden_rail",
            &[("rail_direction", StateValue::Int(1))],
            "golden_rail",
            Some("rail_data_bit"),
        ),
        (
            "dispenser",
            "dispenser",
            &[up],
            "dispenser",
            Some("triggered_bit"),
        ),
        ("bulb", "copper_bulb", &[], "copper_bulb", Some("lit")),
        (
            "observer",
            "observer",
            &[("minecraft:facing_direction", StateValue::Str("west"))],
            "observer",
            Some("powered_bit"),
        ),
        ("tnt", "tnt", &[], "air", None),
    ];
    let spot = |n: usize| [1 + 4 * (n as i32 % 4), 0, 1 + 2 * (n as i32 / 4)];
    let piston = spot(parts.len());
    let mut scene = on_a_floor(1);
    for (n, (_, block, states, ..)) in parts.iter().enumerate() {
        put(scene.world(), spot(n), state(block, states));
    }
    let [x, y, z] = spot(1);
    put(scene.world(), [x + 1, y, z], state("redstone_wire", &[]));
    put(scene.world(), piston, state("piston", &[up]));
    scene.settle();
    let mut ours: BTreeMap<&str, u64> = BTreeMap::new();
    for tick in 0..20 {
        if tick == 4 {
            for n in 0..=parts.len() {
                let [x, y, z] = spot(n);
                put(scene.world(), [x - 1, y, z], state("redstone_block", &[]));
            }
        }
        scene.do_blocks();
        let world = scene.world();
        for (n, (part, _, _, becomes, property)) in parts.iter().enumerate() {
            let done = if part.starts_with("dust") {
                !stands(
                    world,
                    spot(n),
                    becomes,
                    Some(("redstone_signal", StateValue::Int(0))),
                )
            } else {
                stands(world, spot(n), becomes, property.map(|name| (name, on)))
            };
            if done {
                ours.entry(part).or_insert(tick);
            }
        }
        if stands(
            world,
            [piston[0], 1, piston[2]],
            "piston_arm_collision",
            None,
        ) {
            ours.entry("piston").or_insert(tick);
        }
        scene.decide();
    }
    assert_eq!(bds.len(), parts.len() + 1);
    for (part, (tick, in_turn)) in &bds {
        assert!(in_turn, "{part}");
        assert_eq!(ours.get(part.as_str()), Some(tick), "{part}");
    }
}

/// An input counts for the update at the end of its tick when it comes before it: from
/// a command, a chunk or an entity, not from a tick function.
#[test]
fn an_input_after_the_update_waits_for_the_next_as_on_bds() {
    let cases = cases("order_redstone");
    let rows = cases["order_redstone"]["rows"].as_array().unwrap();
    // The first look that finds the dust beside an instrument's input lit.
    let bds = |go: u64, who: &str| -> u64 {
        let what = format!("input {go} {who} dust");
        let lit = rows.iter().find(|row| {
            row[1] == what.as_str() && row[2].as_str().is_some_and(|text| text.starts_with("15"))
        });
        lit.unwrap()[0].as_u64().unwrap()
    };
    /// Where in the tick the input is given.
    #[derive(PartialEq)]
    enum When {
        BeforeBlocks,
        AfterBlocks,
        AfterUpdate,
    }
    for (go, given) in [(1, 40), (2, 61)] {
        for (who, when) in [
            ("script", When::BeforeBlocks),
            ("block_here", When::AfterBlocks),
            ("cart_here", When::AfterBlocks),
            ("function", When::AfterUpdate),
        ] {
            let mut scene = on_a_floor(1);
            put(scene.world(), [5, 0, 5], state("redstone_wire", &[]));
            scene.settle();
            let input = |scene: &mut Scene, tick: u64, now: When| {
                if tick == given && now == when {
                    put(scene.world(), [4, 0, 5], state("redstone_block", &[]));
                }
            };
            let mut lit = None;
            for tick in 0..80 {
                let dark = Some(("redstone_signal", StateValue::Int(0)));
                if lit.is_none() && !stands(scene.world(), [5, 0, 5], "redstone_wire", dark) {
                    lit = Some(tick);
                }
                input(&mut scene, tick, When::BeforeBlocks);
                scene.do_blocks();
                input(&mut scene, tick, When::AfterBlocks);
                scene.decide();
                input(&mut scene, tick, When::AfterUpdate);
            }
            assert_eq!(lit, Some(bds(go, who)), "input {go} by {who}");
        }
    }
}

/// A piston breaks a campfire in the very tick its food is done: the food comes off
/// cooked when the campfire had its turn first, raw when the piston had.
#[test]
fn campfires_take_part_in_the_random_order_as_on_bds() {
    // What lay there after the piston broke the fire in the tick the food was due.
    let mut bds = (0, 0);
    for case in cases("order_campfire").values() {
        for run in 0..2 {
            let only = case.get("only").and_then(|only| only[run].as_array());
            let rows = case["rows"].as_array().unwrap().iter();
            let rows: Vec<&Value> = rows.chain(only.into_iter().flatten()).collect();
            for broken in rows
                .iter()
                .filter(|row| row[1] == "broken" && row[2][2] == 599)
            {
                let fire = &broken[2][0];
                let lies = |what: &str| {
                    rows.iter()
                        .any(|row| row[1] == what && row[2][0] == *fire && row[2][1] == 599)
                };
                bds.0 += usize::from(lies("cooked_beef*1"));
                bds.1 += usize::from(lies("beef*1"));
            }
        }
    }
    assert_eq!(bds, (16, 14));

    // The piston starts in tick 23; the food is done `early` ticks before.
    let cooked = |early: i32, seed: u64| -> bool {
        let mut scene = on_a_floor(seed);
        put(scene.world(), [5, 0, 5], state("campfire", &[]));
        let down = [("facing_direction", StateValue::Int(0))];
        put(scene.world(), [5, 1, 5], state("piston", &down));
        scene.settle();
        let world = scene.world();
        let beef = world_stack(world, "minecraft:beef", 1).unwrap();
        campfire::lay(
            world,
            at([5, 0, 5]),
            beef,
            campfire::COOK_TICKS - 24 + early,
        );
        for tick in 0..30 {
            if tick == 20 {
                put(scene.world(), [5, 2, 5], state("redstone_block", &[]));
            }
            scene.tick();
        }
        let world = scene.world();
        assert!(!stands(world, [5, 0, 5], "campfire", None), "it is broken");
        let mut items = world.query_filtered::<&ItemEntityStack, With<DroppedItem>>();
        let beef: Vec<bool> = items
            .iter(world)
            .filter(|stack| stack.0.item_id().ends_with("beef"))
            .map(|stack| stack.0.item_id() == "minecraft:cooked_beef")
            .collect();
        assert_eq!(beef.len(), 1, "none lost, none doubled");
        beef[0]
    };
    assert!((0..8).all(|seed| cooked(1, seed)), "done a tick before");
    assert!(
        !(0..8).any(|seed| cooked(-1, seed)),
        "a tick later it is raw"
    );
    let first = (0..64).filter(|seed| cooked(0, *seed)).count();
    assert!((16..=48).contains(&first), "{first} of 64");
}

/// `block` at [`POWERED`] gets power. `meanwhile` runs after the update that found it so
/// and before the tick that acts on it.
fn powered_then(block: u32, meanwhile: impl Fn(&mut World)) -> Scene {
    let mut scene = on_a_floor(1);
    put(scene.world(), POWERED, block);
    give_stones(scene.world());
    scene.settle();
    put(scene.world(), [4, 0, 5], state("redstone_block", &[]));
    // The second of these ticks ends with the update.
    scene.tick();
    scene.tick();
    let before = scene.world().block_at(at(POWERED));
    assert_eq!(
        before,
        Some(block),
        "nothing is done in the tick of the update"
    );
    meanwhile(scene.world());
    scene
}

const POWERED: Offset = [5, 0, 5];

/// Five stones into the block at [`POWERED`], if it holds any.
fn give_stones(world: &mut World) {
    if containers::command_container_slots(world, at(POWERED)).is_some() {
        give(world, POWERED, 0, "stone", 5);
    }
}

fn lit_tnt(world: &mut World) -> usize {
    use crate::entity::mob::MobKind;
    use crate::server::game::explosion::PRIMED_TNT;
    let mut mobs = world.query::<&MobKind>();
    mobs.iter(world)
        .filter(|kind| kind.0.actor_type == Some(PRIMED_TNT))
        .count()
}

/// Who breaks TNT between the update that lights it and the tick it is lit in has the
/// item, and there is no lit one: on BDS whoever comes first gets the block, in 249 tries
/// of that tick never both and never neither (`technical/tnt_race.json`). The same if
/// something else stands there by then.
#[test]
fn tnt_that_went_after_the_update_is_not_lit() {
    let tnt = state("tnt", &[]);
    let mut lit = powered_then(tnt, |_| {});
    lit.do_blocks();
    assert!(stands(lit.world(), POWERED, "air", None));
    assert_eq!(lit_tnt(lit.world()), 1);

    for now in ["air", "stone"] {
        let mut scene = powered_then(tnt, |world| put(world, POWERED, state(now, &[])));
        for _ in 0..10 {
            scene.tick();
            assert!(stands(scene.world(), POWERED, now, None));
            assert_eq!(lit_tnt(scene.world()), 0, "{now}");
        }
    }
}

/// A dropper that was turned after the update found it powered fires once, not for the
/// one that stood there and again for itself.
#[test]
fn a_dropper_turned_after_the_update_fires_once() {
    let facing = |face| state("dropper", &[("facing_direction", StateValue::Int(face))]);
    for turned in [false, true] {
        let mut scene = powered_then(facing(1), |world| {
            if turned {
                put(world, POWERED, facing(3));
                give_stones(world);
            }
        });
        for _ in 0..20 {
            scene.tick();
        }
        let slots = containers::command_container_slots(scene.world(), at(POWERED)).unwrap();
        let left: u32 = slots.iter().map(|stack| u32::from(stack.count)).sum();
        assert_eq!(left, 4, "turned: {turned}");
    }
}

/// A chest that took the place of a head is not made to move its mouth.
#[test]
fn what_took_the_place_of_a_head_is_left_alone() {
    use crate::server::game::block_actors;
    let moves = |world: &World| {
        let actor = block_actors::read(world, at(POWERED));
        actor.is_some_and(|actor| actor.0.contains_key("DoingAnimation"))
    };
    let head = state("dragon_head", &[]);
    let mut scene = powered_then(head, |_| {});
    scene.do_blocks();
    assert!(moves(scene.world()));

    let mut scene = powered_then(head, |world| {
        put(world, POWERED, state("chest", &[]));
        give_stones(world);
    });
    scene.do_blocks();
    assert!(!moves(scene.world()));
}

/// A piston with power in a chunk that is loaded and does not tick waits for its move
/// once, however many updates find it so, and makes it when the chunk ticks. When the
/// chunk unloads it waits for nothing.
#[test]
fn a_piston_in_a_chunk_that_does_not_tick_waits_once() {
    use crate::server::game::redstone::Redstone;
    let up = [("facing_direction", StateValue::Int(1))];
    for unloads in [false, true] {
        let mut scene = on_a_floor(1);
        put(scene.world(), POWERED, state("piston", &up));
        scene.settle();
        let world = scene.world();
        let chunk = world
            .resource::<ChunkManager>()
            .get_by_coords(0, 0)
            .unwrap();
        world.entity_mut(chunk).insert(ChunkStateFlags::default());
        assert!(ticking_chunks(world).is_empty());
        put(world, [4, 0, 5], state("redstone_block", &[]));
        for _ in 0..40 {
            scene.tick();
        }
        let world = scene.world();
        assert_eq!(world.resource::<Redstone>().queued_moves(), [1, 0]);
        assert!(stands(world, [5, 1, 5], "air", None));
        if unloads {
            world.resource_mut::<ChunkManager>().remove_by_coords(0, 0);
            world.despawn(chunk);
            scene.tick();
            let redstone = scene.world().resource::<Redstone>();
            assert_eq!(redstone.queued_moves(), [0, 0]);
            continue;
        }
        let mut flags = world.get_mut::<ChunkStateFlags>(chunk).unwrap();
        flags.set_ticking(true);
        for _ in 0..4 {
            scene.tick();
        }
        assert!(stands(
            scene.world(),
            [5, 1, 5],
            "piston_arm_collision",
            None
        ));
        let redstone = scene.world().resource::<Redstone>();
        assert_eq!(redstone.queued_moves(), [0, 0]);
    }
}

/// TNT that nobody breaks is seen lit as many ticks after the power as on BDS
/// (`technical/tnt_race.json`), be it from a redstone block or a lever: by a script that
/// looks when a tick begins, a tick after the one the block goes in, and then gives the
/// power. Power that comes a tick later is a tick nearer to the update.
#[test]
fn powered_tnt_is_lit_as_soon_as_on_bds() {
    let recorded: Value = serde_json::from_str(include_str!(
        "../../../../../../unastar-data/data/measured/technical/tnt_race.json"
    ))
    .unwrap();
    let recorded = &recorded["who and power"];
    let lever = |on| {
        let up = ("lever_direction", StateValue::Str("up_north_south"));
        state("lever", &[up, ("open_bit", StateValue::Byte(on))])
    };
    let block = (state("air", &[]), state("redstone_block", &[]));
    for (case, (off, on)) in [
        ("creator, redstone_block", block),
        ("survivor, redstone_block", block),
        ("creator, lever", (lever(0), lever(1))),
        ("survivor, lever", (lever(0), lever(1))),
    ] {
        let alone: Vec<(&str, &Value)> = (recorded[case].as_object().unwrap().iter())
            .filter_map(|(when, seen)| {
                Some((when.strip_prefix("nobody breaks it, gone after ")?, seen))
            })
            .collect();
        let [(ticks, seen)] = alone[..] else {
            panic!("{case}: it always takes as long, {alone:?}");
        };
        let bds: u64 = ticks.parse().unwrap();
        assert!(seen["lit TNT"].as_u64() > Some(0), "{case}");

        for late in [0, 1] {
            let mut scene = on_a_floor(1);
            put(scene.world(), POWERED, state("tnt", &[]));
            put(scene.world(), [4, 0, 5], off);
            scene.settle();
            for _ in 0..late {
                scene.tick();
            }
            put(scene.world(), [4, 0, 5], on);
            let mut ticks = 0;
            while lit_tnt(scene.world()) == 0 {
                assert!(ticks < 10, "{case}, {late} late");
                scene.tick();
                ticks += 1;
            }
            assert!(stands(scene.world(), POWERED, "air", None));
            assert_eq!(ticks, bds - late, "{case}, {late} late");
        }
    }
}

/// An observer waits by the clock of its own chunk. Without a player the chunks go by z:
/// one that watches a lamp in the chunk before its own pulses a tick after the lamp
/// changes, one that watches the chunk behind its own three (`redstone_observer_timing.json`,
/// the rows at the border of two chunks).
#[test]
fn an_observer_waits_by_the_clock_of_its_chunk() {
    const NORTH: (&str, StateValue) = ("minecraft:facing_direction", StateValue::Str("north"));
    const SOUTH: (&str, StateValue) = ("minecraft:facing_direction", StateValue::Str("south"));
    for (lamp, observer, facing, wait) in [
        ([5, 0, 15], [5, 0, 16], NORTH, 1),
        ([5, 0, 16], [5, 0, 15], SOUTH, 3),
        ([5, 0, 8], [5, 0, 9], NORTH, 3),
    ] {
        let mut scene = on_a_floor(1);
        let world = scene.world();
        let next = world
            .spawn(ChunkData::new(crate::world::chunk::Chunk::new(0, 1)))
            .id();
        let at = crate::world::ecs::ChunkPosition::new(0, 1);
        world.resource_mut::<ChunkManager>().insert(at, next);
        put(world, lamp, state("redstone_lamp", &[]));
        put(world, observer, state("observer", &[facing]));
        scene.settle();
        // Well between two of the ticks with an order of their own.
        while scene.world().resource::<ChunkOrder>().clock.ticks % ORDER_KEPT > 4 {
            scene.tick();
            scene.tick();
        }
        put(scene.world(), [4, 0, lamp[2]], state("redstone_block", &[]));
        let mut seen = [None; 2];
        for tick in 0..10 {
            scene.do_blocks();
            let world = scene.world();
            let on = Some(("powered_bit", StateValue::Byte(1)));
            let now = [
                stands(world, lamp, "lit_redstone_lamp", None),
                stands(world, observer, "observer", on),
            ];
            for (seen, now) in seen.iter_mut().zip(now) {
                *seen = seen.or(now.then_some(tick));
            }
            scene.decide();
        }
        let [Some(lit), Some(pulse)] = seen else {
            panic!("{lamp:?}: {seen:?}");
        };
        assert_eq!(pulse - lit, wait, "{lamp:?}");
    }
}

/// A fire has its turn in that of its chunk: the next chunk sees what it did in the same
/// tick, and its own chunk's command blocks, which come before, do not. The first turn is
/// in the tick it is lit (`technical/order_fire.json`, every age of two sessions).
#[test]
fn fire_has_its_turn_in_that_of_its_chunk_as_on_bds() {
    let cases = cases("order_fire");
    let case = &cases["fires"];
    let mut ages = 0;
    let runs = case["only"].as_array().unwrap().iter();
    for rows in runs.chain([&case["rows"]]) {
        let rows = rows.as_array().unwrap();
        for row in rows {
            let Some(fire) = row[1].as_str().unwrap().strip_suffix(" script") else {
                continue;
            };
            let seen = |who: &str| {
                let name = format!("{fire} {who}");
                let row = rows.iter().find(|row| row[1] == *name);
                row.map(|row| row[2].as_u64().unwrap())
            };
            let made = seen("function").unwrap();
            assert_eq!(seen("block_east"), Some(made), "{fire}");
            assert_eq!(seen("block_here"), Some(made + 1), "{fire}");
            ages += 1;
        }
    }
    assert!(ages >= 3, "{ages}");

    // One in three ages in its first turn: of 30 fires some do.
    let mut scene = on_a_floor(1);
    let spots: Vec<Offset> = (0..30).map(|i| [2 * (i % 6), 0, 2 * (i / 6)]).collect();
    for spot in &spots {
        put(scene.world(), *spot, state("fire", &[]));
    }
    scene.do_blocks();
    let age = Some(("age", StateValue::Int(1)));
    let aged = |scene: &mut Scene| {
        let world = scene.world();
        let aged = spots
            .iter()
            .filter(|spot| stands(world, **spot, "fire", age));
        aged.count()
    };
    let first = aged(&mut scene);
    assert!((1..30).contains(&first), "{first}");
    // The next turns are 30 ticks off.
    for _ in 0..20 {
        scene.do_blocks();
        assert_eq!(aged(&mut scene), first);
    }
}

/// In a chunk that is loaded and does not tick the circuit goes on, a repeater's delay
/// with it, and lamps are lit when they would have been (`technical/away.json`, the
/// player 9 chunks away). Pistons wait: `a_piston_in_a_chunk_that_does_not_tick_waits_once`.
#[test]
fn a_circuit_goes_on_in_a_chunk_that_does_not_tick() {
    let lit = |ticks: bool| {
        let mut scene = on_a_floor(1);
        let slow = [WEST, ("repeater_delay", StateValue::Int(3))];
        put(scene.world(), [6, 0, 5], state("unpowered_repeater", &slow));
        put(scene.world(), [7, 0, 5], state("redstone_lamp", &[]));
        scene.settle();
        let world = scene.world();
        let chunk = world
            .resource::<ChunkManager>()
            .get_by_coords(0, 0)
            .unwrap();
        let mut flags = ChunkStateFlags::default();
        flags.set_ticking(ticks);
        world.entity_mut(chunk).insert(flags);
        put(world, [5, 0, 5], state("redstone_block", &[]));
        (0..40).find(|_| {
            scene.tick();
            stands(scene.world(), [7, 0, 5], "lit_redstone_lamp", None)
        })
    };
    assert!(lit(true).is_some());
    assert_eq!(lit(false), lit(true));
}
