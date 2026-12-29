use std::collections::BTreeMap;

use jolyne::valentine::McpePacketData;
use serde::Deserialize;

use super::*;
use crate::command::exec::test_support::Harness;
use crate::ecs::resources::TickCounter;
use crate::server::game::chunk_work::queue::PER_TICK;
use crate::world::chunk::blocks::get_block_id;
use crate::world::rules::Difficulty;
use crate::world::weather::{Weather, WeatherState, set_weather};

/// `testdata/bds-fire.json`.
#[derive(Deserialize)]
struct Recording {
    bare_stone: Ticks<Vec<u64>>,
    netherrack: Ticks<u64>,
    planks: Vec<Planks>,
}

#[derive(Deserialize)]
struct Ticks<T> {
    ticks: T,
}

#[derive(Deserialize)]
struct Planks {
    difficulty: String,
    /// `[tick, [x, y, z], block, age]`, the age only for fire.
    changes: Vec<serde_json::Value>,
}

fn recording() -> Recording {
    serde_json::from_str(include_str!("testdata/bds-fire.json")).expect("the fire recording")
}

const FLOOR: i32 = 64;

fn chunk(world: &World) -> Entity {
    world
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .expect("the harness chunk")
}

/// Whether the harness chunk ticks.
fn set_ticking(world: &mut World, ticking: bool) {
    let chunk = chunk(world);
    let mut flags = ChunkStateFlags::default();
    flags.set_ticking(ticking);
    world.entity_mut(chunk).insert(flags);
}

/// A stone floor over the whole harness chunk, which ticks, and a seeded
/// fire.
fn field(seed: u64) -> Harness {
    let mut h = Harness::new();
    let world = h.world();
    world.insert_resource(FireRandom(StdRng::seed_from_u64(seed)));
    world.insert_resource(Difficulty::Normal);
    set_ticking(world, true);
    for x in 0..16 {
        for z in 0..16 {
            put(world, IVec3::new(x, FLOOR, z), "stone");
        }
    }
    h
}

fn put(world: &mut World, pos: IVec3, name: &str) {
    set_block(
        world,
        pos,
        get_block_id(&format!("minecraft:{name}")),
        false,
    );
}

fn is(world: &World, pos: IVec3, name: &str) -> bool {
    let state = world.block_at(pos).expect("a loaded block");
    let entry = world.registry().get_by_runtime_id(state).unwrap();
    entry.string_id == format!("minecraft:{name}")
}

/// Run the fires for `ticks`, or until `done`; the ticks it took.
fn burn_until(world: &mut World, ticks: u64, mut done: impl FnMut(&World, u64) -> bool) -> u64 {
    for tick in 1..=ticks {
        chunk_work::tick_alone(world);
        if done(world, tick) {
            return tick;
        }
    }
    ticks
}

/// The Kolmogorov-Smirnov distance of two samples.
fn ks_distance(a: &[u64], b: &[u64]) -> f64 {
    let share = |times: &[u64], at: u64| {
        times.iter().filter(|time| **time <= at).count() as f64 / times.len() as f64
    };
    a.iter()
        .chain(b)
        .map(|at| (share(a, *at) - share(b, *at)).abs())
        .fold(0.0, f64::max)
}

fn rule(h: &mut Harness, line: &str) {
    let op = h.player("Rules", true);
    assert!(h.run(op, line).is_success(), "{line}");
}

/// The eight recorded fires on bare stone and 256 of ours go out after times
/// of one distribution (Kolmogorov-Smirnov, p >= 0.01).
#[test]
fn fire_on_bare_stone_goes_out_like_bds() {
    let bds = recording().bare_stone.ticks;
    let mut h = field(1);
    let world = h.world();
    let mut burning: Vec<IVec3> = (0..256)
        .map(|i| IVec3::new(i % 16, FLOOR + 1, i / 16))
        .collect();
    for pos in &burning {
        put(world, *pos, "fire");
    }
    let mut ours = Vec::new();
    burn_until(world, 5000, |world, tick| {
        burning.retain(|pos| {
            let stays = is(world, *pos, "fire");
            if !stays {
                ours.push(tick);
            }
            stays
        });
        burning.is_empty()
    });
    assert!(burning.is_empty(), "{} never went out", burning.len());

    let distance = ks_distance(&bds, &ours);
    let (n, m) = (bds.len() as f64, ours.len() as f64);
    let critical = 1.63 * ((n + m) / (n * m)).sqrt();
    assert!(distance < critical, "{distance} >= {critical}: {ours:?}");
}

