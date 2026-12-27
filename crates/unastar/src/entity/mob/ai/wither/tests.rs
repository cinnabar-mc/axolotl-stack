//! The wither's flight and the rhythm of its skulls against what BDS 1.26.71 was
//! recorded doing (`tools/bds-sweep/wither_table.py` writes the table). How a whole
//! wither fights is in `mob::tests::wither`.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::*;

/// The recording, places from the target's feet.
#[derive(Deserialize)]
struct Recorded {
    flights: Vec<Flight>,
    places: Vec<[f64; 2]>,
    dashes: Vec<Dash>,
    crash: Vec<Crash>,
    stray_pitch: Vec<f64>,
    /// The ticks between stray skulls of withers that flew or dashed between volleys
    /// 20 ticks a skull.
    strays: BTreeMap<String, Vec<f64>>,
    pauses: BTreeMap<String, BTreeMap<String, u32>>,
}

#[derive(Deserialize)]
struct Flight {
    place: [f64; 2],
    before: [f64; 3],
    path: Vec<[f64; 3]>,
    /// In how many ticks it pushed.
    pushed: usize,
}

#[derive(Deserialize)]
struct Dash {
    aimed: [f64; 3],
    path: Vec<[f64; 3]>,
}

#[derive(Deserialize)]
struct Crash {
    path: Vec<[f64; 3]>,
}

fn recorded() -> Recorded {
    serde_json::from_str(include_str!("../../testdata/bds-1.26.71-wither.json")).unwrap()
}

/// What drag and gravity leave of a body's motion in the air.
fn left(moved: DVec3) -> DVec3 {
    DVec3::new(moved.x * 0.91, (moved.y - 0.08) * 0.98, moved.z * 0.91)
}

/// `behavior.wither_random_attack_pos_goal`: from where BDS's withers began, ours
/// flies their flights, tick by tick, passes the place and turns back as often as
/// they did, and stops pushing in the same tick.
#[test]
fn a_wither_flies_the_flights_of_bds() {
    let flights = recorded().flights;
    assert!(flights.len() >= 20);
    for (index, flight) in flights.iter().enumerate() {
        let path: Vec<DVec3> = flight.path.iter().map(|at| DVec3::from(*at)).collect();
        let place = DVec3::new(flight.place[0], 0.0, flight.place[1]);
        let level = path[0].y.floor() + 0.5;
        let (mut feet, mut moved) = (path[0], path[0] - DVec3::from(flight.before));
        let mut pushed = 0;
        for (tick, wanted) in (1..).zip(&path[1..]) {
            let there = (place - feet).with_y(0.0).length() < WITHER_ARRIVED;
            if there && pushed == 0 {
                pushed = tick - 1;
            }
            let course = if pushed > 0 && tick <= pushed + usize::from(KEEPS_HEIGHT) {
                Course::Fly {
                    way: DVec3::ZERO,
                    y: level,
                    tick: 0,
                }
            } else if pushed > 0 {
                Course::Hover {
                    level: Some(1.62 + WITHER_HOVER_ABOVE),
                }
            } else {
                Course::Fly {
                    way: across(place - feet),
                    y: level,
                    tick: tick as u32,
                }
            };
            moved = fly(left(moved), feet, course);
            feet += moved;
            // The recording has thousandths, and every tick builds on the last.
            let off = (feet - *wanted).length();
            assert!(
                off < 0.05,
                "flight {index}, tick {tick}: {feet} not {wanted}"
            );
        }
        assert_eq!(pushed, flight.pushed, "flight {index}");
    }
}

/// The places BDS's withers flew to are corners of blocks on the ring, and every one of
/// them is a place ours can choose; the angles are spread as evenly as theirs.
#[test]
fn a_wither_flies_to_places_of_bds() {
    let target = DVec3::new(0.5, 64.0, 0.5);
    let ours: Vec<[f64; 2]> = (0..36_000)
        .map(|step| next_place(target, f64::from(step) / 36_000.0 * std::f64::consts::TAU))
        .map(|place| [place.x - target.x, place.z - target.z])
        .collect();
    let places = recorded().places;
    assert!(places.len() >= 130, "{}", places.len());
    for place in &places {
        assert!(ours.contains(place), "never at {place:?}");
    }
    let angle = |place: &[f64; 2]| place[1].atan2(place[0]);
    let gap = apart(
        places.iter().map(angle).collect(),
        ours.iter().map(angle).collect(),
    );
    assert!(gap < limit(places.len()), "{gap}");
}

