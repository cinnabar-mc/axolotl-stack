//! The queue against what BDS 1.26.51 did and saved (`technical/event_queue*.json`,
//! `testdata/bds-1.26.51-event-queue-saved.json`), and against a machine that asks for
//! thousands of ticks a tick.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::*;

fn recorded(file: &str) -> Value {
    let path = format!(
        "{}/../unastar-data/data/measured/technical/{file}.json",
        env!("CARGO_MANIFEST_DIR"),
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Which numbers of `label` BDS acted on in each tick of a scene.
fn done(scene: &Value, label: &str) -> BTreeMap<u64, BTreeSet<u32>> {
    let mut ticks = BTreeMap::new();
    for row in scene["rows"].as_array().unwrap() {
        if row[1] != label {
            continue;
        }
        let mut numbers = BTreeSet::new();
        for run in row[2][1].as_str().unwrap().split(' ') {
            let (from, to) = run.split_once('-').unwrap_or((run, run));
            numbers.extend(from.parse::<u32>().unwrap()..=to.parse().unwrap());
        }
        assert_eq!(row[2][0].as_u64(), Some(numbers.len() as u64));
        ticks.insert(row[0].as_u64().unwrap(), numbers);
    }
    ticks
}

/// Blocks that wait in one scene: `DIED` and `FELL` are noted, `OTHER` only takes places.
const DIED: u32 = 0;
const FELL: u32 = 1 << 20;
const LATE: u32 = 2 << 20;
const OTHER: u32 = 3 << 20;
/// Coral dies 45 ticks after it was set, and waits as long again when it is dead.
const CORAL: u64 = 45;

/// Play `asked` (in which tick, until which, for what) for 120 ticks.
fn play(asked: &[(u64, u64, u32)]) -> BTreeMap<u32, BTreeMap<u64, BTreeSet<u32>>> {
    let (mut queue, mut held) = (Queue::default(), Held::default());
    let mut all: BTreeMap<u32, BTreeMap<u64, BTreeSet<u32>>> = BTreeMap::new();
    for tick in 0..120 {
        for what in queue.take(tick, PER_TICK, &mut held) {
            let kind = what >> 20 << 20;
            let numbers = all.entry(kind).or_default().entry(tick).or_default();
            numbers.insert(what - kind);
            if kind == DIED || kind == LATE {
                assert!(queue.push(tick + CORAL, OTHER, &mut held));
            }
        }
        for (_, due, what) in asked.iter().filter(|(when, ..)| *when == tick) {
            assert!(queue.push(*due, *what, &mut held));
        }
    }
    all
}

#[test]
fn a_chunk_works_off_its_waits_in_the_very_order_of_bds() {
    let recorded = recorded("event_queue");
    let scene = |name: &str| &recorded["cases"][name];
    let coral = |range: std::ops::Range<u32>, set: u64| {
        range
            .map(move |n| (set, set + CORAL, DIED + n))
            .collect::<Vec<_>>()
    };
    let sand = |count: u32| (0..count).map(|n| (48, 50, FELL + n)).collect::<Vec<_>>();
    let told = |times: u32| {
        let each = (0..times).flat_map(|_| (0..32).map(|n| (48, 50, OTHER + n)));
        [coral(0..100, 5), each.collect()].concat()
    };
    let mut scenes = vec![
        ("field 250 backwards".to_owned(), coral(0..250, 5)),
        ("field 250 shuffled".into(), coral(0..250, 5)),
        (
            "field in two ticks".into(),
            [coral(250..500, 5), coral(0..250, 6)].concat(),
        ),
        (
            "field 1000 and later ones".into(),
            [
                coral(0..1000, 5),
                (0..5)
                    .map(|n| (6 + u64::from(n), 6 + u64::from(n) + CORAL, LATE + n))
                    .collect(),
            ]
            .concat(),
        ),
        (
            "mix coral 80 and sand 80".into(),
            [coral(0..80, 5), sand(80)].concat(),
        ),
        (
            "mix coral 250 and sand 80".into(),
            [coral(0..250, 5), sand(80)].concat(),
        ),
        ("mix sand 250".into(), sand(250)),
        // The same corals again, 25 ticks later: the first waits end them.
        (
            "set again".into(),
            [
                coral(0..300, 5),
                (0..200).map(|n| (30, 30 + CORAL, OTHER + n)).collect(),
            ]
            .concat(),
        ),
        ("poke 0".into(), told(0)),
        ("poke 1".into(), told(1)),
        ("poke 3".into(), told(3)),
    ];
    for count in [50, 99, 100, 101, 250, 1000] {
        scenes.push((format!("field {count}"), coral(0..count, 5)));
    }
    for (name, asked) in scenes {
        let ours = play(&asked);
        for (label, kind) in [("died", DIED), ("fell", FELL), ("late", LATE)] {
            let ours = ours.get(&kind).cloned().unwrap_or_default();
            assert_eq!(ours, done(scene(&name), label), "{name}: {label}");
        }
    }
    // Blocks that are gone take their places all the same.
    for name in ["gone to air", "gone to stone"] {
        let mut ours = play(&coral(0..300, 5)).remove(&DIED).unwrap();
        for numbers in ours.values_mut() {
            numbers.retain(|n| *n >= 200);
        }
        ours.retain(|_, numbers| !numbers.is_empty());
        let mut bds = done(scene(name), "died");
        assert_eq!(bds.remove(&30).map(|gone| gone.len()), Some(200));
        // A block that is gone asks for nothing more, which moves nobody in these ticks.
        assert_eq!(ours, bds, "{name}");
    }
}

/// `(ticks left, what)` of a chunk BDS saved, in its order, with numbers for the places.
fn saved(chunk: &str) -> (Vec<(i64, u32)>, u64) {
    let text = include_str!("../testdata/bds-1.26.51-event-queue-saved.json");
    let chunk = &serde_json::from_str::<Value>(text).unwrap()[chunk];
    let place = |at: &Value| {
        let [x, y, z] = [0, 1, 2].map(|i| at[i].as_i64().unwrap());
        (x / 2 + z / 2 * 8 + (y + 60) / 2 * 48) as u32
    };
    let first = (chunk["first"].as_array().unwrap().iter())
        .map(|wait| (wait[2].as_i64().unwrap(), place(&wait[0])))
        .collect();
    (first, chunk["waits"].as_u64().unwrap())
}

/// BDS saves the array of its heap: 250 corals that wait for their time come in the order
/// they would have come without the stop.
#[test]
fn a_queue_goes_on_from_the_list_bds_saved() {
    let (first, waits) = saved("2 0 0x33");
    assert_eq!(first.len() as u64, waits);
    let mut queue = Queue::decode(&first, None).unwrap();
    let mut held = Held::default();
    assert!(queue.adopt(&mut held));
    queue.begin_at(1000);
    let kept: Vec<_> = queue.heap().map(|(due, what)| (due - 1000, what)).collect();
    assert_eq!(kept, first, "nothing moved");
    let bds = done(&recorded("event_queue_stop")["cases"]["waiting@2"], "died");
    let ours: Vec<BTreeSet<u32>> = (1022..1025)
        .map(|now| {
            let taken = queue.take(now, PER_TICK, &mut held);
            for _ in &taken {
                assert!(queue.push(now + CORAL, OTHER, &mut held));
            }
            taken.into_iter().collect()
        })
        .collect();
    assert_eq!(ours, bds.into_values().collect::<Vec<_>>());
}

/// 3,000 told blocks of sand are 3,000 waits; what a chunk holds more than once stays so.
#[test]
fn waits_over_the_exact_ones_are_packed_and_none_is_lost() {
    let mut held = Held {
        exact: EXACT,
        packed: 0,
    };
    let (mut queue, exact) = (Queue::default(), EXACT_IN_CHUNK as u32);
    let mut asked = BTreeMap::new();
    for n in 0..20_000u32 {
        let what = n * 7919 % 5000;
        let due = 10 + u64::from(n * 31 % 40);
        assert!(queue.push(due, what, &mut held));
        *asked.entry((due, what)).or_insert(0) += 1;
    }
    assert_eq!(queue.heap().len(), exact as usize);
    assert_eq!(queue.len(), 20_000);
    let mut tally = BTreeMap::new();
    queue.tally(|what, times| *tally.entry(what).or_insert(0) += times);
    assert_eq!(tally.values().sum::<u64>(), 20_000);
    let mut came = BTreeMap::new();
    let mut now = 9;
    let mut last = 0;
    assert!(queue.take(now, PER_TICK, &mut held).is_empty());
    while !queue.is_empty() {
        now += 1;
        // Over a stop in the middle, too.
        if now == 100 {
            let first: Vec<(i64, u32)> = queue
                .heap()
                .take(1000)
                .map(|(due, what)| (due - now as i64, what))
                .collect();
            let rest = queue.encode_rest(1000, now);
            let before = queue.len();
            let mut again = Queue::decode(&first, Some(&rest)).unwrap();
            again.begin_at(now);
            assert_eq!(again.len(), before);
            assert_eq!(again.heap, {
                let shift = again.heap[0].0 as i64 - queue.heap[0].0 as i64;
                let moved = queue.heap.iter();
                moved
                    .map(|(due, what)| ((*due as i64 + shift) as u32, *what))
                    .collect::<Vec<_>>()
            });
            assert_eq!(again.bytes, queue.bytes);
            let mut left = 0;
            again.tally(|_, times| left += times);
            assert_eq!(left, before);
            queue.clear(&mut held);
            assert!(again.adopt(&mut held));
            queue = again;
            assert!(Queue::decode(&first, Some(&rest[..rest.len() - 1])).is_none());
        }
        let taken = queue.take(now, PER_TICK, &mut held);
        assert!(taken.len() == PER_TICK || now < 50 || queue.is_empty());
        for what in taken {
            *came.entry(what).or_insert(0) += 1;
        }
        // Never one before its time.
        let over: u64 = asked
            .iter()
            .filter(|((due, _), _)| *due <= now)
            .map(|(_, n)| *n)
            .sum();
        last += PER_TICK as u64;
        assert!(came.values().sum::<u64>() <= over.min(last));
    }
    let mut wanted = BTreeMap::new();
    for ((_, what), count) in asked {
        *wanted.entry(what).or_insert(0) += count;
    }
    assert_eq!(came, wanted);
    let none = Held {
        exact: EXACT,
        packed: 0,
    };
    assert_eq!(held, none);
}

/// A machine that asks for `each` waits a tick for `ticks` ticks, in four patterns by turns.
/// The bytes its queue takes besides the exact waits, and the longest tick.
fn machine(each: u32, ticks: u64) -> (usize, std::time::Duration) {
    let mut held = Held::default();
    let mut queue = Queue::default();
    let mut taken = 0;
    let mut longest = std::time::Duration::ZERO;
    for now in 0..ticks {
        let began = std::time::Instant::now();
        for n in 0..each {
            assert!(queue.push(now + 2, n * 13 + (now % 4) as u32, &mut held));
        }
        taken += queue.take(now, PER_TICK, &mut held).len() as u64;
        longest = longest.max(began.elapsed());
    }
    assert_eq!(queue.len(), ticks * u64::from(each) - taken, "none is lost");
    assert_eq!(taken, (ticks - 2) * PER_TICK as u64);
    assert!(queue.heap().len() >= EXACT - PER_TICK);
    let packed = queue.packed_bytes();
    queue.clear(&mut held);
    assert_eq!(held, Held::default());
    (packed, longest)
}

#[test]
fn a_machine_adds_four_bytes_a_tick_to_the_queue() {
    let (packed, _) = machine(5000, 1000);
    assert!(packed < 80 << 10, "{packed}");
}

/// 72,000 ticks: `cargo test -p unastar --lib --release an_hour_of_a_machine -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn an_hour_of_a_machine() {
    let (packed, longest) = machine(5000, 72_000);
    println!("360,000,000 waits asked for: {packed} bytes packed, longest tick {longest:?}");
    assert!(packed < 1 << 20);
}

/// Waits that never repeat cannot be packed well: the chunk refuses them at its limit, works
/// off what it has, and takes new ones as soon as there is room.
#[test]
fn a_queue_takes_no_more_at_its_limit() {
    let mut held = Held {
        exact: EXACT,
        packed: 0,
    };
    let mut queue = Queue::default();
    let (mut state, mut refused) = (1u32, 0u64);
    let mut now = 0;
    while refused == 0 {
        for _ in 0..50_000 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            refused += u64::from(!queue.push(now + 2, state >> 4, &mut held));
        }
        now += 1;
        queue.take(now, PER_TICK, &mut held);
    }
    // A list that is packed late may go a little over.
    assert!(queue.packed_bytes() <= PACKED_IN_CHUNK + 2 * LIST_COST);
    assert!(queue.len() > 500_000);
    while !queue.push(now + 2, 1, &mut held) {
        now += 1;
        assert_eq!(queue.take(now, PER_TICK, &mut held).len(), PER_TICK);
        assert!(now < 1000, "it never has room again");
    }
    queue.clear(&mut held);
    assert_eq!(held.packed, 0);
}
