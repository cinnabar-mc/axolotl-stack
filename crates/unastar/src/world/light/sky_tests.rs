//! Sky light from the side, against light worked out cell by cell.

use super::sky::SkyLight;
use super::tests::{Chunks, FACES, id, nine_columns, put};
use super::*;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

/// Heights the reference covers: open sky above, solid ground below.
const HEIGHTS: std::ops::Range<i32> = 40..90;
const SPAN: i32 = 48;

/// The sky light of every cell of nine columns: from above through each block,
/// then from neighbour to neighbour until nothing changes.
fn reference(chunks: &Chunks) -> impl Fn(IVec3) -> u8 + use<> {
    let index = |at: IVec3| {
        let at = at + IVec3::new(16, -HEIGHTS.start, 16);
        let inside = at.min_element() >= 0 && at.x < SPAN && at.z < SPAN;
        (inside && at.y < HEIGHTS.len() as i32)
            .then(|| ((at.y * SPAN + at.z) * SPAN + at.x) as usize)
    };
    let mut levels = vec![0u8; HEIGHTS.len() * (SPAN * SPAN) as usize];
    let mut loss = levels.clone();
    let mut queue = Vec::new();
    for x in -16..32 {
        for z in -16..32 {
            let mut sky = MAX_LIGHT;
            for y in HEIGHTS.rev() {
                let at = IVec3::new(x, y, z);
                let chunk = &chunks[&(x >> 4, z >> 4)].inner;
                let block = chunk.get_block((x & 15) as u8, y as i16, (z & 15) as u8);
                let dampening = unastar_data::light::of(block).dampening;
                sky = sky.saturating_sub(dampening);
                let cell = index(at).unwrap();
                (levels[cell], loss[cell]) = (sky, dampening.max(1));
                queue.push(at);
            }
        }
    }
    while let Some(at) = queue.pop() {
        let level = levels[index(at).unwrap()];
        for face in FACES {
            let Some(cell) = index(at + face) else {
                continue;
            };
            let entering = level.saturating_sub(loss[cell]);
            if entering > levels[cell] {
                levels[cell] = entering;
                queue.push(at + face);
            }
        }
    }
    move |at| levels[index(at).unwrap()]
}

/// A roof 21 blocks wide over the open: daylight comes in under it, one level
/// less a block, and does not get through walls.
#[test]
fn daylight_comes_in_under_a_roof() {
    let mut chunks = nine_columns();
    let mut sky = SkyLight::default();
    let floor = |x: i32, z: i32| IVec3::new(x, 64, z);
    for x in -2..=18 {
        for z in -16..32 {
            put(&mut chunks, floor(x, z) - IVec3::Y, id("minecraft:stone"));
            put(
                &mut chunks,
                floor(x, z) + IVec3::Y * 2,
                id("minecraft:stone"),
            );
        }
    }
    let read = |sky: &mut SkyLight, chunks: &Chunks, x| sky.level(chunks, floor(x, 8));
    assert_eq!(read(&mut sky, &chunks, -3), 15);
    assert_eq!(read(&mut sky, &chunks, -2), 14);
    assert_eq!(read(&mut sky, &chunks, 3), 9);
    assert_eq!(read(&mut sky, &chunks, 8), 4);
    for z in -16..32 {
        for y in 0..2 {
            put(
                &mut chunks,
                floor(0, z) + IVec3::Y * y,
                id("minecraft:stone"),
            );
        }
    }
    assert_eq!(read(&mut sky, &chunks, 3), 0, "16 blocks from the light");
    assert_eq!(read(&mut sky, &chunks, 8), 4, "from the other side");
    // The other side unloads: its light goes with it.
    let east: Vec<_> = (-1..=1).map(|z| (1, z)).collect();
    for key in east {
        chunks.remove(&key);
    }
    assert_eq!(read(&mut sky, &chunks, 8), 0);
}

/// Random blocks, changed again and again: every read is the reference's.
#[test]
fn reads_equal_the_light_worked_out_cell_by_cell() {
    let mut random = StdRng::seed_from_u64(140);
    let mut chunks = nine_columns();
    let mut sky = SkyLight::default();
    for x in -16..32 {
        for z in -16..32 {
            put(
                &mut chunks,
                IVec3::new(x, HEIGHTS.start, z),
                id("minecraft:stone"),
            );
            // Mostly a roof, so that there is something to go under.
            if random.gen_bool(0.97) {
                put(&mut chunks, IVec3::new(x, 72, z), id("minecraft:stone"));
            }
        }
    }
    let kinds = [
        "stone",
        "stone",
        "stone",
        "air",
        "air",
        "oak_leaves",
        "water",
        "glass",
    ]
    .map(|name| id(&format!("minecraft:{name}")));
    let (mut lit, mut from_the_side) = (0, 0);
    for round in 0..6 {
        for _ in 0..12_000 {
            let at = IVec3::new(
                random.gen_range(-16..32),
                random.gen_range(HEIGHTS.start + 1..74),
                random.gen_range(-16..32),
            );
            let kind = kinds[random.gen_range(0..kinds.len())];
            put(&mut chunks, at, kind);
        }
        let expected = reference(&chunks);
        for _ in 0..4_000 {
            // In the middle column, whose light the nine hold.
            let at = IVec3::new(
                random.gen_range(0..16),
                random.gen_range(HEIGHTS.start..HEIGHTS.end),
                random.gen_range(0..16),
            );
            let level = sky.level(&chunks, at);
            assert_eq!(level, expected(at), "{at} in round {round}");
            let chunk = &chunks[&(0, 0)].inner;
            let above = sky::column_light(chunk, at.x as u8, at.y, at.z as u8);
            lit += u32::from(level > 0);
            from_the_side += u32::from(level > above);
        }
    }
    assert!(lit > 1_000 && from_the_side > 300, "{lit}, {from_the_side}");
}

/// A deep cave costs no search, a second read of a place none either.
#[test]
fn a_read_out_of_reach_or_known_searches_nothing() {
    let mut chunks = nine_columns();
    let mut sky = SkyLight::default();
    for x in -16..32 {
        for z in -16..32 {
            put(&mut chunks, IVec3::new(x, 80, z), id("minecraft:stone"));
        }
    }
    let deep = IVec3::new(8, 40, 8);
    assert_eq!((sky.level(&chunks, deep), sky.visited), (0, 0));
    // A shaft that ends far above it.
    put(&mut chunks, IVec3::new(8, 80, 12), id("minecraft:air"));
    put(&mut chunks, IVec3::new(8, 60, 12), id("minecraft:stone"));
    assert_eq!((sky.level(&chunks, deep), sky.visited), (0, 0));
    let near = IVec3::new(8, 78, 8);
    assert_eq!(sky.level(&chunks, near), 11);
    let searched = sky.visited;
    assert!(searched > 0);
    assert_eq!(sky.level(&chunks, near), 11);
    assert_eq!(sky.visited, searched);
}