/// `measured/technical/fire_ages_3.json`: every age of forty fires on grass and
/// forty on stone, in two sessions at `randomTickSpeed` 3.
#[derive(Deserialize)]
struct Ages {
    cases: BTreeMap<String, AgeCase>,
}

#[derive(Deserialize)]
struct AgeCase {
    /// `[tick, "fire", block]` of each session; the fire is lit at tick 10.
    #[serde(default)]
    only: Vec<Vec<(u64, String, String)>>,
}

/// Three things of the fires at `randomTickSpeed` 3 are BDS's: how many age in
/// the very tick they are lit in, that nothing happens from there until the
/// tenth tick after, and when they go out (Kolmogorov-Smirnov, p >= 0.01).
#[test]
fn fires_keep_the_pace_of_the_random_tick_speed_like_bds() {
    let ages: Ages = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/fire_ages_3.json"
    ))
    .expect("the recorded ages");
    let runs: Vec<Vec<(u64, String)>> = ages
        .cases
        .iter()
        .filter(|(name, _)| !name.starts_with("netherrack"))
        .flat_map(|(_, case)| &case.only)
        .map(|run| {
            let run = run.iter().filter(|(tick, ..)| *tick > 10);
            run.map(|(tick, _, block)| (tick - 10, block.clone()))
                .collect()
        })
        .collect();
    assert_eq!(runs.len(), 160);
    let bds_first = runs.iter().filter(|run| run[0].0 == 1).count();
    let bds_out: Vec<u64> = runs
        .iter()
        .map(|run| {
            let (tick, block) = run.last().unwrap();
            assert_eq!(block, "air");
            *tick
        })
        .collect();

    // As many at once as a chunk runs in a tick, so that none waits for another.
    const LIT: usize = PER_TICK;
    let (mut first, mut out) = (0, Vec::new());
    for seed in [14, 17] {
        let mut h = field(seed);
        rule(&mut h, "/gamerule randomtickspeed 3");
        let world = h.world();
        let mut burning: Vec<IVec3> = (0..LIT as i32)
            .map(|i| IVec3::new(i % 16, FLOOR + 1, i / 16))
            .collect();
        for pos in &burning {
            put(world, *pos, "fire");
        }
        let mut aged = Vec::new();
        burn_until(world, 5000, |world, tick| {
            if tick <= 10 {
                let old = burning
                    .iter()
                    .filter(|pos| world.block_at(**pos).and_then(age_of) != Some(0));
                aged.push(old.count());
            }
            burning.retain(|pos| {
                let stays = is(world, *pos, "fire");
                if !stays {
                    out.push(tick);
                }
                stays
            });
            burning.is_empty()
        });
        assert!(aged.iter().all(|now| *now == aged[0]), "{aged:?}");
        first += aged[0];
    }
    assert_eq!(out.len(), 2 * LIT);
    let next = runs.iter().flatten().map(|(tick, _)| *tick);
    assert!(next.clone().all(|tick| tick == 1 || tick > 10));
    let share = first as f64 / (2 * LIT) as f64 - bds_first as f64 / 160.0;
    // 3.3 standard deviations of the difference of two such samples.
    assert!(share.abs() < 0.165, "{first} of 200, {bds_first} of 160");
    let distance = ks_distance(&bds_out, &out);
    let critical = 1.63 * (360.0f64 / (160.0 * 200.0)).sqrt();
    assert!(distance < critical, "{distance} >= {critical}: {out:?}");
}

