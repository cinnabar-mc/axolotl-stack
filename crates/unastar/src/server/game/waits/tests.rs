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
    take_out(chunk, &mut all);
    all.sort_by_key(|(pos, wait, ticks)| (pos.to_array(), *wait, *ticks));
    all
}

/// One record a block, whatever it waits for, and the sooner of two looks.
#[test]
fn waits_come_back_as_they_were_stored() {
    let mut chunk = chunk();
    let lava = AT + IVec3::Y;
    let waiting = vec![
        (AT, Wait::Look, 30),
        (AT, Wait::Look, 7),
        (AT, Wait::PulseOff, 2),
        (lava, Wait::Liquid, 12),
    ];
    store(&mut chunk, &waiting);
    assert_eq!(chunk.block_entities().len(), 2);
    let back = [
        (AT, Wait::Look, 7),
        (AT, Wait::PulseOff, 2),
        (lava, Wait::Liquid, 12),
    ];
    assert_eq!(taken(&mut chunk), back);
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
    let waiting = vec![(AT, Wait::Liquid, 5)];
    store(&mut chunk, &waiting);
    assert_eq!(chunk.block_entities().len(), 1);
    assert_ne!(plain(&chunk), before);
    assert_eq!(taken(&mut chunk), waiting);
    assert_eq!(plain(&chunk), before);
}

/// A chunk is written with so many records and gives up no more, with those that say
/// nothing gone as well.
#[test]
fn records_have_a_limit() {
    let many = |count: i32| {
        (0..count).map(|i| {
            let pos = IVec3::new(
                16 + (i & 15),
                Chunk::STORAGE.start + (i >> 8),
                -16 + ((i >> 4) & 15),
            );
            (pos, Wait::Liquid, 5)
        })
    };
    let most = MAX_RECORDS as i32;
    let mut full = chunk();
    store(&mut full, &many(most + 10).collect::<Vec<_>>());
    assert_eq!(full.block_entities().len(), MAX_RECORDS);
    // A chunk another server wrote.
    for (pos, ..) in many(most + 10) {
        let empty = BlockEntity::from_bedrock_compound(tag::Compound(header(ID, pos)));
        full.set_block_entity(empty.unwrap());
    }
    assert!(taken(&mut full).is_empty());
    assert!(full.block_entities().is_empty());
    store(&mut full, &many(most).collect::<Vec<_>>());
    assert_eq!(taken(&mut full).len(), MAX_RECORDS);
}
