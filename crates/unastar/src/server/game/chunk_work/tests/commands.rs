//! What stored commands do in the middle of a chunk's turn: where in it they run, and
//! that a turn outlasts whatever they do to the world.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use jolyne::valentine::McpePacketData;

use super::machines::{Offset, Scene, cases};
use super::*;
use crate::command::Operator;
use crate::command::exec::{Kicked, ServerSettings, StopRequested};
use crate::entity::components::{PlayerSession, Position};
use crate::entity::player_life::Dead;
use crate::entity::systems::BlockSource;
use crate::protection::Protection;
use crate::registry::BlockRegistry;
use crate::registry::block::{LiquidKind, StateValue};
use crate::server::game::blocks::set_block;
use crate::server::game::liquids::{Poured, place_source};
use crate::server::game::operator_blocks::stored;
use crate::server::game::types::block_network_ids;
use crate::server::game::{containers, world_stack};
use crate::world::chunk::Chunk;
use crate::world::ecs::{ChunkPosition, ChunkViewers};

const FLOOR: i32 = 69;

fn at([x, y, z]: Offset) -> IVec3 {
    IVec3::new(x, FLOOR + 1 + y, z)
}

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

fn name(world: &World, spot: Offset) -> String {
    let state = world.block_at(at(spot)).unwrap();
    let entry = world.registry().get_by_runtime_id(state).unwrap();
    entry
        .string_id
        .strip_prefix("minecraft:")
        .unwrap()
        .to_owned()
}

fn put(world: &mut World, spot: Offset, state: u32) {
    set_block(world, at(spot), state, false);
}

/// Water as from a bucket, which flows: water set as a block lies still until something
/// beside it changes.
fn pour(world: &mut World, spot: Offset) {
    let poured = place_source(world, at(spot), LiquidKind::Water);
    assert_eq!(poured, Some(Poured::Placed));
}

/// Load an empty chunk at `column`.
fn load(world: &mut World, column: Column) {
    let chunk = world
        .spawn(ChunkData::new(Chunk::new(column.0, column.1)))
        .id();
    let at = ChunkPosition::new(column.0, column.1);
    world.resource_mut::<ChunkManager>().insert(at, chunk);
}

/// Something of every kind of work in chunk (0, 0), all of it under way: a hopper over a
/// chest, a furnace, water that spreads, sand that falls, a fire, a clock of repeaters
/// that drives a piston, a dropper and TNT.
fn busy_scene() -> Scene {
    let mut scene = Scene::new(1);
    let world = scene.world();
    for x in 0..16 {
        for z in 0..16 {
            put(world, [x, -1, z], state("netherrack", &[]));
        }
    }
    let up = [("facing_direction", StateValue::Int(1))];
    put(world, [1, 0, 1], state("chest", &[]));
    put(world, [1, 1, 1], state("hopper", &[]));
    put(world, [3, 0, 1], state("furnace", &[]));
    pour(world, [5, 0, 1]);
    put(world, [8, 5, 1], state("sand", &[]));
    put(world, [10, 0, 1], state("fire", &[]));
    put(world, [2, 0, 6], state("piston", &up));
    put(world, [2, 1, 6], state("stone", &[]));
    put(world, [4, 0, 6], state("dropper", &up));
    put(world, [6, 0, 6], state("tnt", &[]));
    for (spot, slot, item, count) in [
        ([1, 1, 1], 0, "stone", 64),
        ([3, 0, 1], 0, "raw_iron", 8),
        ([3, 0, 1], 1, "coal", 8),
        ([4, 0, 6], 0, "stone", 64),
    ] {
        let stack = world_stack(world, &format!("minecraft:{item}"), count).unwrap();
        assert!(containers::command_set_container_slot(
            world,
            at(spot),
            slot,
            stack
        ));
    }
    for x in [1, 3, 5] {
        put(world, [x, 0, 6], state("redstone_block", &[]));
    }
    scene
}

/// Whether the hopper of [`busy_scene`] filled the chest below it: its chunk's turn went
/// on.
fn hopper_moved(world: &mut World) -> bool {
    let slots = containers::command_container_slots(world, at([1, 0, 1])).unwrap();
    slots.iter().any(|stack| !stack.is_empty())
}

