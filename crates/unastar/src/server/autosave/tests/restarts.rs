//! What blocks were waiting for, over a stop of the server: saved to a LevelDB world,
//! read back by another server, and compared with the same place on BDS 1.26.51
//! (`crates/unastar-data/data/measured/technical/restart.json`, `site.js` of the
//! sweep; its TNT, minecart, furnace and hoppers are not rebuilt here).

use serde_json::Value;

use super::*;
use crate::registry::block::StateValue;
use crate::server::game::redstone::Redstone;
use crate::server::game::waits;
use crate::world::ecs::ChunkData;

/// The corner of the site, in the first of four chunks.
const SITE: IVec3 = IVec3::new(0, 20, 0);

pub(super) async fn open(directory: &Path) -> Live {
    let mut live = Live::on_disk(directory).await;
    live.run("gamerule randomtickspeed 0");
    live.run("gamerule domobspawning false");
    for x in -1..=2 {
        for z in -1..=2 {
            live.load_chunk(x, z);
        }
    }
    tick_alone(&mut live);
    live
}

/// Blocks wait only in chunks that tick, and nobody stands here. The area is saved: a
/// restart has it already.
fn tick_alone(live: &mut Live) {
    let _ = live.console("tickingarea add 0 0 0 31 0 31 site");
    let world = live.world();
    for mut flags in world.query::<&mut ChunkStateFlags>().iter_mut(world) {
        flags.set_ticking(true);
    }
}

/// Stop the server as its shutdown does, and start another on its files.
async fn restart(live: Live, directory: &Path) -> Live {
    stop(live).await;
    open(directory).await
}

pub(super) async fn stop(mut live: Live) {
    before_final_save(live.world()).await;
    let saved = live.server.save_and_close_storage().await;
    assert!(saved.is_clean(), "{saved:?}");
}

async fn ticks(live: &mut Live, count: usize) {
    for _ in 0..count {
        live.tick().await;
    }
}

fn set(live: &mut Live, at: [i32; 3], block: &str) {
    let [x, y, z] = (SITE + IVec3::from_array(at)).to_array();
    live.run(&format!("setblock {x} {y} {z} {block}"));
}

fn put(live: &mut Live, at: [i32; 3], slot: usize, item: &str) {
    let [x, y, z] = (SITE + IVec3::from_array(at)).to_array();
    live.run(&format!(
        "replaceitem block {x} {y} {z} slot.container {slot} {item}"
    ));
}

fn floor(live: &mut Live) {
    let (low, high) = (SITE - IVec3::Y, SITE + IVec3::new(31, -1, 31));
    live.run(&format!(
        "fill {} {} {} {} {} {} stone",
        low.x, low.y, low.z, high.x, high.y, high.z
    ));
}

fn name(live: &mut Live, at: [i32; 3]) -> String {
    let state = blocks::block_at(live.world(), (SITE + IVec3::from_array(at)).into());
    let entry = BlockRegistry::vanilla().get_by_runtime_id(state.expect("a loaded chunk"));
    let name = entry.unwrap().string_id.clone();
    name.strip_prefix("minecraft:").unwrap().to_owned()
}

fn bit(live: &mut Live, at: [i32; 3], property: &str) -> bool {
    let state = blocks::block_at(live.world(), (SITE + IVec3::from_array(at)).into()).unwrap();
    let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
    entry.state_value(state, property) == Some(StateValue::Byte(1))
}

fn stones(live: &mut Live, at: [i32; 3]) -> u32 {
    let slots = command_container_slots(live.world(), SITE + IVec3::from_array(at));
    let slots = slots.expect("a container");
    slots.iter().map(|stack| u32::from(stack.count)).sum()
}

const TO_WEST: &str = r#"["minecraft:cardinal_direction"="west","repeater_delay"=3]"#;