/// A fire lit where another went out has its first turn at once too, and only
/// one turn at a time: 64 relit in the middle of the wait age by BDS's third.
#[test]
fn a_fire_lit_again_does_not_wait_for_the_old_ones_turn() {
    let mut h = field(16);
    let world = h.world();
    let fires: Vec<IVec3> = (0..64)
        .map(|i| IVec3::new(i % 16, FLOOR + 1, i / 16))
        .collect();
    let light = |world: &mut World, name: &str| {
        for pos in &fires {
            put(world, *pos, name);
        }
    };
    light(world, "fire");
    burn_until(world, 5, |_, _| false);
    light(world, "air");
    light(world, "fire");
    burn_until(world, 1, |_, _| false);
    let aged = |world: &World| {
        let old = |pos: &&IVec3| world.block_at(**pos).and_then(age_of) != Some(0);
        fires.iter().filter(old).count()
    };
    let first = aged(world);
    assert!((8..=36).contains(&first), "{first} of 64");
    // The old turns, 30 to 39 ticks after the first tick, are not theirs.
    burn_until(world, 29, |_, _| false);
    assert_eq!(aged(world), first);
}

/// At `randomTickSpeed` 0 no fire ages or spreads, though `doFireTick` is on.
#[test]
fn without_random_ticks_fire_only_stays() {
    let mut h = field(15);
    rule(&mut h, "/gamerule randomtickspeed 0");
    let world = h.world();
    let fire = IVec3::new(5, FLOOR + 1, 5);
    put(world, fire + IVec3::X, "oak_planks");
    put(world, fire, "fire");
    burn_until(world, 5000, |_, _| false);
    assert_eq!(world.block_at(fire).and_then(age_of), Some(0));
    assert!(is(world, fire + IVec3::X, "oak_planks"));
}

#[test]
fn fire_on_netherrack_burns_on_like_bds() {
    let mut h = field(2);
    let world = h.world();
    let pos = IVec3::new(5, FLOOR + 1, 5);
    for (x, base) in [(5, "netherrack"), (9, "magma")] {
        put(world, IVec3::new(x, FLOOR, 5), base);
        put(world, IVec3::new(x, FLOOR + 1, 5), "fire");
    }
    burn_until(world, recording().netherrack.ticks.max(5000), |_, _| false);
    assert!(is(world, pos, "fire"));
    assert!(is(world, pos + IVec3::X * 4, "fire"));
}

/// The recorded fire beside four planks obeys the rules here: fire appears
/// only in reach of older fire and is never younger than what could have lit
/// it (ages after the first are not sent, so an old fire counts as it began).
#[test]
fn the_recorded_fires_spread_by_these_rules() {
    for run in recording().planks {
        let mut fires: BTreeMap<[i32; 3], i64> = BTreeMap::new();
        for change in &run.changes {
            let pos: [i32; 3] = serde_json::from_value(change[1].clone()).unwrap();
            if change[2] == "air" {
                fires.remove(&pos);
                continue;
            }
            let age = change[3].as_i64().unwrap();
            let lit_by = |at: &[i32; 3]| {
                let away = IVec3::from_array(pos) - IVec3::from_array(*at);
                away.cmpge(LOW).all() && away.cmple(HIGH).all()
            };
            assert!(
                fires.is_empty() || fires.iter().any(|(at, old)| lit_by(at) && *old <= age),
                "{}: {change}",
                run.difficulty
            );
            fires.insert(pos, age);
        }
    }
}

