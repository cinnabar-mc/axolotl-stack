//! The records of waits in a chunk; `server/autosave/tests/restarts.rs` takes them
//! through a stop of the server.

use super::*;

const AT: IVec3 = IVec3::new(18, 70, -3);

fn chunk() -> Chunk {
    Chunk::new(1, -1)
}

/// What a chunk gives up when it loads.
fn taken(chunk: &mut Chunk) -> Vec<Waiting> {
    let mut all = records(chunk);
    chunk.take_pending_ticks();
    take_out(chunk, &mut Vec::new());
    all.sort_by_key(|(pos, wait, ticks)| (pos.to_array(), *wait, *ticks));
    all
}

/// A world in which `events` wait, by a clock at 0.
fn waiting(events: &[(IVec3, Kind, &str, u64)]) -> World {
    let mut world = World::new();
    let mut lists = BlockEvents::default();
    for (pos, kind, name, due) in events {
        let block = BlockRegistry::vanilla().get_by_name(name).unwrap();
        let (pos, kind, block) = (*pos, *kind, block.block_id().0);
        lists.add(Event { pos, kind, block }, *due);
    }
    world.insert_resource(lists);
    world
}

fn put(chunk: &mut Chunk, pos: IVec3, name: &str) -> u32 {
    let state = crate::world::chunk::blocks::get_block_id(name);
    let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
    chunk.set_block(x, y, z, state).unwrap();
    state
}

/// What BDS's lists have a place for goes there, each wait by itself, and the rest into
/// one record a block.
#[test]
fn waits_come_back_as_they_were_stored() {
    let mut chunk = chunk();
    let [lava, gravel] = [1, 2].map(|up| AT + IVec3::Y * up);
    put(&mut chunk, AT, "minecraft:observer");
    put(&mut chunk, lava, "minecraft:lava");
    put(&mut chunk, gravel, "minecraft:gravel");
    let world = waiting(&[
        (AT, Kind::Look, "minecraft:observer", 7),
        (AT, Kind::Look, "minecraft:observer", 30),
        (lava, Kind::Liquid, "minecraft:lava", 12),
        (gravel, Kind::Fall, "minecraft:gravel", 1),
        (gravel, Kind::Fall, "minecraft:gravel", 1),
    ]);
    assert!(store_events(&world, &mut chunk, (1, -1)));
    store(&mut chunk, &[(AT, Wait::PulseOff, 2)], None);
    assert_eq!(chunk.block_entities().len(), 1, "the pulse");
    let queued = &chunk.pending_ticks().queued;
    assert_eq!(queued.len(), 5, "each request waits");
    assert!(
        (1..5).all(|i| queued[(i - 1) / 2].ticks <= queued[i].ticks),
        "a heap"
    );
    assert_eq!(chunk.pending_ticks().rest, None);
    let expected = [
        (AT, Wait::Look, 7),
        (AT, Wait::Look, 30),
        (AT, Wait::PulseOff, 2),
        (lava, Wait::Liquid, 12),
        (gravel, Wait::Fall, 1),
        (gravel, Wait::Fall, 1),
    ];
    assert_eq!(taken(&mut chunk), expected);
    assert!(chunk.block_entities().is_empty() && chunk.pending_ticks().is_empty());
}

/// Water in the liquid layer waits by its own name, and what waits where another block is
/// by now keeps its place by the name of its own (`technical/event_queue.json`, `gone`).
#[test]
fn a_wait_belongs_to_its_block() {
    let mut chunk = chunk();
    let kelp = AT + IVec3::Y;
    put(&mut chunk, kelp, "minecraft:kelp");
    let water = crate::world::chunk::blocks::get_block_id("minecraft:water");
    let (x, y, z) = world_to_local_coords(kelp.x, kelp.y, kelp.z);
    let block = chunk.get_block(x, y, z);
    chunk.set_block_layers(x, y, z, block, Some(water)).unwrap();
    put(&mut chunk, AT, "minecraft:stone");
    let world = waiting(&[
        (AT, Kind::Fall, "minecraft:sand", 2),
        (kelp, Kind::Liquid, "minecraft:water", 4),
    ]);
    assert!(store_events(&world, &mut chunk, (1, -1)));
    let named = |tick: &PendingTick| (tick.pos, tick.state);
    let queued: Vec<_> = chunk.pending_ticks().queued.iter().map(named).collect();
    let sand = crate::world::chunk::blocks::get_block_id("minecraft:sand");
    assert_eq!(queued, [(AT, sand), (kelp, water)]);
    assert_eq!(
        taken(&mut chunk),
        [(AT, Wait::Fall, 2), (kelp, Wait::Liquid, 4)]
    );
}

