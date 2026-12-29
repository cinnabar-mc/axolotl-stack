//! The records of waits in a chunk; `server/autosave/tests/restarts.rs` takes them
//! through a stop of the server.

use super::*;

const AT: IVec3 = IVec3::new(18, 70, -3);

fn chunk() -> Chunk {
    Chunk::new(1, -1)
}

/// What a chunk gives up when it loads.
fn taken(chunk: &mut Chunk) -> Vec<Waiting> {
    let mut all = Vec::new();
    take_pending(chunk, &mut all);
    take_out(chunk, &mut all);
    all.sort_by_key(|(pos, wait, ticks)| (pos.to_array(), *wait, *ticks));
    all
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
    let [lava, gravel, fire, powder] = [1, 2, 3, 4].map(|up| AT + IVec3::Y * up);
    put(&mut chunk, AT, "minecraft:observer");
    put(&mut chunk, lava, "minecraft:lava");
    put(&mut chunk, gravel, "minecraft:gravel");
    put(&mut chunk, fire, "minecraft:fire");
    // Water came beside it: it hardens in the next tick, and holds no liquid.
    put(&mut chunk, powder, "minecraft:red_concrete_powder");
    let waiting = vec![
        (AT, Wait::Look, 7),
        (AT, Wait::Look, 30),
        (AT, Wait::PulseOff, 2),
        (lava, Wait::Liquid, 12),
        (gravel, Wait::Fall, 1),
        (fire, Wait::Fire, 33),
        (powder, Wait::Liquid, 1),
    ];
    store(&mut chunk, &waiting, None);
    assert_eq!(chunk.block_entities().len(), 2, "the pulse and the powder");
    let pending = chunk.pending_ticks();
    let ticks = |list: &[PendingTick]| list.iter().map(|tick| tick.ticks).collect::<Vec<_>>();
    assert_eq!(ticks(&pending.queued), [1, 7, 12, 30]);
    assert_eq!(ticks(&pending.random), [33]);
    assert_eq!(taken(&mut chunk), waiting);
    assert!(chunk.block_entities().is_empty() && chunk.pending_ticks().is_empty());
}

/// Water in the liquid layer waits by its own name, and what waits where another block
/// is by now waits no more.
#[test]
fn a_wait_belongs_to_its_block() {
    let mut chunk = chunk();
    let kelp = AT + IVec3::Y;
    put(&mut chunk, kelp, "minecraft:kelp");
    let water = crate::world::chunk::blocks::get_block_id("minecraft:water");
    let (x, y, z) = world_to_local_coords(kelp.x, kelp.y, kelp.z);
    let block = chunk.get_block(x, y, z);
    chunk.set_block_layers(x, y, z, block, Some(water)).unwrap();
    let sand = put(&mut chunk, AT, "minecraft:sand");
    let waiting = [(AT, Wait::Fall, 2), (kelp, Wait::Liquid, 4)];
    store(&mut chunk, &waiting, None);
    let named = |tick: &PendingTick| (tick.pos, tick.state);
    let queued: Vec<_> = chunk.pending_ticks().queued.iter().map(named).collect();
    assert_eq!(queued, [(AT, sand), (kelp, water)]);
    put(&mut chunk, AT, "minecraft:stone");
    assert_eq!(taken(&mut chunk), waiting[1..]);
}

/// What only BDS waits for stays with the chunk and is written again while its block
/// stands; overdue ticks come some at a time, the longest overdue first.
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
    });
    let mut waiting = Vec::new();
    let unused = take_pending(&mut chunk, &mut waiting).unwrap();
    assert_eq!(unused.0.random, [wait(kelp, 9_000), wait(cut, 40_000)]);
    let at = |tick| waiting.iter().filter(|(.., ticks)| *ticks == tick).count();
    assert_eq!([1, 2, 3, 4].map(at), [256, 256, 88, 0]);
    put(&mut chunk, cut, "minecraft:water");
    store(&mut chunk, &[], Some(&unused));
    assert_eq!(chunk.pending_ticks().random, [wait(kelp, 9_000)]);
}

/// A tick of concrete powder in a world of BDS is for its fall and its hardening alike.
#[test]
fn powder_of_bds_falls_or_hardens() {
    let mut chunk = chunk();
    let state = put(&mut chunk, AT, "minecraft:red_concrete_powder");
    let queued = vec![PendingTick {
        pos: AT,
        state,
        ticks: 2,
    }];
    let random = Vec::new();
    chunk.set_pending_ticks(PendingTicks { queued, random });
    let both = [(AT, Wait::Liquid, 2), (AT, Wait::Fall, 2)];
    assert_eq!(taken(&mut chunk), both);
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
    // Which ones stay does not depend on the order they are told in.
    let kept = |waiting: &[Waiting]| {
        let mut chunk = chunk();
        store(&mut chunk, waiting, None);
        taken(&mut chunk)
    };
    let mut told = pulses(most + 10);
    let first = kept(&told);
    assert_eq!(first.len(), MAX_RECORDS);
    told.reverse();
    assert_eq!(first, kept(&told));
    told.rotate_left(MAX_RECORDS / 3);
    assert_eq!(first, kept(&told));
    // A chunk another server wrote.
    for (pos, ..) in many(most + 10, Wait::PulseOn) {
        let empty = BlockEntity::from_bedrock_compound(tag::Compound(header(ID, pos)));
        full.set_block_entity(empty.unwrap());
    }
    assert!(taken(&mut full).is_empty());
    assert!(full.block_entities().is_empty());
    store(&mut full, &pulses(most), None);
    assert_eq!(taken(&mut full).len(), MAX_RECORDS);
    let looks: Vec<_> = many(MAX_TICKS as i32 + 10, Wait::Look).collect();
    store(&mut full, &looks, None);
    assert_eq!(full.pending_ticks().queued.len(), MAX_TICKS);
}