/// The site as it stands before anything is started.
fn build(live: &mut Live) {
    floor(live);
    for x in (0..32).step_by(4) {
        set(
            live,
            [x + 1, 0, 1],
            &format!("unpowered_repeater {TO_WEST}"),
        );
        set(live, [x + 2, 0, 1], "redstone_lamp");
        set(live, [x + 1, 0, 4], r#"piston ["facing_direction"=1]"#);
        set(live, [x + 1, 1, 4], "stone");
        set(
            live,
            [x + 1, 0, 7],
            r#"sticky_piston ["facing_direction"=1]"#,
        );
        set(live, [x + 1, 1, 7], "stone");
        set(live, [x, 0, 7], "redstone_block");
        let observer = r#"observer ["minecraft:facing_direction"="west"]"#;
        set(live, [x + 1, 0, 13], observer);
        set(live, [x + 2, 0, 13], "redstone_lamp");
    }
    for x in (12..32).step_by(4) {
        set(live, [x + 1, 0, 19], r#"dropper ["facing_direction"=5]"#);
        set(live, [x + 2, 0, 19], "chest");
        put(live, [x + 1, 0, 19], 0, "stone 5");
    }
    for (x, z) in [(17, 22), (19, 22), (19, 24), (17, 24)] {
        set(live, [x, 0, z], "redstone_wire");
    }
    for (x, z, side) in [
        (18, 22, "west"),
        (19, 23, "north"),
        (18, 24, "east"),
        (17, 23, "south"),
    ] {
        let states = format!(r#"["minecraft:cardinal_direction"="{side}","repeater_delay"=1]"#);
        set(live, [x, 0, z], &format!("unpowered_repeater {states}"));
    }
}

/// Start what the site starts `before` ticks before the stop.
fn begin(live: &mut Live, before: i32) {
    if (1..=8).contains(&before) {
        let x = 4 * (before - 1);
        set(live, [x, 0, 1], "redstone_block");
        set(live, [x, 0, 4], "redstone_block");
        set(live, [x, 0, 7], "glass");
        set(live, [x, 0, 13], "stone");
        if before <= 5 {
            set(live, [x + 12, 0, 19], "redstone_block");
        }
    }
    if let Some(index) = CORAL.iter().position(|(age, _)| *age == before) {
        set(live, [3 * index as i32, 0, 16], "tube_coral_block");
    }
    match before {
        20 => {
            let east = r#"observer ["minecraft:facing_direction"="east"]"#;
            let west = r#"observer ["minecraft:facing_direction"="west"]"#;
            set(live, CLOCK[0], east);
            set(live, CLOCK[1], west);
            set(live, [16, 0, 22], "air");
        }
        24 => set(live, [16, 0, 22], "redstone_block"),
        _ => {}
    }
}

/// How long before the stop each coral was set, and its name in the recording.
const CORAL: [(i32, &str); 5] = [
    (5, "coral5"),
    (15, "coral15"),
    (25, "coral25"),
    (35, "coral35"),
    (43, "coral43"),
];
const CLOCK: [[i32; 3]; 2] = [[11, 0, 22], [12, 0, 22]];
const RING: [[i32; 3]; 4] = [[18, 0, 22], [19, 0, 23], [18, 0, 24], [17, 0, 23]];

/// When `what` first became `block` on BDS after the start.
fn on_bds(recording: &Value, what: &str, block: &str) -> i64 {
    let case = &recording["cases"]["site@2"];
    let rows = case["rows"].as_array().unwrap().iter();
    let rows = rows.chain(case["only"][0].as_array().unwrap());
    rows.filter(|row| row[1] == what && row[0].as_i64() > Some(0))
        .find(|row| match &row[2] {
            Value::String(state) => state.split('[').next() == Some(block),
            held => held[0] == block,
        })
        .unwrap_or_else(|| panic!("{what} never is {block}"))[0]
        .as_i64()
        .unwrap()
}

#[test]
fn a_site_goes_on_after_a_restart_as_on_bds() {
    on_big_stack(|| async {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/measured/technical/restart.json"
        );
        let recording: Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let mut live = open(directory.path()).await;
        build(&mut live);
        ticks(&mut live, 20).await;
        // The stop comes after a tick without an update, as it did on BDS: the last
        // two droppers had not seen their power.
        let lead = 45;
        if (live.world().resource::<Redstone>().ticks() + lead).is_multiple_of(2) {
            live.tick().await;
        }
        for before in (1..=lead as i32).rev() {
            begin(&mut live, before);
            live.tick().await;
        }
        let mut live = restart(live, directory.path()).await;

        // The first tick each block became what it became, and how often the clock
        // and the ring turned on.
        let mut first: HashMap<(String, String), i64> = HashMap::new();
        let mut turns = [0; 6];
        let mut on = [false; 6];
        for tick in 1..=45i64 {
            live.tick().await;
            let mut note = |what: String, is: String| {
                first.entry((what, is)).or_insert(tick);
            };
            for k in 1..=8 {
                let x = 4 * (k - 1);
                note(format!("repeater{k}"), name(&mut live, [x + 1, 0, 1]));
                note(format!("lamp{k}"), name(&mut live, [x + 2, 0, 1]));
                note(format!("push{k} low"), name(&mut live, [x + 1, 1, 4]));
                note(format!("push{k} high"), name(&mut live, [x + 1, 2, 4]));
                note(format!("pull{k} low"), name(&mut live, [x + 1, 1, 7]));
                note(format!("pull{k} high"), name(&mut live, [x + 1, 2, 7]));
                if tick == 8 {
                    assert!(
                        !bit(&mut live, [x + 1, 0, 13], "powered_bit"),
                        "observer {k}"
                    );
                }
            }
            for k in 1..=5 {
                let held = stones(&mut live, [4 * k + 10, 0, 19]);
                assert!(held <= 1, "dropper {k} fired once");
                if held == 1 {
                    note(format!("in dropped{k}"), "stone*1".into());
                }
            }
            for (index, (_, coral)) in CORAL.iter().enumerate() {
                note((*coral).into(), name(&mut live, [3 * index as i32, 0, 16]));
            }
            for (index, at) in CLOCK.into_iter().chain(RING).enumerate() {
                let now = if index < 2 {
                    bit(&mut live, at, "powered_bit")
                } else {
                    name(&mut live, at) == "powered_repeater"
                };
                turns[index] += i32::from(now && !on[index]);
                on[index] = now;
            }
        }
        let ours = |what: &str, block: &str| {
            let key = (what.to_owned(), block.to_owned());
            *first
                .get(&key)
                .unwrap_or_else(|| panic!("{what} never is {block}"))
        };
        let mut wrong = Vec::new();
        let mut same = |what: String, block: &str, within: i64| {
            let (ours, bds) = (ours(&what, block), on_bds(&recording, &what, block));
            if (ours - bds).abs() > within {
                wrong.push(format!("{what} is {block} at {ours}, on BDS at {bds}"));
            }
        };
        for k in 1..=8 {
            same(format!("repeater{k}"), "powered_repeater", 0);
            same(format!("lamp{k}"), "lit_redstone_lamp", 1);
            // Those that were moving at the stop have landed at once.
            same(format!("push{k} high"), "stone", if k <= 2 { 0 } else { 4 });
            same(format!("pull{k} low"), "stone", if k <= 2 { 0 } else { 4 });
        }
        for k in 1..=5 {
            same(format!("in dropped{k}"), "stone*1", 0);
        }
        for (_, coral) in CORAL {
            same(coral.into(), "dead_tube_coral_block", 1);
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        // A period of 6 and one of 16 ticks.
        assert!(
            turns[..2].iter().all(|turns| *turns >= 6),
            "clock {turns:?}"
        );
        assert!(turns[2..].iter().all(|turns| *turns >= 2), "ring {turns:?}");
    });
}

/// Nothing that has its power sets anything off when it loads, however often.
#[test]
fn a_circuit_at_rest_stays_at_rest_over_restarts() {
    on_big_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        let mut live = open(directory.path()).await;
        floor(&mut live);
        // A bulb, a bell and a door that was closed by hand, each beside power.
        for x in [1, 5, 9] {
            set(&mut live, [x, 0, 1], "redstone_block");
        }
        set(&mut live, [2, 0, 1], "copper_bulb");
        set(&mut live, [6, 0, 1], "bell");
        set(&mut live, [10, 0, 1], "trapdoor");
        ticks(&mut live, 6).await;
        assert!(bit(&mut live, [2, 0, 1], "lit"));
        set(&mut live, [10, 0, 1], r#"trapdoor ["open_bit"=false]"#);
        // Chest, two comparators and a dropper in a row over a chunk border.
        let east = r#"unpowered_comparator ["minecraft:cardinal_direction"="west"]"#;
        set(&mut live, [15, 0, 5], "chest");
        put(&mut live, [15, 0, 5], 0, "stone 64");
        set(&mut live, [18, 0, 5], r#"dropper ["facing_direction"=1]"#);
        put(&mut live, [18, 0, 5], 0, "stone 9");
        set(&mut live, [17, 0, 5], east);
        set(&mut live, [16, 0, 5], east);
        ticks(&mut live, 30).await;
        let look = |live: &mut Live| {
            [
                (1, bit(live, [2, 0, 1], "lit")),
                (2, bit(live, [6, 0, 1], "toggle_bit")),
                (3, bit(live, [10, 0, 1], "open_bit")),
                (4, bit(live, [18, 0, 5], "triggered_bit")),
                (5, bit(live, [16, 0, 5], "output_lit_bit")),
                (6, bit(live, [17, 0, 5], "output_lit_bit")),
            ]
        };
        let before = (look(&mut live), stones(&mut live, [18, 0, 5]));
        assert!(before.0[3].1, "the dropper has its power");
        for _ in 0..2 {
            stop(live).await;
            // The chunk with the dropper comes before the one with the chest.
            live = Live::on_disk(directory.path()).await;
            live.load_chunk(1, 0);
            ticks(&mut live, 10).await;
            for (x, z) in [(0, 0), (2, 0), (0, 1), (1, 1), (0, -1), (1, -1), (-1, 0)] {
                live.load_chunk(x, z);
            }
            for _ in 0..12 {
                live.tick().await;
                assert_eq!((look(&mut live), stones(&mut live, [18, 0, 5])), before);
            }
        }
    });
}

/// Two stops, one after the other, take nothing from what a button and water had left
/// and give nothing back.
#[test]
fn waits_go_on_with_what_was_left() {
    /// The ticks until the button pops up and until the water flows on, over stops
    /// after `stops` of them.
    async fn waited(stops: &[usize]) -> [usize; 2] {
        let directory = tempfile::tempdir().unwrap();
        let mut live = open(directory.path()).await;
        floor(&mut live);
        ticks(&mut live, 3).await;
        let button = r#"stone_button ["facing_direction"=1,"button_pressed_bit"=true]"#;
        set(&mut live, [3, 0, 3], button);
        let at = SITE + IVec3::new(3, 0, 3);
        crate::server::game::scheduled::schedule(live.world(), at, 20);
        // Water a command sets stays still until something beside it changes.
        set(&mut live, [20, 0, 15], "water");
        set(&mut live, [20, 1, 15], "stone");
        let mut done = [0; 2];
        for tick in 1..=30 {
            live.tick().await;
            if !bit(&mut live, [3, 0, 3], "button_pressed_bit") && done[0] == 0 {
                done[0] = tick;
            }
            if name(&mut live, [21, 0, 15]) == "water" && done[1] == 0 {
                done[1] = tick;
            }
            if stops.contains(&tick) {
                live = restart(live, directory.path()).await;
                let world = live.world();
                let clean = world
                    .query::<&ChunkData>()
                    .iter(world)
                    .all(|chunk| chunk.inner.block_entities().is_empty());
                assert!(clean, "no record stays in a chunk");
            }
        }
        done
    }
    on_big_stack(|| async {
        let through = waited(&[]).await;
        assert_eq!(through[0], 20);
        assert!((4..=5).contains(&through[1]), "{through:?}");
        // The second stop comes with nothing new: only time has passed.
        assert_eq!(waited(&[2, 3]).await, through);
        assert_eq!(waited(&[7, 12]).await, through);
    });
}

/// Power that came or went right before a stop does its work once, whichever tick the
/// stop comes in: before the circuit saw it, when it has decided and not yet acted
/// (the tick after), or when it has acted.
#[test]
fn what_the_last_ticks_powered_acts_once() {
    async fn stopped_after(late: usize) {
        let directory = tempfile::tempdir().unwrap();
        let mut live = open(directory.path()).await;
        floor(&mut live);
        set(&mut live, [2, 0, 1], "bell");
        set(&mut live, [6, 0, 1], "trapdoor");
        set(&mut live, [10, 0, 1], "trapdoor");
        set(&mut live, [9, 0, 1], "redstone_block");
        set(&mut live, [14, 0, 1], "tnt");
        set(&mut live, [18, 0, 1], "copper_bulb");
        // A chest that gets its first item, a comparator and a bell.
        set(&mut live, [2, 0, 5], "chest");
        let west = r#"unpowered_comparator ["minecraft:cardinal_direction"="west"]"#;
        set(&mut live, [3, 0, 5], west);
        set(&mut live, [4, 0, 5], "bell");
        ticks(&mut live, 10).await;
        assert!(bit(&mut live, [10, 0, 1], "open_bit"));
        let bells = [[2, 0, 1], [4, 0, 5]];
        let rung = bells.map(|bell| bit(&mut live, bell, "toggle_bit"));
        for x in [1, 5, 13, 17] {
            set(&mut live, [x, 0, 1], "redstone_block");
        }
        set(&mut live, [9, 0, 1], "stone");
        put(&mut live, [2, 0, 5], 0, "stone 64");
        ticks(&mut live, late).await;
        // The second stop finds nothing left to do.
        for _ in 0..2 {
            live = restart(live, directory.path()).await;
            ticks(&mut live, 10).await;
            for (bell, rung) in bells.into_iter().zip(rung) {
                let now = bit(&mut live, bell, "toggle_bit");
                assert_ne!(now, rung, "{late}: the bell at {bell:?} rang once");
            }
            assert!(bit(&mut live, [6, 0, 1], "open_bit"), "{late}");
            assert!(!bit(&mut live, [10, 0, 1], "open_bit"), "{late}");
            assert!(bit(&mut live, [18, 0, 1], "lit"), "{late}");
            assert!(bit(&mut live, [3, 0, 5], "output_lit_bit"), "{late}");
            assert_eq!(name(&mut live, [14, 0, 1]), "air", "{late}: the TNT is lit");
        }
    }
    on_big_stack(|| async {
        for late in 0..6 {
            stopped_after(late).await;
        }
    });
}

/// A chunk that unloads leaves nothing of its circuit behind.
#[test]
fn an_unloaded_circuit_is_forgotten() {
    on_big_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        let mut live = open(directory.path()).await;
        floor(&mut live);
        ticks(&mut live, 4).await;
        let parts = |live: &mut Live| live.world().resource::<Redstone>().parts();
        let before = parts(&mut live);
        set(&mut live, [5, 0, 5], "redstone_block");
        set(&mut live, [6, 0, 5], "redstone_lamp");
        ticks(&mut live, 4).await;
        assert_eq!(parts(&mut live), before + 2);
        // A ticking area would keep the chunk.
        live.run("tickingarea remove site");
        let chunk = live.load_chunk(0, 0);
        // The floor and the lamp are somebody's edits: an autosave takes them first.
        live.expire(chunk);
        live.tick_until("the chunk unloads", |live| {
            live.world().get_entity(chunk).is_err()
        })
        .await;
        ticks(&mut live, 2).await;
        assert_eq!(parts(&mut live), before);
        live.load_chunk(0, 0);
        ticks(&mut live, 4).await;
        assert_eq!(parts(&mut live), before + 2);
    });
}

/// A backup has what waits as it is, also in a chunk where only time passed; a pass
/// of the autosave leaves such a chunk alone.
#[test]
fn a_hold_writes_what_only_time_changed() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        live.autosave().interval = None;
        let chunk = live.load_chunk(0, 0);
        live.run("gamerule randomtickspeed 0");
        live.run("gamerule domobspawning false");
        // Stone has nothing to do at its look, and drops nothing that would move: only
        // time passes in the chunk.
        live.set_block(3, "stone");
        tick_alone(&mut live);
        let waits_here = IVec3::new(3, 20, 1);
        crate::server::game::scheduled::schedule(live.world(), waits_here, 400);
        live.pass().await;
        let stored = || {
            let stored = store.stored.lock();
            let records = waits::records(&stored.chunks[&(0, 0)].0);
            records
                .iter()
                .map(|&(pos, _, ticks)| (pos, ticks))
                .collect::<Vec<_>>()
        };
        let first = stored();
        assert!(
            matches!(first[..], [(pos, 300..=400)] if pos == waits_here),
            "{first:?}"
        );
        assert!(!live.is_dirty(chunk));
        ticks(&mut live, 5).await;
        live.pass().await;
        assert_eq!(stored(), first, "no write for the sake of a wait");
        live.run("save hold");
        live.tick_until("the files are ready", |live| {
            live.console("save query").is_success()
        })
        .await;
        let second = stored();
        assert!(second[0].1 + 5 <= first[0].1, "{second:?} after {first:?}");
        // Once it is over, the next backup has no record of it.
        live.run("save resume");
        ticks(&mut live, 420).await;
        live.finish_pass().await;
        assert!(!live.is_dirty(chunk));
        live.run("save hold");
        live.tick_until("the files are ready", |live| {
            live.console("save query").is_success()
        })
        .await;
        assert_eq!(stored(), []);
    });
}