/// A repeating block sees in the tick itself what the chunks before its own did, and
/// what scheduled ticks did in its own chunk a tick later (`technical/order.json`, coral
/// and sand by the four instruments that are command blocks).
#[test]
fn repeating_blocks_run_before_the_scheduled_ticks_of_their_chunk_as_on_bds() {
    let cases = cases("order");
    let rows = cases["order"]["rows"].as_array().unwrap();
    let seen = |what: &str, who: &str| {
        let row = rows.iter().find(|row| row[1] == format!("{what} {who}"));
        row.unwrap()[2].as_u64().unwrap()
    };
    let look = |spot: Offset, mark: Offset| {
        let ([x, y, z], [a, b, c]) = (at(spot).to_array(), at(mark).to_array());
        format!("execute if block {x} {y} {z} dead_tube_coral_block run setblock {a} {b} {c} stone")
    };
    let mut scene = Scene::new(1);
    let world = scene.world();
    load(world, (1, 0));
    let coral = [3, 0, 3];
    let instruments = [([8, 0, 8], [8, 1, 8]), ([20, 0, 8], [20, 1, 8])];
    for (block, mark) in instruments {
        stored(world, at(block), &look(coral, mark), 0);
    }
    scene.settle();
    put(scene.world(), coral, state("tube_coral_block", &[]));
    let mut first = [None; 3];
    for tick in 0..200_u64 {
        scene.do_blocks();
        let world = scene.world();
        let now = [
            name(world, coral) == "dead_tube_coral_block",
            name(world, [8, 1, 8]) == "stone",
            name(world, [20, 1, 8]) == "stone",
        ];
        for (first, now) in first.iter_mut().zip(now) {
            *first = first.or(now.then_some(tick));
        }
        scene.decide();
    }
    let [Some(dead), Some(here), Some(east)] = first else {
        panic!("{first:?}");
    };
    for what in ["coral", "sand"] {
        let made = seen(what, "function");
        assert_eq!(seen(what, "block_here") - made, here - dead, "{what}");
        assert_eq!(seen(what, "block_east") - made, east - dead, "{what}");
    }
}

/// The chunk that has its turn goes, in each of the first ticks of everything in it: the
/// turn ends without it, and the next chunk has its own.
#[test]
fn a_chunk_that_goes_in_its_own_turn_ends_nothing_but_itself() {
    for goes in 0..12 {
        let mut scene = busy_scene();
        load(scene.world(), (1, 0));
        let mark = at([20, 0, 4]).to_array().map(|n| n.to_string()).join(" ");
        stored(
            scene.world(),
            at([20, 0, 5]),
            &format!("setblock {mark} stone"),
            0,
        );
        let turns = Arc::new(AtomicUsize::new(0));
        let counted = turns.clone();
        scene
            .world()
            .insert_resource(Meddling(Arc::new(move |world, chunk| {
                if chunk == (0, 0) && counted.fetch_add(1, Ordering::Relaxed) == goes {
                    let gone = world.resource_mut::<ChunkManager>().remove_by_coords(0, 0);
                    world.despawn(gone.unwrap());
                }
            })));
        for _ in 0..goes + 1 {
            scene.tick();
        }
        assert_eq!(scene.world().block_at(at([1, 0, 1])), None);
        put(scene.world(), [20, 0, 4], state("air", &[]));
        for _ in 0..30 {
            scene.tick();
        }
        assert_eq!(
            turns.load(Ordering::Relaxed),
            goes + 1,
            "it has no more turns"
        );
        assert_eq!(name(scene.world(), [20, 0, 4]), "stone");
    }
}

/// Commands clear everything that is under way in the turn, or put other machines in its
/// place, while the lists of the turn still name the old ones.
#[test]
fn a_command_may_replace_what_has_yet_to_act() {
    let [from, to] = [[0, 0, 0], [11, 2, 7]].map(|spot| {
        let [x, y, z] = at(spot).to_array();
        format!("{x} {y} {z}")
    });
    for with in ["air", "hopper", "sand", "piston", "furnace"] {
        for delay in 1..8 {
            let mut scene = busy_scene();
            let fill = format!("fill {from} {to} {with}");
            stored(scene.world(), at([14, 0, 14]), &fill, delay);
            for _ in 0..30 {
                scene.tick();
            }
            let world = scene.world();
            assert_eq!(name(world, [5, 0, 3]), with, "every {delay} ticks");
        }
    }
}

