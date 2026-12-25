//! The records of waits in a chunk; `server/autosave/tests/restarts.rs` takes them
//! through a stop of the server.

use super::*;

const AT: IVec3 = IVec3::new(18, 70, -3);

fn chunk() -> Chunk {
    Chunk::new(1, -1)
}

fn stored(chunk: &Chunk) -> Vec<Waiting> {
    let mut all: Vec<Waiting> = chunk
        .block_entities()
        .iter()
        .filter_map(read)
        .flatten()
        .collect();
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
    store(&mut chunk, waiting);
    assert_eq!(chunk.block_entities().len(), 2);
    let back = [
        (AT, Wait::Look, 7),
        (AT, Wait::PulseOff, 2),
        (lava, Wait::Liquid, 12),
    ];
    assert_eq!(stored(&chunk), back);
}

/// An actor of the world is never replaced, and a chunk takes only so many records.
#[test]
fn records_leave_actors_alone_and_have_a_limit() {
    let mut chunk = chunk();
    let sign = BlockEntity::from_bedrock_compound(tag::Compound(header("Sign", AT))).unwrap();
    chunk.set_block_entity(sign.clone());
    store(&mut chunk, vec![(AT, Wait::Look, 5)]);
    assert_eq!(chunk.block_entities(), std::slice::from_ref(&sign));
    let many = (0..MAX_RECORDS as i32 + 10).map(|i| {
        let pos = IVec3::new(
            16 + (i & 15),
            Chunk::STORAGE.start + (i >> 8),
            -16 + ((i >> 4) & 15),
        );
        (pos, Wait::Liquid, 5)
    });
    store(&mut chunk, many.collect());
    assert_eq!(chunk.block_entities().len(), MAX_RECORDS + 1);
}