/// The packs call the roofed forests humid; of the others those are where it rains most.
/// Fire lights the air around it half as often there.
#[test]
fn fire_spreads_half_as_often_in_humid_biomes() {
    let lit = |biome: &str| {
        let mut h = field(9);
        let world = h.world();
        let id = unastar_data::biomes::get(biome).unwrap().id;
        let column = chunk(world);
        (world.get_mut::<ChunkData>(column).unwrap().inner).set_biome(id);
        let fire = IVec3::new(8, FLOOR + 1, 8);
        put(world, fire + IVec3::X, "hay_block");
        put(world, fire, "fire");
        let around: Vec<IVec3> = (-1..=1)
            .flat_map(|x| (-1..=4).flat_map(move |y| (-1..=1).map(move |z| (x, y, z))))
            .map(|(x, y, z)| fire + IVec3::new(x, y, z))
            .filter(|at| *at != fire)
            .collect();
        let mut rng = StdRng::seed_from_u64(9);
        let mut lit = 0;
        for _ in 0..5_000 {
            spread(world, fire, 0, 2, &mut rng);
            for &at in &around {
                if is(world, at, "fire") {
                    lit += 1;
                    put(world, at, "air");
                }
            }
        }
        lit
    };
    let dry = lit("minecraft:plains");
    for biome in ["roofed_forest", "jungle", "swampland"] {
        let humid = lit(&format!("minecraft:{biome}"));
        let share = f64::from(humid) / f64::from(dry);
        assert!((0.4..0.6).contains(&share), "{biome}: {humid} of {dry}");
    }
}

/// Nine columns of four planks with a fire beside each: as in the recording
/// the fires climb, burn planks away without drops and go out in the end.
#[test]
fn fire_climbs_and_burns_planks_away() {
    let mut h = field(3);
    let world = h.world();
    let feet: Vec<IVec3> = (0..9)
        .map(|i| IVec3::new(2 + i % 3 * 5, FLOOR + 1, 2 + i / 3 * 5))
        .collect();
    let planks: Vec<IVec3> = feet
        .iter()
        .flat_map(|foot| (0..4).map(|y| *foot + IVec3::Y * y))
        .collect();
    for pos in &planks {
        put(world, *pos, "oak_planks");
    }
    for foot in &feet {
        put(world, *foot + IVec3::X, "fire");
    }
    let mut climbed = false;
    let ticks = burn_until(world, 60_000, |world, _| {
        climbed |= feet.iter().any(|foot| {
            NEIGHBOURS
                .iter()
                .any(|side| is(world, *foot + IVec3::Y * 2 + *side, "fire"))
        });
        world.resource::<FireTicks>().waiting.is_empty()
    });
    assert!(ticks < 60_000, "the fires never went out");
    assert!(climbed, "no fire climbed");
    let burnt = planks
        .iter()
        .filter(|pos| !is(world, **pos, "oak_planks"))
        .count();
    assert!(burnt >= 9, "only {burnt} of 36 planks burnt");
    let mut items = world.query::<&crate::entity::components::ItemEntityStack>();
    assert_eq!(items.iter(world).count(), 0, "burnt blocks drop nothing");
}

#[test]
fn without_fire_ticks_fire_only_stays() {
    let mut h = field(4);
    rule(&mut h, "/gamerule dofiretick false");
    let world = h.world();
    let fire = IVec3::new(5, FLOOR + 1, 5);
    put(world, fire + IVec3::X, "oak_planks");
    put(world, fire + IVec3::Z * 3, "fire");
    put(world, fire, "fire");
    burn_until(world, 5000, |_, _| false);
    assert_eq!(world.block_at(fire).and_then(age_of), Some(0));
    assert!(is(world, fire + IVec3::Z * 3, "fire"));
    assert!(is(world, fire + IVec3::X, "oak_planks"));
    // Losing its place still puts it out.
    put(world, fire + IVec3::X, "air");
    put(world, fire - IVec3::Y, "air");
    assert!(is(world, fire, "air"));
}

#[test]
fn soul_fire_burns_on_soul_blocks_only() {
    let mut h = field(5);
    let world = h.world();
    let pos = IVec3::new(5, FLOOR + 1, 5);
    put(world, pos, "fire");
    put(world, pos - IVec3::Y, "soul_soil");
    assert!(is(world, pos, "soul_fire"));
    burn_until(world, 5000, |_, _| false);
    assert!(is(world, pos, "soul_fire"));
    put(world, pos - IVec3::Y, "stone");
    assert!(is(world, pos, "air"));
}