/// What only BDS waits for stays with the chunk and is written again while its block
/// stands; overdue ticks keep their places.
#[test]
fn the_waits_of_bds_are_kept_and_caught_up_with() {
    let mut chunk = chunk();
    let [kelp, cut] = [0, 1].map(|up| AT + IVec3::Y * up);
    let state = put(&mut chunk, kelp, "minecraft:kelp");
    put(&mut chunk, cut, "minecraft:kelp");
    let wait = |pos, ticks| PendingTick { pos, state, ticks };
    let lava = put(&mut chunk, AT + IVec3::X, "minecraft:lava");
    let overdue = |i: i64| PendingTick {
        pos: AT + IVec3::X,
        state: lava,
        ticks: i - 600,
    };
    chunk.set_pending_ticks(PendingTicks {
        queued: (0..600).map(overdue).collect(),
        random: vec![wait(kelp, 9_000), wait(cut, 40_000)],
        rest: None,
    });
    let (events, unused) = take_pending(&mut chunk).unwrap();
    assert_eq!(unused.0.random, [wait(kelp, 9_000), wait(cut, 40_000)]);
    let mut lists = BlockEvents::default();
    lists.resume((1, -1), events, 50);
    let mut taken = Vec::new();
    for now in 50..56 {
        let due = lists.take((1, -1), now, false);
        assert_eq!(due.len(), 100);
        taken.extend(due);
    }
    assert!(taken.iter().all(|event| event.kind == Kind::Liquid));
    assert!(lists.chunks().is_empty());
    put(&mut chunk, cut, "minecraft:water");
    store(&mut chunk, &[], Some(&unused));
    assert_eq!(chunk.pending_ticks().random, [wait(kelp, 9_000)]);
}

/// BDS saved a chunk with 370 waits, 114 blocks of sand in it more than once
/// (`technical/event_queue_stop.json`, `told 3`): it is taken over and written as it was.
#[test]
fn a_crowded_list_of_bds_is_written_as_it_was() {
    let text = include_str!("../chunk_work/testdata/bds-1.26.51-event-queue-saved.json");
    let saved: serde_json::Value = serde_json::from_str(text).unwrap();
    let saved = &saved["4 0 0x33"];
    let mut chunk = Chunk::new(4, 0);
    let queued: Vec<PendingTick> = (saved["first"].as_array().unwrap().iter())
        .map(|wait| {
            let [x, y, z] = [0, 1, 2].map(|at| wait[0][at].as_i64().unwrap() as i32);
            let name = format!("minecraft:{}", wait[1].as_str().unwrap());
            PendingTick {
                pos: IVec3::new(64 + x, y, z),
                state: crate::world::chunk::blocks::get_block_id(&name),
                ticks: wait[2].as_i64().unwrap(),
            }
        })
        .collect();
    assert_eq!(queued.len() as u64, saved["waits"].as_u64().unwrap());
    for tick in &queued {
        let (x, y, z) = world_to_local_coords(tick.pos.x, tick.pos.y, tick.pos.z);
        chunk.set_block(x, y, z, tick.state).unwrap();
    }
    let pending = PendingTicks {
        queued,
        ..PendingTicks::default()
    };
    chunk.set_pending_ticks(pending.clone());
    let (events, _) = take_pending(&mut chunk).unwrap();
    let mut lists = BlockEvents::default();
    lists.resume((4, 0), events, 0);
    let mut world = World::new();
    world.insert_resource(lists);
    assert!(store_events(&world, &mut chunk, (4, 0)));
    assert_eq!(chunk.pending_ticks(), &pending);
}