/// A command moves the only player into another chunk, kills it or kicks it, in the turn
/// of the chunk it stands in: the rest of the turn is done.
#[test]
fn a_command_may_move_kill_or_kick_the_players() {
    for (command, becomes) in [
        ("tp Steve 20 80 8", [true, false, false]),
        ("tp Steve 8 90 8", [true, false, false]),
        ("kill Steve", [false, true, false]),
        ("kick Steve", [false, false, true]),
    ] {
        let mut scene = busy_scene();
        load(scene.world(), (1, 0));
        let player = scene.player("Steve");
        stored(scene.world(), at([14, 0, 14]), command, 2);
        let before = scene.world().get::<Position>(player).unwrap().0;
        for _ in 0..20 {
            scene.tick();
        }
        let world = scene.world();
        let moved = world.get::<Position>(player).unwrap().0 != before;
        let dead = world.get::<Dead>(player).is_some();
        let kicked = world.get::<Kicked>(player).is_some();
        assert_eq!([moved, dead, kicked], becomes, "{command}");
        assert!(hopper_moved(world), "{command}");
    }
}

/// A repeating block stops no server, holds no save back, makes no operator and changes
/// neither the server's settings nor its protection, however often it tries: all of that
/// is above its rights, and the turn goes on.
#[test]
fn a_command_stops_nothing_in_the_middle_of_a_turn() {
    for command in [
        "stop",
        "save hold",
        "op Steve",
        "permission set Steve operator",
        "execute as Steve run op Steve",
        "changesetting allow-cheats false",
        "reloadconfig",
    ] {
        let mut scene = busy_scene();
        let player = scene.player("Steve");
        let protection = Protection::of(scene.world());
        stored(scene.world(), at([14, 0, 14]), command, 1);
        for _ in 0..30 {
            scene.tick();
        }
        let world = scene.world();
        assert!(!world.contains_resource::<StopRequested>(), "{command}");
        assert!(!world.contains_resource::<ServerSettings>(), "{command}");
        assert_eq!(Protection::of(world), protection, "{command}");
        assert!(world.get::<Operator>(player).is_none(), "{command}");
        assert!(hopper_moved(world), "{command}");
    }
}

/// Water flows into a cell in the turn of its chunk, and a command block of a later chunk
/// clears the cell in the same tick: who watches is told of the air last, not of the
/// water that was held back until all chunks were done.
#[test]
fn water_a_command_took_away_is_not_told_after_it() {
    let mut scene = Scene::new(1);
    let world = scene.world();
    load(world, (1, 0));
    // Wide enough that the water finds no edge to run to.
    for x in 0..16 {
        for z in 0..16 {
            put(world, [x, -1, z], state("netherrack", &[]));
        }
    }
    // It watches and is no player: without one the chunks have their turns by x.
    let (tx, mut rx) = tokio::sync::mpsc::channel(4096);
    let viewer = world
        .spawn(PlayerSession::new(1, "viewer".into(), None, None, tx))
        .id();
    let mut viewers = ChunkViewers::default();
    viewers.insert(viewer);
    let chunk = world.resource::<ChunkManager>().get_by_coords(0, 0);
    world.entity_mut(chunk.unwrap()).insert(viewers);
    let cell = at([9, 0, 8]);
    let [x, y, z] = cell.to_array();
    stored(
        world,
        at([20, 0, 8]),
        &format!("setblock {x} {y} {z} air"),
        0,
    );
    scene.settle();
    while rx.try_recv().is_ok() {}
    pour(scene.world(), [8, 0, 8]);

    let mut told = 0;
    for tick in 0..18 {
        scene.tick();
        let world = scene.world();
        let is = block_network_ids(world).to_wire(world.block_at(cell).unwrap());
        let mut last = None;
        while let Ok(packet) = rx.try_recv() {
            match packet.data {
                McpePacketData::UpdateBlockPacket(update) => {
                    let p = &update.block_position;
                    if update.layer == 0 && [p.x, p.y, p.z] == cell.to_array() {
                        last = Some(update.block_runtime_id);
                    }
                }
                McpePacketData::UpdateSubChunkBlocksPacket(batch) => {
                    for block in &batch.blocks_changed.blocks_changed_standards {
                        let p = &block.pos;
                        if [p.x, p.y, p.z] == cell.to_array() {
                            last = Some(block.runtime_id);
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(last) = last {
            assert_eq!(last, is, "tick {tick}");
            told += 1;
        }
    }
    assert!(told > 0, "the water came and was taken away");
}