#[test]
fn rain_puts_fire_out_but_not_on_netherrack_or_under_a_roof() {
    let mut h = field(6);
    let world = h.world();
    let chunk = chunk(world);
    let plains = unastar_data::biomes::get("minecraft:plains").unwrap().id;
    let mut data = world.get_mut::<ChunkData>(chunk).unwrap();
    data.inner.set_biome(plains);
    let (wet, roofed, forever) = (
        IVec3::new(2, FLOOR + 1, 2),
        IVec3::new(8, FLOOR + 1, 8),
        IVec3::new(13, FLOOR + 1, 2),
    );
    put(world, forever - IVec3::Y, "netherrack");
    for x in -1..=1 {
        for z in -1..=1 {
            put(world, roofed + IVec3::new(x, 6, z), "glass");
        }
    }
    set_weather(world, Weather::lasting(WeatherState::Rain, 100_000));
    world.resource_mut::<TickCounter>().current += 100;
    for pos in [wet, roofed, forever] {
        put(world, pos, "fire");
    }
    // A dry fire on stone lasts four ageing steps, 90 ticks at the least;
    // rain takes a fifth of the fires and more at every tick of theirs.
    let rows: Vec<IVec3> = (0..64)
        .map(|i| IVec3::new(i % 16, FLOOR + 1, 12 + i / 16))
        .collect();
    for pos in &rows {
        put(world, *pos, "fire");
    }
    burn_until(world, 88, |_, _| false);
    let out = rows.iter().filter(|pos| is(world, **pos, "air")).count();
    assert!(out > 12, "{out} of 64 rained out");
    assert!(is(world, roofed, "fire"), "no rain under the roof");
    burn_until(world, 5000, |_, _| false);
    assert!(is(world, wet, "air"));
    assert!(is(world, forever, "fire"));
}

#[test]
fn a_punched_fire_goes_out_with_the_recorded_sound() {
    let mut h = field(7);
    let player = h.player("Puncher", false);
    h.view_chunk(player);
    let fire = IVec3::new(5, FLOOR + 1, 5);
    put(h.world(), fire, "fire");
    h.sent(player);
    // The underside of the floor and a face that does not exist.
    punch(h.world(), fire - IVec3::Y, 0);
    punch(h.world(), fire - IVec3::Y, 6);
    assert!(is(h.world(), fire, "fire"));
    punch(h.world(), fire - IVec3::Y, 1);
    assert!(is(h.world(), fire, "air"));
    let sounds: Vec<_> = h
        .sent(player)
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) => Some(sound),
            _ => None,
        })
        .collect();
    let [sound] = sounds.as_slice() else {
        panic!("{sounds:?}");
    };
    assert_eq!(&*sound.sound_event, "extinguish.fire");
    assert_eq!(sound.data, -1);
    let at = &sound.position;
    assert_eq!((at.x, at.y, at.z), (5.5, FLOOR as f32 + 1.5, 5.5));
}

/// Clients hear of a fire and of its end, not of its age (as BDS).
#[test]
fn an_age_is_stored_but_not_sent() {
    let mut h = field(8);
    let player = h.player("Watcher", false);
    h.view_chunk(player);
    let fire = IVec3::new(5, FLOOR + 1, 5);
    put(h.world(), fire, "fire");
    h.sent(player);
    burn_until(h.world(), 5000, |world, _| {
        world.block_at(fire).and_then(age_of) != Some(0)
    });
    let age = h.world().block_at(fire).and_then(age_of);
    assert_eq!(age, Some(1));
    assert!(h.sent(player).is_empty());
}