/// What waits is found once for all chunks of a final save, and once a tick in a pass.
#[test]
fn many_chunks_are_saved_with_one_look_at_what_waits() {
    use crate::server::game::waits::Reckoned;
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store);
        live.autosave().interval = None;
        live.world().init_resource::<Reckoned>();
        let looks = |live: &mut Live| {
            let reckoned = &live.world().resource::<Reckoned>().0;
            reckoned.load(Ordering::Relaxed)
        };
        let chunks: Vec<Entity> = (0..12).map(|x| live.load_chunk(x, 0)).collect();
        for x in 0..12 {
            live.set_block(16 * x + 1, "redstone_block");
            live.set_block(16 * x + 2, "redstone_lamp");
        }
        ticks(&mut live, 4).await;
        live.autosave().saves_per_tick = 3;
        live.autosave().wait = Some(0);
        let before = looks(&mut live);
        let mut busy = 0;
        while busy == 0 || live.autosave().pass.is_some() {
            let so_far = looks(&mut live);
            live.tick().await;
            assert!(looks(&mut live) <= so_far + 1, "one look a tick");
            busy += 1;
            assert!(busy < 10_000, "the pass never ends");
        }
        assert!(looks(&mut live) > before);
        for chunk in chunks {
            live.touch(chunk);
        }
        before_final_save(live.world()).await;
        let before = looks(&mut live);
        let saved = live.server.save_all_chunks().await;
        assert!(saved.saved >= 12, "{saved:?}");
        assert_eq!(looks(&mut live), before + 1);
    });
}