/// The largest gap between the distributions of two samples.
fn apart(mut one: Vec<f64>, mut two: Vec<f64>) -> f64 {
    one.sort_by(f64::total_cmp);
    two.sort_by(f64::total_cmp);
    let share = |of: &[f64], at: f64| of.partition_point(|x| *x <= at) as f64 / of.len() as f64;
    one.iter()
        .chain(&two)
        .map(|at| (share(&one, *at) - share(&two, *at)).abs())
        .fold(0.0, f64::max)
}

/// The gap that a sample of `size` from the same distribution stays under 999 times
/// of 1,000.
fn limit(size: usize) -> f64 {
    1.95 / (size as f64).sqrt()
}

/// A dash goes through where the target was when the wither aimed, two blocks a tick
/// for nine ticks, and ends at once; its height bobs on as before.
#[test]
fn a_wither_dashes_as_on_bds() {
    let dashes = recorded().dashes;
    assert!(dashes.len() >= 10);
    for dash in dashes {
        let path: Vec<DVec3> = dash.path.iter().map(|at| DVec3::from(*at)).collect();
        let way = across(-DVec3::from(dash.aimed));
        let (mut feet, mut moved) = (path[1], path[1] - path[0]);
        for (tick, wanted) in (0..).zip(&path[2..]) {
            let level = 1.62;
            moved = fly(
                left(moved),
                feet,
                if tick < WITHER_DASH_TICKS {
                    Course::Dash { way, level }
                } else {
                    Course::Halt { level: Some(level) }
                },
            );
            feet += moved;
            // One of the twelve went 17.7 blocks, not 18.
            let off = (feet - *wanted).with_y(0.0).length();
            assert!(off < 0.4, "tick {tick}: {feet} not {wanted}");
        }
    }
}

/// The hurt that takes a wither to half its health brings it down: each tick a block
/// faster, until it is on the ground, once its flight is over.
#[test]
fn a_wither_crashes_as_on_bds() {
    for crash in recorded().crash {
        let path: Vec<DVec3> = crash.path.iter().map(|at| DVec3::from(*at)).collect();
        let (mut feet, mut moved) = (path[1], path[1] - path[0]);
        for wanted in &path[2..] {
            moved = fly(left(moved), feet, Course::Crash);
            feet.y = (feet.y + moved.y).max(0.0);
            assert!(
                (feet.y - wanted.y).abs() < 0.02,
                "{} not {}",
                feet.y,
                wanted.y
            );
        }
        assert_eq!(feet.y, 0.0);
    }
}

/// A flight goes on although the wither was hurt to half its health in it: it falls in
/// the second tick after its last push. BDS's waited four to six ticks in the air.
#[test]
fn a_wither_ends_its_flight_before_it_crashes() {
    let whole = Wither::default();
    let mut falling = whole.clone();
    falling.falling = true;
    let feet = DVec3::Y * 7.5;
    let mut state = WitherState::default();
    assert_eq!(state.course(feet, None, &falling), Course::Crash);
    state.stage = Stage::Flying {
        place: DVec3::X * 9.0,
        level: 7.5,
        ticks: 12,
    };
    let flies = Course::Fly {
        way: DVec3::X,
        y: 7.5,
        tick: 12,
    };
    assert_eq!(state.course(feet, None, &falling), flies);
    state.stage = Stage::Shooting { from: 0 };
    state.keeps = Some((7.5, KEEPS_HEIGHT));
    let glides = Course::Fly {
        way: DVec3::ZERO,
        y: 7.5,
        tick: 0,
    };
    assert_eq!(state.course(feet, None, &falling), glides);
    state.keeps = Some((7.5, 1));
    assert_eq!(state.course(feet, None, &falling), Course::Crash);
    assert_eq!(state.course(feet, None, &whole), glides);
}

/// The ticks from a volley's last skull until the wither may shoot again, flight after
/// flight round a target that stands still.
struct Flights {
    feet: DVec3,
    moved: DVec3,
}