#[test]
fn lava_lights_what_it_ignites_and_nothing_else() {
    let lava = IVec3::new(5, FLOOR + 1, 5);
    let lit = |beside: &str, rule_off: bool| {
        let mut h = field(9);
        if rule_off {
            rule(&mut h, "/gamerule dofiretick false");
        }
        let world = h.world();
        for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
            put(world, lava + side, beside);
        }
        let mut rng = StdRng::seed_from_u64(9);
        for _ in 0..200 {
            lava_random_tick(world, lava, &mut rng);
        }
        (0..3).any(|y| {
            [-1, 0, 1].into_iter().any(|x| {
                [-1, 0, 1]
                    .into_iter()
                    .any(|z| is(world, lava + IVec3::new(x, y, z), "fire"))
            })
        })
    };
    assert!(lit("oak_planks", false));
    assert!(!lit("oak_planks", true), "doFireTick is off");
    assert!(!lit("stone", false));
    // Hay burns, but BDS's table keeps lava from lighting it.
    assert!(!lit("hay_block", false));
}

/// Forget every wait, as a world that did not save them.
fn forget_waits(world: &mut World) {
    world.insert_resource(FireTicks::default());
    world.insert_resource(BlockEvents::default());
}

/// A thousand fires lit in one tick have their first turn over ten ticks, a hundred each, as
/// on BDS 1.26.51 (`technical/event_queue_fire.json`), whatever else waits in the chunk. A
/// fire waits once.
#[test]
fn a_chunk_runs_a_hundred_fires_a_tick_as_on_bds() {
    let path = format!(
        "{}/../unastar-data/data/measured/technical/event_queue_fire.json",
        env!("CARGO_MANIFEST_DIR"),
    );
    let recorded: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for scene in ["fires 1000, jam", "fires 1000, alone"] {
        let case = &recorded["cases"][scene];
        for run in case["only"].as_array().unwrap() {
            let rows = run.as_array().unwrap().iter();
            let rows = rows.chain(case["rows"].as_array().unwrap());
            let aged: Vec<(u64, f64)> = rows
                .filter(|row| row[1] == "aged" && row[0].as_u64().unwrap() < 70)
                .map(|row| (row[0].as_u64().unwrap(), row[2].as_f64().unwrap()))
                .collect();
            // A turn makes a fire older with a chance of one in three: of a hundred 33 +- 4.7.
            let mut ticks: Vec<u64> = aged.iter().map(|(tick, _)| *tick).collect();
            ticks.sort_unstable();
            assert_eq!(ticks, (49..59).collect::<Vec<_>>(), "{scene}");
            let all: f64 = aged.iter().map(|(_, aged)| aged).sum();
            assert!((all - 1000.0 / 3.0).abs() < 60.0, "{scene}: {all}");
        }
    }
    let (mut ticks, mut events) = (FireTicks::default(), BlockEvents::default());
    for i in 0..1000 {
        let pos = IVec3::new(i % 16, i / 16, 0);
        ticks.schedule(&mut events, pos, 5);
        ticks.schedule(&mut events, pos, 2);
    }
    assert!(events.take((0, 0), 4, true).is_empty(), "a fire waits once");
    for now in 5..15 {
        let due = events.take((0, 0), now, true);
        assert_eq!(due.len(), 100);
        assert!(due.iter().all(|fire| ticks.begin(fire.pos, now)));
    }
    assert!(ticks.waiting.is_empty() && events.chunks().is_empty());
}

/// The space above the build limit reads as air, but nothing burns there.
#[test]
fn fire_does_not_leave_the_world() {
    let mut h = field(12);
    let world = h.world();
    let top = IVec3::new(5, crate::world::Chunk::STORAGE.end - 1, 5);
    put(world, top, "oak_planks");
    light(world, top + IVec3::Y);
    assert!(world.resource::<FireTicks>().waiting.is_empty());
    light(world, top + IVec3::X);
    assert!(is(world, top + IVec3::X, "fire"));
}

