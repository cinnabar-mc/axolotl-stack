//! The order of the chunks against the BDS 1.26.51 recordings
//! `technical/chunks.json` and `technical/chunks_player.json`: for each tick in
//! which it changed, the order in which command blocks, one or more a chunk, ran.

use std::collections::BTreeSet;

use serde_json::Value;

use super::*;
use crate::command::exec::test_support::Harness;

/// The runs of a recording: in which ticks another order began, and that order.
type Run = Vec<(u64, Vec<Column>)>;

fn runs(file: &str, chunk: impl Fn(&str) -> Option<Column>) -> Vec<Run> {
    let path = format!(
        "{}/../unastar-data/data/measured/technical/{file}.json",
        env!("CARGO_MANIFEST_DIR"),
    );
    let recorded: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let case = &recorded["cases"]["chunks"];
    let changes = |rows: &Value| -> Run {
        rows.as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let order = row[2].as_str().unwrap().split(' ');
                (row[0].as_u64().unwrap(), order.filter_map(&chunk).collect())
            })
            .collect()
    };
    let both = changes(&case["rows"]);
    case["only"]
        .as_array()
        .unwrap()
        .iter()
        .map(|only| {
            let mut run = [both.clone(), changes(only)].concat();
            run.sort_by_key(|(tick, _)| *tick);
            run
        })
        .collect()
}

/// The ticks from `ticks` in which `order` had another order than before.
fn changes(order: &mut ChunkOrder, ticking: &[Column], beside_players: bool, ticks: u64) -> Run {
    let mut run = Run::new();
    for tick in 0..ticks {
        order.next(ticking.to_vec(), beside_players);
        if run.last().is_none_or(|(_, last)| last != order.order()) {
            run.push((tick, order.order().to_vec()));
        }
    }
    run
}

fn set(chunks: &[Column]) -> BTreeSet<Column> {
    chunks.iter().copied().collect()
}

#[test]
fn chunks_of_areas_go_by_z_then_x_but_for_one_tick_in_twenty_as_on_bds() {
    // "c31" is the area's fourth chunk by x and second by z; "in1" to "in3" stand in
    // the middle one beside "c22".
    let chunk = |name: &str| {
        let mut digits = name.strip_prefix('c')?.chars().map(|c| c.to_digit(10));
        Some((digits.next()?? as i32, digits.next()?? as i32))
    };
    for bds in runs("chunks", chunk) {
        let fixed = &bds[0].1;
        let odd: Vec<u64> = bds
            .iter()
            .filter(|(_, order)| order != fixed)
            .map(|(tick, _)| *tick)
            .collect();
        assert!(odd.len() >= 4);
        assert!(odd.windows(2).all(|pair| pair[1] - pair[0] == ORDER_KEPT));
        for tick in &odd {
            // The fixed order is back in the very next tick.
            assert!(bds.contains(&(tick + 1, fixed.clone())));
        }

        let mut order = ChunkOrder::seeded(3);
        let ours = changes(&mut order, fixed, false, 100);
        assert_eq!(&ours[0].1, fixed);
        let ours_odd: Vec<u64> = ours
            .iter()
            .filter(|(_, order)| order != fixed)
            .map(|(tick, _)| *tick)
            .collect();
        assert_eq!(ours_odd, [19, 39, 59, 79, 99]);
        assert!(ours.contains(&(20, fixed.clone())));
    }
}