/// More waits than BDS's list takes go on after a stop too, in their order.
#[test]
fn what_bds_has_no_room_for_is_in_our_record() {
    let mut chunk = chunk();
    let sand = put(&mut chunk, AT, "minecraft:sand");
    let more = MAX_TICKS + 5000;
    let mut events = Vec::new();
    for n in 0..more {
        let up = IVec3::Y * (n % 50) as i32;
        events.push((AT + up, Kind::Fall, "minecraft:sand", 2 + n as u64 / 9000));
    }
    let mut world = waiting(&events);
    let column = (1, -1);
    assert!(store_events(&world, &mut chunk, column));
    assert_eq!(chunk.pending_ticks().queued.len(), MAX_TICKS);
    assert_eq!(chunk.pending_ticks().queued[0].state, sand);
    // As storage has it.
    let mut pending = chunk.take_pending_ticks();
    pending.rest = pending.rest.map(|rest| Rest::Stored(rest.bytes()));
    chunk.set_pending_ticks(pending);
    let (events, _) = take_pending(&mut chunk).unwrap();
    let mut again = BlockEvents::default();
    again.resume(column, events, 0);
    let mut before = world.resource_mut::<BlockEvents>();
    let mut count = 0;
    for now in 2..=(2 + more as u64 / 100) {
        let due = again.take(column, now, false);
        assert_eq!(due, before.take(column, now, false));
        count += due.len();
    }
    assert_eq!(count, more);
}

/// The worlds we saved before had every wait in an actor.
#[test]
fn waits_of_older_worlds_of_ours_are_read() {
    let mut chunk = chunk();
    let waiting = vec![
        (AT, Wait::Look, 7),
        (AT, Wait::Liquid, 12),
        (AT, Wait::Fall, 3),
        (AT, Wait::Fire, 30),
    ];
    store_ours(&mut chunk, &waiting);
    assert_eq!(taken(&mut chunk), waiting);
    assert!(chunk.block_entities().is_empty());
}

/// A block with an actor has the record in it, and its actor back as it was.
#[test]
fn an_actor_carries_the_record_of_its_block() {
    let mut chunk = chunk();
    let sign = BlockEntity::from_bedrock_compound(tag::Compound(header("Sign", AT))).unwrap();
    chunk.set_block_entity(sign);
    let plain = |chunk: &Chunk| {
        let actor = &chunk.block_entities()[0];
        actor.bedrock_compound().unwrap().unwrap()
    };
    let before = plain(&chunk);
    let waiting = vec![(AT, Wait::Output, 5)];
    store(&mut chunk, &waiting, None);
    assert_eq!(chunk.block_entities().len(), 1);
    assert_ne!(plain(&chunk), before);
    assert_eq!(taken(&mut chunk), waiting);
    assert_eq!(plain(&chunk), before);
}

/// A chunk is written with so many records and gives up no more, with those that say
/// nothing gone as well.
#[test]
fn records_have_a_limit() {
    let many = |count: i32, wait: Wait| {
        (0..count).map(move |i| {
            let pos = IVec3::new(
                16 + (i & 15),
                Chunk::STORAGE.start + (i >> 8),
                -16 + ((i >> 4) & 15),
            );
            (pos, wait, 5)
        })
    };
    let most = MAX_RECORDS as i32;
    let mut full = chunk();
    let pulses = |count| many(count, Wait::PulseOn).collect::<Vec<_>>();
    store(&mut full, &pulses(most + 10), None);
    assert_eq!(full.block_entities().len(), MAX_RECORDS);
    // A chunk another server wrote.
    for (pos, ..) in many(most + 10, Wait::PulseOn) {
        let empty = BlockEntity::from_bedrock_compound(tag::Compound(header(ID, pos)));
        full.set_block_entity(empty.unwrap());
    }
    assert!(taken(&mut full).is_empty());
    assert!(full.block_entities().is_empty());
    store(&mut full, &pulses(most), None);
    assert_eq!(taken(&mut full).len(), MAX_RECORDS);
}