/// Outside the simulation distance fire neither ages nor spreads; it goes on when its
/// chunk ticks again, without waiting for a random tick, and in the first tick after
/// the chunk was unloaded and is back.
#[test]
fn fire_sleeps_while_its_chunk_does_not_tick() {
    let mut h = field(13);
    let world = h.world();
    let fire = IVec3::new(5, FLOOR + 1, 5);
    let lonely = IVec3::new(12, FLOOR + 1, 12);
    let hut: Vec<IVec3> = NEIGHBOURS[2..].iter().map(|side| fire + *side).collect();
    for pos in &hut {
        put(world, *pos, "oak_planks");
    }
    put(world, fire, "fire");
    put(world, lonely, "fire");
    set_ticking(world, false);
    burn_until(world, 5000, |_, _| false);
    for pos in [fire, lonely] {
        assert_eq!(world.block_at(pos).and_then(age_of), Some(0), "{pos}");
    }
    assert!(hut.iter().all(|pos| is(world, *pos, "oak_planks")));
    assert!(world.resource::<FireTicks>().is_waiting(fire));

    set_ticking(world, true);
    let ticks = burn_until(world, 5000, |world, _| is(world, lonely, "air"));
    assert!(ticks < 5000, "the fire never woke");

    put(world, lonely, "fire");
    let chunk = chunk(world);
    let away = world.entity_mut(chunk).take::<ChunkData>().unwrap();
    burn_until(world, 60, |_, _| false);
    assert!(world.resource::<FireTicks>().is_waiting(lonely));
    world.entity_mut(chunk).insert(away);
    let due = world.resource::<FireTicks>().waiting[&lonely];
    assert!(due < chunk_work::time_at(world, lonely), "it is overdue");
    burn_until(world, 1, |_, _| false);
    let next = world.resource::<FireTicks>().waiting[&lonely];
    assert!(
        next > chunk_work::time_at(world, lonely),
        "and had its turn"
    );
}

/// A fire lit where one went out has its own turn and not the old one's; what is left of
/// that only takes a place.
#[test]
fn a_fire_lit_again_has_a_turn_of_its_own() {
    let mut h = field(11);
    let world = h.world();
    let again = IVec3::new(5, FLOOR + 1, 5);
    forget_waits(world);
    let now = chunk_work::time_at(world, again);
    world.resource_scope(|world, mut ticks: Mut<FireTicks>| {
        let mut events = world.resource_mut::<BlockEvents>();
        ticks.put(&mut events, again, now + 7);
        ticks.put(&mut events, again, now + 30);
    });
    assert!(!is_own(world, again, now as i64 + 7));
    assert!(is_own(world, again, now as i64 + 30));
    let mut ticks = world.resource_mut::<FireTicks>();
    assert!(!ticks.begin(again, now + 7));
    assert!(ticks.begin(again, now + 30));
}

/// A fire that was loaded from a world that did not save its wait burns on after a
/// random tick.
#[test]
fn a_random_tick_wakes_a_fire_without_a_tick() {
    let mut h = field(10);
    let world = h.world();
    let fire = IVec3::new(5, FLOOR + 1, 5);
    put(world, fire, "fire");
    forget_waits(world);
    burn_until(world, 1000, |_, _| false);
    assert_eq!(world.block_at(fire).and_then(age_of), Some(0));
    random_tick(world, fire);
    let ticks = burn_until(world, 5000, |world, _| is(world, fire, "air"));
    assert!(ticks < 5000);
}

#[test]
fn burning_tnt_is_primed_unless_tnt_does_not_explode() {
    for (explodes, left) in [("true", "air"), ("false", "tnt")] {
        let mut h = field(11);
        rule(&mut h, &format!("/gamerule tntexplodes {explodes}"));
        let world = h.world();
        let tnt = IVec3::new(5, FLOOR + 1, 5);
        put(world, tnt, "tnt");
        let mut rng = StdRng::seed_from_u64(1);
        for _ in 0..200 {
            burn(world, tnt, BURN_SIDE, 0, &mut rng);
        }
        assert!(is(world, tnt, left), "tntexplodes {explodes}");
        let mut primed = world.query::<&crate::entity::mob::MobKind>();
        assert_eq!(primed.iter(world).count(), usize::from(left == "air"));
    }
}