impl Flights {
    fn next(&mut self, rng: &mut impl Rng) -> u64 {
        let turn = rng.gen_range(0.0..std::f64::consts::TAU);
        let place = next_place(DVec3::new(0.5, 0.0, 0.5), turn) - DVec3::splat(0.5);
        let mut tick = 0;
        while (place - self.feet).with_y(0.0).length() >= WITHER_ARRIVED {
            tick += 1;
            let way = across(place - self.feet);
            self.moved = fly(
                left(self.moved),
                self.feet,
                Course::Fly { way, y: 6.5, tick },
            );
            self.feet += self.moved;
        }
        for _ in 0..60 {
            self.moved = left(self.moved).with_y(0.0);
            self.feet += self.moved;
        }
        WITHER_REST_TICKS + u64::from(tick) + WITHER_SETTLE_TICKS
    }
}

fn flights() -> Flights {
    Flights {
        feet: DVec3::new(12.0, 7.0, 0.0),
        moved: DVec3::ZERO,
    }
}

/// The looks of the idle head put its stray skulls as far apart as BDS's were, whether
/// the wither flies or dashes between its volleys, and its random points give them the
/// same slopes. One that needs 15 or 20 looks fails.
#[test]
fn stray_skulls_come_as_on_bds() {
    use rand::SeedableRng;
    let recorded = recorded();
    let rng = &mut rand::rngs::StdRng::seed_from_u64(7);
    for (way, theirs) in recorded.strays {
        let (mut idle, mut flights, mut strays) = (Idle::default(), flights(), Vec::new());
        let mut opens = 0;
        for volley in 0..9_000 {
            let last = (opens / 20 + 1) * 20 + 60;
            strays.extend((opens..=last).filter(|now| idle.look(*now, true, 0, rng)));
            opens = last
                + match way.as_str() {
                    "flying" => flights.next(rng),
                    _ if volley % 2 == 0 => {
                        let dash = WITHER_DASH_WAIT_TICKS + u64::from(WITHER_DASH_TICKS);
                        WITHER_REST_TICKS + dash + WITHER_SETTLE_TICKS - 1
                    }
                    _ => WITHER_REST_TICKS + WITHER_STAY_TICKS - 1,
                };
        }
        let gaps: Vec<f64> = strays
            .windows(2)
            .map(|two| (two[1] - two[0]) as f64)
            .collect();
        assert!(theirs.len() >= 20, "{way}");
        let off = apart(theirs.clone(), gaps.clone());
        assert!(off < limit(theirs.len()), "{way}: {off}");
        for wrong in [15.0 / 17.0, 20.0 / 17.0] {
            let gaps = gaps.iter().map(|gap| gap * wrong).collect();
            assert!(apart(theirs.clone(), gaps) > limit(theirs.len()), "{way}");
        }
    }

    let (wide, high) = WITHER_RANDOM_AIM;
    let slopes = (0..20_000)
        .map(|_| {
            let mut draw = |most: f64| rng.gen_range(-most..most);
            let aim = DVec3::new(draw(wide), draw(high) - WITHER_HEAD_HEIGHT, draw(wide));
            // The spread the projectile gives any shot: 0.0075 for each of its 7.5.
            let aim = aim.normalize() + DVec3::new(draw(0.1), draw(0.1), draw(0.1));
            aim.normalize().y.asin().to_degrees()
        })
        .collect();
    let gap = apart(recorded.stray_pitch.clone(), slopes);
    assert!(gap < limit(recorded.stray_pitch.len()), "{gap}");
}

/// From a volley's last skull to the next one, over flights as long as ours are: as on
/// BDS, for each of the three rhythms.
#[test]
fn a_wither_pauses_as_long_as_on_bds() {
    use rand::SeedableRng;
    let rng = &mut rand::rngs::StdRng::seed_from_u64(11);
    for (gap, counted) in recorded().pauses {
        let gap: u64 = gap.parse().unwrap();
        let theirs: Vec<f64> = counted
            .iter()
            .flat_map(|(ticks, times)| vec![ticks.parse().unwrap(); *times as usize])
            .collect();
        let mut flights = flights();
        let ours = (0..3_000)
            .map(|_| flights.next(rng).next_multiple_of(gap) as f64)
            .collect();
        let off = apart(theirs.clone(), ours);
        assert!(
            off < limit(theirs.len()),
            "{gap}: {off} of {}",
            theirs.len()
        );
    }
}