/// A chunk that is saved in the very tick it loaded keeps what its circuit waited for,
/// and a bell that is to ring in the next tick rings after the start.
#[test]
fn a_stop_right_after_a_start_loses_nothing() {
    on_big_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        let mut live = open(directory.path()).await;
        floor(&mut live);
        ticks(&mut live, 4).await;
        let west = r#"observer ["minecraft:facing_direction"="west"]"#;
        let east = r#"observer ["minecraft:facing_direction"="east"]"#;
        set(&mut live, [5, 0, 5], east);
        set(&mut live, [6, 0, 5], west);
        ticks(&mut live, 20).await;
        // The bell gets its power and waits for the tick after the update.
        set(&mut live, [10, 0, 5], "bell");
        ticks(&mut live, 4).await;
        let rung = bit(&mut live, [10, 0, 5], "toggle_bit");
        set(&mut live, [9, 0, 5], "redstone_block");
        let mut waited = 0;
        while !live.world().resource::<Redstone>().has_bell_waiting() {
            live.tick().await;
            waited += 1;
            assert!(waited < 6, "the bell never waits");
        }
        // Three stops without a tick between them.
        for _ in 0..3 {
            live = restart(live, directory.path()).await;
        }
        let (mut turns, mut on) = (0, false);
        for _ in 0..30 {
            live.tick().await;
            let now = bit(&mut live, [5, 0, 5], "powered_bit");
            turns += i32::from(now && !on);
            on = now;
        }
        assert!(turns >= 4, "the clock runs on: {turns}");
        assert_ne!(bit(&mut live, [10, 0, 5], "toggle_bit"), rung);
    });
}