#[test]
fn chunks_around_a_player_keep_a_random_order_for_twenty_ticks_as_on_bds() {
    let chunk = |spot: &str| {
        let (x, z) = spot.split_once(',')?;
        Some((x.parse().ok()?, z.parse().ok()?))
    };
    for bds in runs("chunks_player", chunk) {
        // The player stands for 80 ticks, then is two chunks on.
        let standing: Run = bds.iter().filter(|(tick, _)| *tick < 80).cloned().collect();
        assert_eq!(standing.len(), 5);
        assert!(
            standing[1..]
                .windows(2)
                .all(|pair| pair[1].0 - pair[0].0 == ORDER_KEPT)
        );
        let ticking = set(&standing[0].1);
        assert!(standing.iter().all(|(_, order)| set(order) == ticking));

        let mut order = ChunkOrder::seeded(3);
        let first: Vec<Column> = ticking.iter().copied().collect();
        let ours = changes(&mut order, &first, true, 80);
        let ticks: Vec<u64> = ours.iter().map(|(tick, _)| *tick).collect();
        assert_eq!(ticks, [0, 19, 39, 59, 79]);
        assert!(ours.iter().all(|(_, order)| set(order) == ticking));

        // Another set of chunks has another order at once, and the 20 ticks run on.
        let gone: Vec<&(u64, Vec<Column>)> = bds.iter().filter(|(tick, _)| *tick >= 80).collect();
        assert!(gone.len() > 3);
        let moved: Vec<Column> = set(&gone[1].1).into_iter().collect();
        assert_ne!(moved, first);
        let ours = changes(&mut order, &moved, true, 40);
        let ticks: Vec<u64> = ours.iter().map(|(tick, _)| *tick).collect();
        assert_eq!(ticks, [0, 19, 39]);
        assert_eq!(
            (gone[2].0 - standing[4].0) % ORDER_KEPT,
            0,
            "the clock did not begin anew"
        );
    }
}

#[test]
fn a_chunk_whose_turn_is_to_come_is_a_tick_behind() {
    let mut order = ChunkOrder::seeded(0);
    order.next(vec![(0, 0), (1, 0)], false);
    assert_eq!(order.clock().of((1, 0)), 1);
    order.turn(Some(0));
    assert_eq!(order.clock().of((0, 0)), 1);
    assert_eq!(order.clock().of((1, 0)), 0);
    order.turn(Some(1));
    assert_eq!(order.clock().of((0, 0)), 1);
    assert_eq!(order.clock().of((1, 0)), 1);
    assert_eq!(order.clock().of((9, 9)), 0, "it does not tick");
}

#[test]
fn waits_come_by_time_then_in_the_order_they_were_added() {
    let mut waits = Waits::default();
    let [a, b, c] = [0, 1, 2].map(|x| IVec3::new(x, 0, 0));
    waits.add(a, 5);
    waits.add(b, 4);
    waits.add(c, 4);
    waits.add(IVec3::X * 16, 4);
    assert!(waits.take((0, 0), 3).is_empty());
    assert_eq!(waits.take((0, 0), 9), [b, c, a]);
    assert_eq!(waits.chunks(), [(1, 0)]);
}

#[test]
fn chunks_that_are_not_loaded_keep_only_so_many_waits() {
    let mut waits = Waits::default();
    for y in 0..=MAX_AWAY as i32 {
        waits.add(IVec3::Y * y, 1);
    }
    waits.add(IVec3::X * 16, 1);
    assert_eq!(waits.unloaded((0, 0)).len(), MAX_AWAY + 1);
    assert!(waits.unloaded((1, 0)).is_empty());
    assert!(waits.unloaded((1, 0)).is_empty(), "counted once");
    assert_eq!(waits.away_total, 1);
    waits.loaded((1, 0));
    assert_eq!(waits.away_total, 0);
    assert_eq!(waits.take((1, 0), 1).len(), 1);
}

/// Sand that lost its ground in a chunk that does not tick falls in the first tick
/// the chunk is back (BDS 1.26.51, `technical-bds-1.26.51.md`, L2).
#[test]
fn what_is_overdue_comes_in_the_first_tick_a_chunk_is_back() {
    let mut h = Harness::new();
    let world = h.world();
    let chunk = world.resource::<ChunkManager>().get_by_coords(0, 0);
    let chunk = chunk.expect("the harness has it loaded");
    let ticks = |ticking| {
        let mut flags = ChunkStateFlags::default();
        flags.set_ticking(ticking);
        flags
    };
    let sand = IVec3::new(8, 70, 8);
    let state = *crate::world::chunk::blocks::SAND;
    world.entity_mut(chunk).insert(ticks(false));
    super::super::blocks::set_block(world, sand, state, true);
    let block = |world: &World| {
        use crate::entity::systems::BlockSource;
        world.block_at(sand)
    };
    for _ in 0..5 {
        tick_chunks(world);
    }
    assert_eq!(block(world), Some(state));
    world.entity_mut(chunk).insert(ticks(true));
    tick_chunks(world);
    assert_eq!(block(world), Some(*crate::world::chunk::blocks::AIR));
}
