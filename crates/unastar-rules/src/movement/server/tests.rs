use super::super::tests::Dice;
use super::attack::{
    BARE, Case, Field, Goal, STONE, cases, in_parallel, liquid, size, solid, step_in,
};
use super::*;
use crate::movement::pace::{self, Pace};
use crate::movement::{Block, CLOSES_AFTER, pitch_in_range, step, yaw_in_range};

const FLOOR: Field = Field(|[_, y, _]| if y < 0 { STONE } else { Block::AIR });

/// Stone, and a wall a block thick at z 2.
const WALLED: Field = Field(|[_, y, z]| if y < 0 || z == 2 { STONE } else { Block::AIR });

fn walk() -> Controls {
    Controls {
        forward: 1.0,
        ..Default::default()
    }
}

/// A copy at rest at `feet` that has settled.
fn at_rest(feet: [f32; 3]) -> Motion {
    let mut motion = Motion::spawned(feet);
    motion.placed(feet);
    motion
}

/// Nothing anywhere, without end.
const SKY: Field = Field(|_| Block::AIR);

/// The input of a client that is where the copy will be.
fn agreeing(motion: &Motion, controls: Controls, field: &Field) -> Input {
    let mut own = motion.body;
    step(&mut own, &controls, field);
    Input {
        feet: own.feet,
        velocity: own.velocity,
        controls,
        flags: Flags {
            vertical_collision: own.vertical_collision,
            ..Flags::default()
        },
    }
}

const GEAR: MovementGear = MovementGear {
    enchantments: BARE,
    leather_boots: false,
};

fn wearing(gear: MovementGear) -> Situation {
    Situation {
        gear,
        ..Situation::default()
    }
}

/// One input that falls a little short and says it goes 4 blocks a tick, then
/// one the copy agrees with: the copy walks on, no faster.
#[test]
fn a_slower_client_gains_no_speed() {
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    let mut input = agreeing(&motion, walk(), &FLOOR);
    input.feet[2] -= 0.01;
    input.velocity = [0.0, 0.0, 4.0];
    let taken = motion.input(&input, &FLOOR, &Situation::default());
    assert_eq!(taken.judgement, Judgement::Trusted(Trust::Slowed));
    let from = motion.body.feet[2];
    let input = agreeing(&motion, walk(), &FLOOR);
    motion.input(&input, &FLOOR, &Situation::default());
    let moved = motion.body.feet[2] - from;
    assert!(moved < 0.3, "{moved}");
}

/// The copies of a client that walks as told for 60 inputs and says it is `short` of
/// where it is, and that it goes `claimed`: none is corrected.
fn walked(short: f32, claimed: Option<[f32; 3]>) -> Vec<Body> {
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    let mut client = motion.body;
    (0..60)
        .map(|input| {
            step(&mut client, &walk(), &FLOOR);
            let mut says = Input {
                feet: client.feet,
                velocity: claimed.unwrap_or(client.velocity),
                controls: walk(),
                flags: Flags {
                    vertical_collision: true,
                    ..Flags::default()
                },
            };
            says.feet[2] -= short;
            let taken = motion.input(&says, &FLOOR, &Situation::default());
            let case = format!("{short} short, {claimed:?}, input {input}: {taken:?}");
            assert_eq!(taken.correction, None, "{case}");
            motion.body
        })
        .collect()
}

/// BDS 1.26.51 does not read the speed a client claims, with a true place or one that is
/// a little short (`measured/technical/claims.json`): its copy goes on at its own.
#[test]
fn a_claimed_speed_is_not_read_as_on_bds() {
    let recorded: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../unastar-data/data/measured/technical/claims.json"
    ))
    .unwrap();
    let ahead = Some([0.0, 0.0, 4.0]);
    for (name, short, claimed) in [
        ("0.01 short", 0.01, None),
        ("four blocks claimed", 0.0, ahead),
        ("0.01 short, four blocks claimed", 0.01, ahead),
    ] {
        let case = &recorded["cases"][format!("wire: {name}")];
        let places = |rows: &serde_json::Value| -> Option<Vec<f64>> {
            let mut rows = rows.as_array()?.iter();
            let row = rows.find(|row| row[1] == "the other player sees it at z")?;
            let places = row[2].as_array()?.iter();
            Some(places.map(|z| z.as_f64().unwrap()).collect())
        };
        let bds = places(&case["rows"])
            .or_else(|| places(&case["only"][0]))
            .expect(name);
        // One recording begins after the first step, 0.098.
        let (late, before) = if bds[1] > 0.1 { (1, 0.098) } else { (0, 0.0) };
        for (input, copy) in walked(short, claimed).iter().enumerate() {
            let at = f64::from(copy.feet[2]) - 0.5;
            let wanted = bds[input + 1 - late] + before;
            // BDS pulls its copy to a place that near; ours takes some of them.
            let case = format!("{name}, input {input}: {at} for {wanted}");
            assert!((at - wanted).abs() < 0.015, "{case}");
            assert!(speed(copy.velocity) < 0.24, "{case}: {:?}", copy.velocity);
        }
    }
    // Whatever it claims, the copy goes the same way to the bit.
    for short in [0.0, 0.01] {
        let own = walked(short, None);
        for claimed in [[0.0, 0.0, 4.0], [0.0; 3], [0.0, 0.0, -4.0], [4.0, 4.0, 0.0]] {
            assert_eq!(walked(short, Some(claimed)), own, "{short}, {claimed:?}");
        }
    }
}

/// A client that eats walks slower than its keys say, which the copy does not know: it
/// is followed by the way it went, not by the speed it says, and when it lets go of the
/// keys the copy comes to rest where it does.
#[test]
fn a_slowed_client_and_its_copy_come_to_rest_together() {
    for claims in [None, Some([0.0, 0.0, 4.0])] {
        let mut motion = at_rest([0.5, 0.0, 0.5]);
        let mut client = motion.body;
        for input in 0..50 {
            let forward = if input < 30 { 1.0 } else { 0.0 };
            let eats = Controls {
                forward: forward * 0.2,
                ..walk()
            };
            step(&mut client, &eats, &FLOOR);
            let says = Input {
                feet: client.feet,
                velocity: claims.unwrap_or(client.velocity),
                controls: Controls { forward, ..walk() },
                flags: Flags {
                    vertical_collision: true,
                    ..Flags::default()
                },
            };
            let taken = motion.input(&says, &FLOOR, &Situation::default());
            let apart = distance(motion.body.feet, client.feet);
            assert_eq!(taken.correction, None, "input {input}");
            assert!(apart < 1.0e-4, "input {input}: {apart}, {taken:?}");
        }
    }
}

/// Standing in the air is no ground: neither the copy nor the server's own
/// ground contact (falls, exhaustion) takes it, so it cannot jump there, and it
/// falls as fast as anyone, no faster either.
#[test]
fn a_slower_client_in_the_air_has_no_ground() {
    let high = [0.5, 60.0, 0.5];
    for rise in [4.0, 0.42, 0.0, -4.0] {
        let mut motion = at_rest(high);
        motion.body.on_ground = false;
        let mut honest = motion.body;
        for input in 0..40 {
            let controls = Controls {
                jump: input % 2 == 0,
                ..walk()
            };
            let mut lie = agreeing(&motion, controls, &FLOOR);
            lie.feet[2] -= 0.01;
            lie.velocity[1] = rise;
            lie.flags.vertical_collision = true;
            lie.flags.start_jumping = controls.jump;
            let taken = motion.input(&lie, &FLOOR, &Situation::default());
            step(&mut honest, &controls, &FLOOR);
            let case = format!("rising {rise}, input {input}: {taken:?}");
            assert!(!taken.on_ground && !taken.jumped, "{case}");
            assert!(!motion.body.on_ground, "{case}");
            assert!(
                (taken.feet[1] - honest.feet[1]).abs() < 0.1,
                "{case}, {honest:?}"
            );
        }
    }
}

/// A wall is no ground, however little of the wire's rounding a client says it is
/// in it by, also where a block of the wall ends at its feet: it falls down the
/// wall as an honest player does, and the server counts the whole fall.
#[test]
fn a_wall_beside_a_slower_client_is_no_ground() {
    let wall = Field(|[x, y, _]| if y < 0 || x == 1 { STONE } else { Block::AIR });
    for into in [0.0, 5.0e-6, 1.0e-4, 0.003] {
        let mut motion = at_rest([0.7, 40.0, 0.5]);
        motion.body.on_ground = false;
        let mut honest = motion.body;
        for input in 0..30 {
            let controls = Controls {
                jump: input % 2 == 0,
                ..walk()
            };
            let mut lie = agreeing(&motion, controls, &wall);
            lie.feet[0] = 0.7 + into;
            lie.feet[2] -= 0.01;
            lie.velocity = [0.0; 3];
            lie.flags.vertical_collision = true;
            let taken = motion.input(&lie, &wall, &Situation::default());
            step(&mut honest, &controls, &wall);
            let case = format!("{into} in, input {input}: {taken:?}");
            assert!(!taken.on_ground && !taken.jumped, "{case}");
            assert!((taken.feet[1] - honest.feet[1]).abs() < 0.1, "{case}");
        }
    }
}

/// A knockback a client does not show is played on its copy once it had the time
/// to hear of it, and judged, also where the client is trusted: it can neither
/// stand through one nor show only its height.
#[test]
fn a_knockback_cannot_be_ignored_where_a_client_is_trusted() {
    for (name, _, field, situation, controls, _) in trusts() {
        // What brings the trust about, without a move.
        let still = Controls {
            sneak: controls.sneak,
            ..Controls::default()
        };
        // Hit twenty times in 200 inputs: how far that carries the copy in all.
        let hit = |claims: fn(&Body, [f32; 3]) -> [f32; 3]| {
            let mut motion = at_rest([0.5, 0.0, 0.5]);
            // Where the client says it stands, until it is told better.
            let mut place = motion.body.feet;
            let mut moved = 0.0;
            for input in 0..200 {
                if input % 10 == 0 {
                    motion.give(Impulse::To([0.0, 0.36, 0.4]));
                }
                let mut own = motion.body;
                own.velocity = motion.push.unwrap_or(own.velocity);
                step(&mut own, &still, &field);
                let sent = Input {
                    feet: claims(&own, place),
                    velocity: [0.0; 3],
                    controls: still,
                    flags: Flags {
                        vertical_collision: own.on_ground,
                        ..Flags::default()
                    },
                };
                let from = motion.body.feet;
                let outcome = motion.input(&sent, &field, &situation);
                if outcome.correction.is_some() {
                    place = outcome.feet;
                }
                moved += horizontal(motion.body.feet, from);
            }
            (moved, motion.corrections)
        };
        let (honest, corrections) = hit(|own, _| own.feet);
        assert_eq!(corrections, 0, "{name}");
        let (stood, corrected) = hit(|_, place| place);
        assert!(corrected > 0, "{name}: stood through them");
        assert!(stood > 0.6 * honest, "{name}: {stood} of {honest}");
        let (braked, corrected) = hit(|own, place| [place[0], own.feet[1], place[2]]);
        assert!(corrected > 0, "{name}: showed the height alone");
        assert!(braked > 0.6 * honest, "{name}: {braked} of {honest}");
    }
}

/// In depth strider a client that swims along the floor of falling water, a hair
/// higher and a tenth ahead with each input, on the ground all the while, has not the
/// floor's push and the water's drag: it gets the tenth, and no faster. (It went 0.55
/// a tick, where an honest one goes 0.28.)
#[test]
fn a_strider_has_not_the_push_of_the_floor_and_the_drag_of_the_water() {
    let falls = Field(|[_, y, _]| match y {
        ..0 => STONE,
        0..4 => liquid(LiquidKind::Water, 8, BlockKind::Plain),
        _ => Block::AIR,
    });
    let gear = MovementGear {
        enchantments: Enchantments {
            depth_strider: 3,
            ..BARE
        },
        ..GEAR
    };
    let swims = Controls {
        sprint: true,
        ..walk()
    };
    let run = |up: f32, ahead: f32| {
        let mut motion = at_rest([0.5, 0.0, 0.5]);
        for _ in 0..60 {
            motion.body.enchantments = gear.enchantments;
            let mut says = agreeing(&motion, swims, &falls);
            says.feet[1] += up;
            says.feet[2] += ahead;
            says.velocity = [0.0, 0.33, 64.0];
            says.flags.vertical_collision = true;
            says.flags.sprinting = true;
            motion.input(&says, &falls, &wearing(gear));
        }
        (motion.body.feet[2] - 0.5) / 60.0
    };
    let (honest, lying) = (run(0.0, 0.0), run(0.00499, 0.099));
    assert!(
        honest > 0.25 && lying < honest + 0.1,
        "{lying}, honest {honest}"
    );
}

/// The first input after a hit cannot turn it around: one that says it sneaks and
/// sprints at the attacker, stands on the ground and goes 64 blocks a tick that way,
/// at an honest place, gains nothing over a player that tells the truth and presses
/// the same keys, or lets go of them for that input, which brakes harder in water. (Its velocity used to count by a walk and a sprint: 34 blocks
/// forward in swift sneak, where the hits push anybody back 82.)
#[test]
fn a_hit_cannot_be_turned_around_by_what_is_said_of_the_velocity() {
    let mut places = trusts();
    places.push((
        "stone",
        Trust::Slowed,
        FLOOR,
        Situation::default(),
        walk(),
        0.3,
    ));
    for (name, _, field, situation, ..) in places {
        let run = |lies: bool, lets_go: bool| {
            let mut motion = at_rest([0.5, 0.0, 0.5]);
            for input in 0..400 {
                let hit = input % 10 == 0;
                if hit {
                    let kept = motion.body.velocity;
                    let up = (kept[1] * 0.5 + 0.4).min(0.4);
                    motion.give(Impulse::To([kept[0] * 0.5, up, kept[2] * 0.5 + 0.4]));
                }
                let goes = !(hit && lets_go);
                let controls = Controls {
                    forward: f32::from(u8::from(goes)),
                    yaw: 180.0,
                    sprint: goes,
                    sneak: hit,
                    ..Controls::default()
                };
                let mut own = motion.body;
                own.velocity = motion.next_velocity();
                step_in(&situation.gear, &mut own, &controls, &field);
                let mut says = Input {
                    feet: own.feet,
                    velocity: own.velocity,
                    controls,
                    flags: Flags {
                        vertical_collision: own.vertical_collision,
                        sprinting: own.sprinting,
                        ..Flags::default()
                    },
                };
                if hit && lies {
                    says.velocity = [0.0, own.velocity[1], -64.0];
                    says.flags.vertical_collision = true;
                    says.flags.sprinting = true;
                }
                motion.input(&says, &field, &situation);
            }
            motion.body.feet[2] - 0.5
        };
        let (honest, lying) = (run(false, false).min(run(false, true)), run(true, false));
        println!("{name}: honest {honest}, lying {lying}");
        // Falling water may push it 0.014 a hit, of which water keeps nine tenths an
        // input: 5.6 blocks in 40 hits.
        assert!(lying > honest - 6.0, "{name}: {lying}, honest {honest}");
    }
}

/// A place for each trust, what brings it about, and the farthest an honest
/// client there gets in one input.
fn trusts() -> Vec<(&'static str, Trust, Field, Situation, Controls, f32)> {
    vec![(
        "powder snow",
        Trust::Block,
        Field(|[_, y, _]| match y {
            ..=-3 => STONE,
            -2..=-1 => solid(BlockKind::PowderSnow, 0.6),
            _ => Block::AIR,
        }),
        wearing(MovementGear {
            leather_boots: true,
            ..GEAR
        }),
        walk(),
        0.3,
    )]
}

/// A lie in each trust: at most 20 inputs that say 4 blocks a tick and are as
/// far ahead as is taken, then one the copy agrees with. No input goes farther
/// than an honest one there, nor higher, nor lands in the air.
#[test]
fn no_trust_gains_speed() {
    for (name, trust, field, situation, controls, most) in trusts() {
        let mut motion = at_rest([0.5, 0.0, 0.5]);
        let mut taken = 0;
        for input in 0..21 {
            let from = motion.body.feet;
            let agrees = agreeing(&motion, controls, &field);
            // The farthest claim that is still taken under the trust.
            let mut best = (motion.clone(), 0.0);
            for ahead in (0..60).map(|i| i as f32 * 0.02) {
                let mut lie = agrees;
                lie.feet[2] = agrees.feet[2] - 0.01 + ahead;
                lie.velocity = [0.0, 4.0, 4.0];
                lie.flags.vertical_collision = true;
                let mut next = motion.clone();
                let outcome = next.input(&lie, &field, &situation);
                let moved = next.body.feet[2] - from[2];
                if outcome.judgement == Judgement::Trusted(trust) && moved > best.1 {
                    best = (next, moved);
                }
            }
            if input < 20 && best.1 > 0.0 {
                motion = best.0;
                taken += 1;
            } else {
                motion.input(&agrees, &field, &situation);
            }
            let moved = motion.body.feet[2] - from[2];
            let rise = motion.body.feet[1] - from[1];
            let case = format!("{name}, input {input}: {moved} on, {rise} up, {motion:?}");
            assert!(moved < most, "{case}");
            assert!(rise < 0.05, "{case}");
        }
        assert!(taken >= 15, "{name}: only {taken} lies were taken under it");
    }
}

/// A rocket drives as many inputs of a glide as the server says, from the copy's
/// own velocity: a client it drives longer is not followed.
#[test]
fn a_rocket_drives_the_glide_the_server_counts() {
    let glides = Situation {
        elytra: Elytra::Fit,
        ..Situation::default()
    };
    let level = Controls {
        pitch: 10.0,
        ..Default::default()
    };
    let play = |driven: usize| {
        let mut motion = at_rest([0.5, 200.0, 0.5]);
        motion.body.on_ground = false;
        motion.body.gliding = true;
        let mut client = motion.body;
        motion.give(Impulse::Rocket { inputs: 20 });
        let mut in_step = 0;
        for input in 0..40 {
            if input < driven {
                impulse::drive(&mut client, &level);
            }
            step(&mut client, &level, &FLOOR);
            let sent = Input {
                feet: client.feet,
                velocity: [64.0; 3],
                controls: level,
                flags: Flags::default(),
            };
            let outcome = motion.input(&sent, &FLOOR, &glides);
            in_step += usize::from(outcome.judgement == Judgement::Judged(Verdict::InSync));
        }
        (in_step, motion.corrections, motion.body.feet[2])
    };
    let (in_step, corrections, far) = play(20);
    assert_eq!((in_step, corrections), (40, 0));
    assert!(far > 30.0, "{far}");
    let (in_step, corrections, driven) = play(40);
    assert_eq!(in_step, 20);
    assert!(corrections > 0);
    assert!(driven < far, "{driven}, {far}");
}

/// A client that sends 60 or 400 inputs a second gets as far as one that sends 20,
/// is told so, and gains nothing by where it says it is: its own play, the
/// farthest a judgement takes, or a knockback it does not show.
#[test]
fn sending_more_inputs_moves_nobody_faster() {
    let sprint = Controls {
        sprint: true,
        ..walk()
    };
    let run = |sent: usize, ahead: f32, hits: bool| {
        let mut motion = at_rest([0.5, 0.0, 0.5]);
        let mut pace = Pace::default();
        // What it may be behind by is gone.
        while pace.take() {}
        let mut client = motion.body;
        for tick in 0..200 {
            pace.tick(pace::TICK);
            if hits && tick % 10 == 0 {
                motion.give(Impulse::To([0.0, 0.36, -0.4]));
            }
            for _ in 0..sent {
                step(&mut client, &sprint, &FLOOR);
                let [x, y, z] = client.feet;
                let input = Input {
                    feet: [x, y, z + ahead],
                    velocity: client.velocity,
                    controls: sprint,
                    flags: Flags {
                        vertical_collision: true,
                        ..Flags::default()
                    },
                };
                let outcome = if pace.take() {
                    motion.input(&input, &FLOOR, &Situation::default())
                } else {
                    motion.hold(&input)
                };
                if outcome.correction.is_some() {
                    client = motion.body;
                }
            }
        }
        (motion.body.feet[2] - 0.5, motion.corrections)
    };
    let (honest, corrections) = run(1, 0.0, false);
    assert_eq!(corrections, 0);
    let (hit, _) = run(1, 0.0, true);
    // More than the judgement takes of anyone at once and in 200 inputs, 7.5, and less
    // than that and all it pulls.
    let taken = 11.0;
    for sent in [2, 3, 20] {
        for ahead in [0.0, 0.09, 0.6] {
            let (far, corrections) = run(sent, ahead, false);
            assert!(far < honest + taken, "{sent}, {ahead}: {far}, {honest}");
            assert!(corrections > 10, "{sent}, {ahead}: {corrections}");
            let (far, _) = run(sent, ahead, true);
            assert!(far < hit + taken, "{sent}, {ahead}: {far}, {hit} hit");
        }
    }
}

/// A ten-block fall into two blocks of powder snow, by a client that knows of no
/// snow: BDS 1.26.51 stops its copy at the snow's 0.9, lets it sink from there and
/// corrects the client on the second input (`powder_snow_10` of the movement
/// capture, input 903, whose heights these are). The fall the client reports does
/// not go on in the copy.
#[test]
fn a_fall_into_powder_snow_sinks_from_its_top_as_on_bds() {
    let snow = Field(|[_, y, _]| match y {
        ..=-63 => STONE,
        -62..=-61 => solid(BlockKind::PowderSnow, 0.6),
        _ => Block::AIR,
    });
    let bare = Field(|[_, y, _]| if y < -62 { STONE } else { Block::AIR });
    let mut motion = at_rest([0.5, -50.0, 0.5]);
    motion.body.on_ground = false;
    let mut client = motion.body;
    let still = Controls::default();
    let corrected = (885..910).find_map(|input| {
        step(&mut client, &still, &bare);
        let says = Input {
            feet: client.feet,
            velocity: client.velocity,
            controls: still,
            flags: Flags {
                vertical_collision: client.vertical_collision,
                ..Flags::default()
            },
        };
        let outcome = motion.input(&says, &snow, &Situation::default());
        outcome
            .correction
            .map(|velocity| (input, outcome, velocity))
    });
    let (input, outcome, velocity) = corrected.expect("a correction");
    assert_eq!((input, outcome.on_ground), (903, false));
    let height = outcome.feet[1];
    assert!((height - (-58.60509 - 1.62001)).abs() < 1.0e-4, "{height}");
    assert!((velocity[1] + 0.0784).abs() < 1.0e-6, "{velocity:?}");
}

/// A copy that glides level at `feet`, at a run's speed.
fn gliding(feet: [f32; 3]) -> Motion {
    let mut motion = at_rest(feet);
    motion.body.on_ground = false;
    motion.body.gliding = true;
    motion.body.velocity = [0.0, 0.0, 0.3];
    motion
}

/// No pitch gives a glide speed or height: not one no head can have either, at which
/// the glide's rules dive by the sine and climb by the sign (at -320 in every input
/// 4.7 blocks a tick after three seconds, and over 20 after four and a half).
/// The client plays by the rules as they are, with the pitch it sends.
#[test]
fn a_pitch_no_head_can_have_carries_no_glide() {
    let worn = Situation {
        elytra: Elytra::Fit,
        ..Situation::default()
    };
    let fly = |pitches: &[(f32, u32)]| {
        let start = [0.5, 100.0, 0.5];
        let mut motion = gliding(start);
        let (mut fastest, mut highest) = (0.0f32, 0.0f32);
        for &(pitch, inputs) in pitches {
            for _ in 0..inputs {
                let controls = Controls { pitch, ..walk() };
                let mut input = agreeing(&motion, controls, &SKY);
                input.flags.vertical_collision = false;
                motion.input(&input, &SKY, &worn);
                fastest = fastest.max(speed(motion.body.velocity));
                highest = highest.max(motion.body.feet[1] - start[1]);
            }
        }
        (fastest, highest)
    };
    // What the best honest dive and climb of as many inputs gets.
    let (dive, _) = fly(&[(40.0, 140)]);
    let (_, climb) = fly(&[(40.0, 60), (-40.0, 80)]);
    assert!(climb <= 0.0, "{climb}");
    for pitch in [-320.0, 320.0, -200.0, 200.0, -120.0, 120.0, 1000.0, -3.0e38] {
        let (fastest, _) = fly(&[(pitch, 140)]);
        assert!(fastest <= dive * 1.2, "{pitch}: {fastest}, honest {dive}");
        for up in [-40.0, pitch] {
            let (_, highest) = fly(&[(pitch, 60), (up, 80)]);
            assert!(highest <= 0.1, "{pitch}, then {up}: {highest} up");
        }
    }
}

/// The angles a head can have stay as they are, to the bit; the others keep the sine
/// of the pitch, by which BDS steers a swimmer, and the direction of the yaw. What is
/// no number stays none.
#[test]
fn angles_no_head_can_have_are_brought_into_range() {
    for tenth in -900..=900 {
        let pitch = tenth as f32 / 10.0;
        assert_eq!(pitch_in_range(pitch).to_bits(), pitch.to_bits());
    }
    for tenth in -3600..=3600 {
        let yaw = tenth as f32 / 10.0;
        assert_eq!(yaw_in_range(yaw).to_bits(), yaw.to_bits());
    }
    assert_eq!(pitch_in_range(120.0), 60.0);
    assert_eq!(pitch_in_range(-120.0), -60.0);
    assert_eq!(pitch_in_range(-320.0), 40.0);
    assert_eq!(yaw_in_range(-900.0), -180.0);
    let sine = |degrees: f32| f64::from(degrees).to_radians().sin();
    for step in -20_000..=20_000 {
        let angle = step as f32 * 0.5;
        let (pitch, yaw) = (pitch_in_range(angle), yaw_in_range(angle));
        assert!((-90.0..=90.0).contains(&pitch), "{angle}: {pitch}");
        assert!((sine(pitch) - sine(angle)).abs() < 1.0e-6, "{angle}");
        assert!((-360.0..=360.0).contains(&yaw), "{angle}: {yaw}");
        assert!((sine(yaw) - sine(angle)).abs() < 1.0e-6, "{angle}");
    }
    for huge in [1.0e9, -1.0e9, f32::MAX, f32::MIN] {
        assert!(pitch_in_range(huge).abs() <= 90.0);
        assert!(yaw_in_range(huge).abs() <= 180.0);
    }
    for none in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(pitch_in_range(none).is_nan() && yaw_in_range(none).is_nan());
    }
}

/// Counts the blocks read of a field.
struct Counted<'a> {
    field: &'a Field,
    read: std::cell::Cell<usize>,
}

impl Counted<'_> {
    fn count(&self, area: &Aabb) {
        let (min, max) = area.block_range();
        let blocks: usize = (0..3)
            .map(|axis| (max[axis] - min[axis] + 1) as usize)
            .product();
        self.read.set(self.read.get() + blocks);
    }
}

impl Terrain for Counted<'_> {
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        self.count(area);
        self.field.collisions(area, out);
    }
    fn loaded(&self, _: &Aabb) -> bool {
        true
    }
    fn block(&self, pos: [i32; 3]) -> Block {
        self.read.set(self.read.get() + 1);
        self.field.block(pos)
    }
}

/// However fast a body is, one input of it reads a bounded number of blocks:
/// walking, sneaking at an edge, falling and gliding, alone and where its client is
/// trusted.
#[test]
fn no_speed_makes_an_input_slow() {
    let read = |field: &Field, velocity: [f32; 3], sneak: bool, glides: bool, gear| {
        let mut motion = at_rest([0.5, 0.0, 0.5]);
        motion.body.velocity = velocity;
        motion.body.gliding = glides;
        motion.body.on_ground = !glides;
        let terrain = Counted {
            field,
            read: Default::default(),
        };
        let controls = Controls { sneak, ..walk() };
        let input = Input {
            feet: [0.5, 0.0, 0.6],
            velocity: [0.0; 3],
            controls,
            flags: Flags::default(),
        };
        let situation = Situation {
            elytra: Elytra::Fit,
            gear,
            ..Situation::default()
        };
        motion.input(&input, &terrain, &situation);
        terrain.read.get()
    };
    let snowy = Field(|[_, y, _]| match y {
        ..0 => solid(BlockKind::PowderSnow, 0.6),
        _ => Block::AIR,
    });
    for (field, gear) in [
        (&SKY, GEAR),
        (&FLOOR, GEAR),
        (
            &snowy,
            MovementGear {
                leather_boots: true,
                ..GEAR
            },
        ),
    ] {
        for (sneak, glides) in [(false, false), (true, false), (false, true)] {
            for velocity in [
                [40.0, 0.0, 40.0],
                [40.0, -40.0, 40.0],
                [0.0, 200.0, 0.0],
                [200.0, 0.0, 0.0],
                [1.0e9, -1.0e9, 1.0e9],
                [f32::MAX; 3],
            ] {
                let read = read(field, velocity, sneak, glides, gear);
                assert!(
                    read < 60_000,
                    "{velocity:?}, sneaks {sneak}, glides {glides}: {read} blocks"
                );
            }
        }
    }
}

/// The way from the copy to a client that has not heard of a hit reads the blocks
/// along it, not all between the two.
#[test]
fn a_long_way_reads_the_blocks_along_it() {
    let terrain = Counted {
        field: &SKY,
        read: Default::default(),
    };
    let there = fits_through(&terrain, [0.5, 70.0, 0.5], [60.5, 10.0, -59.5], 1.8);
    assert!(there);
    let read = terrain.read.get();
    assert!(read < 2_000, "{read} blocks");
}

/// Powder snow carries a player in leather boots and nobody else, whatever it says.
#[test]
fn powder_snow_is_ground_only_in_leather_boots() {
    let snow = Field(|[_, y, _]| match y {
        ..0 => solid(BlockKind::PowderSnow, 0.6),
        _ => Block::AIR,
    });
    for leather_boots in [false, true] {
        let gear = MovementGear {
            leather_boots,
            ..GEAR
        };
        let mut motion = at_rest([0.5, 0.0, 0.5]);
        for _ in 0..20 {
            let mut says = agreeing(&motion, walk(), &snow);
            says.feet[1] = 0.0;
            says.velocity = [0.0; 3];
            says.flags.vertical_collision = true;
            motion.input(&says, &snow, &wearing(gear));
        }
        let height = motion.body.feet[1];
        assert_eq!(height == 0.0, leather_boots, "{height}");
        assert_eq!(motion.body.on_ground, leather_boots);
    }
}

/// The keys let go, but the jump key pressed if `jump`.
fn jumps(jump: bool) -> Controls {
    Controls {
        jump,
        ..Controls::default()
    }
}

/// A press of the jump key opens an elytra in the air and the next one closes it, also
/// with an input that is not played; what the client says it starts and stops is
/// nothing, and holding the key is one press. A glide also ends when its elytra is
/// gone, and when the server ends it.
#[test]
fn a_glide_ends_when_anybody_ends_it() {
    let worn = Situation {
        elytra: Elytra::Fit,
        ..Situation::default()
    };
    let falls = || {
        let mut motion = at_rest([0.5, 100.0, 0.5]);
        motion.body.on_ground = false;
        motion
    };
    let play = |motion: &mut Motion, jump: bool| {
        let says = agreeing(motion, jumps(jump), &FLOOR);
        motion.input(&says, &FLOOR, &worn);
        motion.body.gliding
    };
    let hold = |motion: &mut Motion, jump: bool| {
        let says = agreeing(motion, jumps(jump), &FLOOR);
        motion.hold(&says);
    };
    let glider = || {
        let mut motion = falls();
        assert!(
            play(&mut motion, true) && play(&mut motion, true),
            "one press"
        );
        // Long enough that the next press closes it.
        for _ in 0..CLOSES_AFTER {
            assert!(play(&mut motion, false));
        }
        motion
    };
    let mut motion = glider();
    assert!(!play(&mut motion, true), "closed by the key");
    assert!(!play(&mut motion, true) && !play(&mut motion, false));
    assert!(play(&mut motion, true), "opened again");
    for (start, stop, mut motion) in [(true, false, falls()), (false, true, glider())] {
        let glides = motion.body.gliding;
        let mut says = agreeing(&motion, Controls::default(), &FLOOR);
        says.flags.start_gliding = start;
        says.flags.stop_gliding = stop;
        motion.input(&says, &FLOOR, &worn);
        assert_eq!(motion.body.gliding, glides, "a claim is nothing");
    }
    let mut motion = glider();
    hold(&mut motion, true);
    hold(&mut motion, false);
    assert!(
        !play(&mut motion, false),
        "closed by one that was not played"
    );
    hold(&mut motion, true);
    assert!(play(&mut motion, true), "opened by one that was not played");
    let mut motion = glider();
    hold(&mut motion, true);
    hold(&mut motion, false);
    hold(&mut motion, true);
    assert!(play(&mut motion, true), "closed and opened again");
    let mut motion = glider();
    let says = agreeing(&motion, Controls::default(), &FLOOR);
    motion.input(&says, &FLOOR, &Situation::default());
    assert!(!motion.body.gliding, "without an elytra");
    let mut motion = glider();
    motion.end_glide();
    assert!(!play(&mut motion, false), "ended by the server");
}

/// The server moves its copy at once (a piston), and the client goes there when it sees
/// it: until then its place counts as if it had, also between two pushes. One that never
/// goes is corrected, and none gets farther by it.
#[test]
fn a_client_may_follow_a_push_late() {
    let play = |motion: &mut Motion, client: &mut Body| {
        step(client, &walk(), &FLOOR);
        let says = Input {
            feet: client.feet,
            velocity: client.velocity,
            controls: walk(),
            flags: Flags {
                vertical_collision: client.vertical_collision,
                ..Flags::default()
            },
        };
        motion.input(&says, &FLOOR, &Situation::default());
    };
    for late in [0, 1, 5, 15] {
        let mut motion = at_rest([0.5, 0.0, 0.5]);
        let mut client = motion.body;
        for input in 0..40 {
            for (at, by) in [(5, [0.3, 0.0, 0.0]), (7, [0.5, 0.0, 0.0])] {
                if input == at {
                    motion.moved(by, None);
                }
                if input == at + late {
                    client.moved_by(by);
                }
            }
            play(&mut motion, &mut client);
            assert_eq!(motion.corrections, 0, "{late} late, input {input}");
            if input >= 7 {
                assert!((motion.body.feet[0] - 1.3).abs() < 0.01, "input {input}");
            }
        }
        assert!(distance(motion.body.feet, client.feet) < TINY);
        assert!(motion.moves.is_empty());
    }
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    let mut client = motion.body;
    motion.moved([0.8, 0.0, 0.0], None);
    for _ in 0..=LATE {
        play(&mut motion, &mut client);
    }
    assert!(motion.corrections > 0, "it never went");
    assert!((motion.body.feet[0] - 1.3).abs() < 0.01);
}

/// A player teleported 1.5 up into the air that says it hangs there: BDS 1.26.51 corrects
/// the input still on its way from the old place, takes none of the next claims, as the
/// client does not stand, though the first is only 0.0784 over its copy, and corrects again
/// six inputs later, 1.1451 down at 0.4475 a tick (`pvp-race-crit`, ticks 305 and 311).
#[test]
fn a_copy_falls_after_a_teleport_whatever_the_client_says() {
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    motion.teleported([0.5, 1.5, 0.5]);
    let falls = [0.0, 0.0, 0.0784, 0.2336, 0.4641, 0.7685, 1.1451];
    for (input, fell) in falls.into_iter().enumerate() {
        let says = Input {
            feet: [0.5, if input == 0 { 0.0 } else { 1.5 }, 0.5],
            ..Input::default()
        };
        let outcome = motion.input(&says, &FLOOR, &Situation::default());
        let height = motion.body.feet[1];
        assert!(
            (1.5 - height - fell).abs() < 1.0e-3,
            "input {input}: {height}"
        );
        let expected = [0, 6].contains(&input);
        assert_eq!(outcome.correction.is_some(), expected, "input {input}");
    }
    assert!((motion.body.velocity[1] + 0.4475).abs() < 1.0e-3);
}

/// An honest player that is teleported into the air and hears of everything late, going
/// back to the input a correction names and playing the ones since anew: one correction
/// brings it onto the fall, and only as many more as were on their way by then.
#[test]
fn a_late_player_teleported_into_the_air_is_not_corrected_again_and_again() {
    for late in [0, 1, 3, 6, 10] {
        let mut motion = at_rest([0.5, 0.0, 0.5]);
        let mut client = motion.body;
        let mut on_its_way: Vec<(usize, usize, Body)> = Vec::new();
        let (mut corrected, mut last) = (0, 0);
        for input in 0..90 {
            if input == 5 {
                motion.teleported([0.5, 30.0, 0.5]);
            }
            step(&mut client, &Controls::default(), &FLOOR);
            let says = Input {
                feet: client.feet,
                velocity: client.velocity,
                ..Input::default()
            };
            let outcome = motion.input(&says, &FLOOR, &Situation::default());
            if outcome.correction.is_some() {
                corrected += 1;
                last = input;
                on_its_way.push((input + late, input, motion.body));
            }
            on_its_way.retain(|(heard, sent, body)| {
                if *heard > input {
                    return true;
                }
                client = *body;
                for _ in *sent..input {
                    step(&mut client, &Controls::default(), &FLOOR);
                }
                false
            });
        }
        assert!(
            corrected <= 1 + late / 6 + usize::from(late == 6),
            "{late} late: {corrected}"
        );
        assert!(
            last <= 5 + late + 1,
            "{late} late: still corrected at {last}"
        );
        assert!(
            distance(motion.body.feet, client.feet) < TINY,
            "{late} late"
        );
    }
}

/// What a client gains by its word is an allowance: half a block at once and 0.7 blocks a
/// second after that, however it goes about it.
#[test]
fn a_word_moves_the_copy_no_farther_than_its_allowance() {
    for ahead in [0.051, 0.07, 0.099] {
        let mut motion = at_rest([0.5, 0.0, 0.5]);
        for _ in 0..200 {
            let [x, y, z] = motion.body.feet;
            motion.input(&stands_at([x + ahead, y, z]), &FLOOR, &Situation::default());
        }
        let went = motion.body.feet[0] - 0.5;
        // And 0.005 a tick of pull, twice that with the ground's friction.
        assert!(
            went <= 0.5 + 200.0 * (0.035 + 0.011),
            "{ahead} ahead: {went}"
        );
    }
}

/// The input of a client that says it stands at `feet`.
fn stands_at(feet: [f32; 3]) -> Input {
    Input {
        feet,
        flags: Flags {
            vertical_collision: true,
            ..Flags::default()
        },
        ..Input::default()
    }
}

/// No fall ends by a client's word: one that taps the jump key and says with every input
/// that it stands a little over where the copy ends it, falls as an honest one does, also
/// along a wall it says it is a little in, which is under that place and no ground. (It
/// climbed: it stood on its word at the top of each jump.)
#[test]
fn a_word_ends_no_fall() {
    let wall = Field(|[x, y, _]| if y < 0 || x == 1 { STONE } else { Block::AIR });
    let fall = |into: f32, over: f32| {
        let mut motion = at_rest([0.7, 60.0, 0.5]);
        for input in 0..60 {
            let taps = Controls {
                jump: input % 2 == 0,
                ..Controls::default()
            };
            let mut own = motion.body;
            step(&mut own, &taps, &wall);
            let [x, y, z] = own.feet;
            let mut says = stands_at([x + into, y + over, z]);
            says.controls = taps;
            motion.input(&says, &wall, &Situation::default());
        }
        motion.body.feet[1]
    };
    let honest = fall(0.0, 0.0);
    for over in [-0.01, 0.051, 0.3] {
        for into in [0.0, 0.00499, 0.06, 0.099] {
            let height = fall(into, over);
            // What the pull makes of a second: more than 40 blocks deep all the same.
            assert!(
                height < honest + 5.0,
                "{over} over, {into} in: {height}, {honest}"
            );
        }
    }
}

/// A sticky piston on a clock pushes and pulls a player before its client saw either: it
/// is where it was, and may go there and back when it sees them. None is forgotten
/// because both together are nothing.
#[test]
fn a_client_may_follow_a_push_and_a_pull_late() {
    for late in [2, 5, 10] {
        let mut motion = at_rest([0.5, 0.0, 0.5]);
        let mut client = motion.body;
        // Steps no `f32` adds up to nothing at these places.
        let clock = [
            (5, 0.7),
            (6, 0.3),
            (9, -0.7),
            (10, -0.3),
            (13, 0.7),
            (14, 0.3),
        ];
        for input in 0..60 {
            for (at, by) in clock {
                if input == at {
                    motion.moved([by, 0.0, 0.0], None);
                }
                if input == at + late {
                    client.moved_by([by, 0.0, 0.0]);
                }
            }
            step(&mut client, &walk(), &FLOOR);
            let says = Input {
                feet: client.feet,
                velocity: client.velocity,
                controls: walk(),
                flags: Flags {
                    vertical_collision: client.vertical_collision,
                    ..Flags::default()
                },
            };
            motion.input(&says, &FLOOR, &Situation::default());
            assert_eq!(motion.corrections, 0, "{late} late, input {input}");
        }
        assert!(
            (motion.body.feet[0] - 1.5).abs() < 0.01,
            "{:?}",
            motion.body
        );
        assert!(motion.moves.is_empty());
    }
}

/// Slime throws the copy along the push, whatever its speed was: BDS 1.26.51 stops a
/// player that walks over it (`walk_up_slime` of `corpus-moved.json`).
#[test]
fn a_thrown_copy_flies_on() {
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    motion.body.velocity[2] = 0.1;
    motion.moved([0.0, 1.0, 0.0], Some([0.0, 1.0, 0.0]));
    assert_eq!(motion.body.velocity, [0.0, 1.0, 0.0]);
    assert_eq!(motion.body.feet, [0.5, 1.0, 0.5]);
    assert!(!motion.body.on_ground);
    motion.moved([f32::NAN; 3], None);
    motion.moved([0.0; 3], Some([f32::NAN; 3]));
    assert_eq!(motion.body.velocity, [0.0, 1.0, 0.0]);
    assert_eq!(motion.body.feet, [0.5, 1.0, 0.5]);
}

/// The flight slime gives is no part of the push a client may be behind by: BDS judges a
/// late one, and so does the copy. It is corrected onto the flight, not off it, and once
/// it plays the same flight it is left alone.
#[test]
fn a_client_late_for_a_throw_is_corrected_onto_the_flight() {
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    let mut client = motion.body;
    let (mut top, mut last) = (0.0f32, 0);
    for input in 0..60 {
        if input == 5 {
            motion.moved([0.0, 1.0, 0.0], Some([0.0, 1.0, 0.0]));
        }
        step(&mut client, &Controls::default(), &FLOOR);
        let before = motion.corrections;
        let says = Input {
            feet: client.feet,
            velocity: client.velocity,
            controls: Controls::default(),
            flags: Flags::default(),
        };
        motion.input(&says, &FLOOR, &Situation::default());
        top = top.max(motion.body.feet[1]);
        if motion.corrections > before {
            client = motion.body;
            last = input;
        }
    }
    assert!((5..10).contains(&last), "last corrected at input {last}");
    assert!(top > 5.0, "it flew {top} high");
    assert!(distance(motion.body.feet, client.feet) < TINY);
}

/// A client that sends nothing while a piston runs leaves no endless list behind.
#[test]
fn moves_nobody_answers_do_not_pile_up() {
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    for _ in 0..10_000 {
        motion.moved([0.1, 0.0, 0.0], None);
        motion.moved([-0.1, 0.0, 0.0], None);
        motion.moved([0.0; 3], None);
    }
    assert_eq!(motion.moves.len(), MOST_MOVES);
}

/// A copy on a boat stays on it, though its client says it is a little lower: BDS takes
/// places within a tenth of a block, and in the boat nothing would hold it any more.
#[test]
fn no_claim_sinks_into_what_carries_the_copy() {
    let boat = Solid {
        aabb: Aabb::from_feet([0.5, 0.0, 0.5], 1.4, 0.455),
        top_only: false,
    };
    let ghast = Solid {
        aabb: Aabb::from_feet([0.5, -3.545, 0.5], 4.0, 4.0),
        top_only: true,
    };
    for solid in [boat, ghast] {
        let among = crate::movement::Among {
            terrain: &FLOOR,
            solids: &[solid],
        };
        let mut motion = at_rest([0.5, 0.455, 0.5]);
        for input in 0..40 {
            let says = Input {
                feet: [0.5, 0.455 - 0.07, 0.5],
                ..Input::default()
            };
            motion.input(&says, &among, &Situation::default());
            let height = motion.body.feet[1];
            assert!((height - 0.455).abs() < 1.0e-4, "input {input}: {height}");
        }
    }
}

/// A press in an input that is not played opens an elytra once, also for the copy that
/// has not heard of a knockback.
#[test]
fn a_press_that_is_not_played_counts_once_for_every_copy() {
    let worn = Situation {
        elytra: Elytra::Fit,
        ..Situation::default()
    };
    let mut motion = at_rest([0.5, 100.0, 0.5]);
    motion.body.on_ground = false;
    motion.give(Impulse::To([0.0, 0.4, 0.3]));
    let says = agreeing(&motion, jumps(false), &SKY);
    motion.input(&says, &SKY, &worn);
    let says = agreeing(&motion, jumps(true), &SKY);
    motion.hold(&says);
    motion.input(&says, &SKY, &worn);
    let unheard = motion.unheard.expect("the client shows no knockback");
    assert!(motion.body.gliding && unheard.body.gliding);
}

/// The server hears of a glide that ended between two of its ticks, though another
/// began since.
#[test]
fn a_glide_that_ended_between_two_ticks_is_told() {
    let worn = Situation {
        elytra: Elytra::Fit,
        ..Situation::default()
    };
    let mut motion = gliding([0.5, 100.0, 0.5]);
    motion.body.glided = CLOSES_AFTER;
    assert!(!motion.take_closed());
    for jump in [true, false, true] {
        let says = agreeing(&motion, jumps(jump), &SKY);
        motion.input(&says, &SKY, &worn);
    }
    assert!(motion.body.gliding);
    assert!(motion.take_closed() && !motion.take_closed());
}

/// The second press of the double tap that ends a creative flight opens an elytra, in
/// the same input (BDS 1.26.51, `fly_stop_double` of `corpus-elytra.json`).
#[test]
fn the_double_tap_that_ends_a_flight_opens_an_elytra() {
    for (elytra, glides) in [(Elytra::Fit, true), (Elytra::None, false)] {
        let mut motion = at_rest([0.5, 100.0, 0.5]);
        for (jump, flight) in [(false, true), (true, true), (false, true), (true, false)] {
            let situation = Situation {
                flight,
                elytra,
                ..Situation::default()
            };
            assert!(!motion.body.gliding);
            let says = agreeing(&motion, jumps(jump), &SKY);
            motion.input(&says, &SKY, &situation);
        }
        assert_eq!(motion.body.gliding, glides);
    }
}

/// The key of a jump opens nothing until it was let go, in water it opens nothing,
/// nor on a ladder or under levitation.
#[test]
fn an_elytra_opens_only_in_free_air() {
    let worn = Situation {
        elytra: Elytra::Fit,
        ..Situation::default()
    };
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    let mut glided = Vec::new();
    for jump in [true, true, true, false, true] {
        let says = agreeing(&motion, jumps(jump), &FLOOR);
        motion.input(&says, &FLOOR, &worn);
        glided.push(motion.body.gliding);
    }
    assert_eq!(glided, [false, false, false, false, true]);
    let pool = Field(|_| liquid(LiquidKind::Water, 0, BlockKind::Plain));
    let ladder = Field(|_| solid(BlockKind::Climbable, 0.6));
    for (field, levitation) in [(pool, 0), (ladder, 0), (SKY, 1)] {
        let mut motion = at_rest([0.5, 50.0, 0.5]);
        let mut situation = worn;
        situation.effects.levitation = levitation;
        for jump in [false, false, true, false, true] {
            let says = agreeing(&motion, jumps(jump), &field);
            motion.input(&says, &field, &situation);
            assert!(!motion.body.gliding);
        }
    }
}

/// With an elytra too worn for it no input starts a glide, however often a client
/// presses the key: after the server ends the glide the copy falls. (It used to start
/// again with each input that said so: 460 blocks from 60 up.)
#[test]
fn a_worn_out_elytra_starts_no_glide() {
    let run = |starts: bool| {
        let mut motion = at_rest([0.5, 60.0, 0.5]);
        motion.body.on_ground = false;
        let mut situation = Situation {
            elytra: Elytra::Fit,
            ..Situation::default()
        };
        for input in 0..400 {
            // What the server does with one that has a point left, after a second.
            if input == 20 {
                assert!(motion.body.gliding);
                motion.end_glide();
            }
            if input == 1 {
                situation.elytra = Elytra::WornOut;
            }
            let ahead = Controls {
                sprint: true,
                jump: input == 0 || (starts && input > 20 && input % 2 == 0),
                ..walk()
            };
            let says = agreeing(&motion, ahead, &FLOOR);
            motion.input(&says, &FLOOR, &situation);
            assert_eq!(motion.body.gliding, input < 20, "input {input}");
            if motion.body.on_ground {
                break;
            }
        }
        motion.body.feet[2]
    };
    assert_eq!(run(true), run(false));
}

/// What a fall is counted by. The copy says how fast it came into each input it
/// glided through: a glide begun a few inputs before the ground came in fast, and
/// one that was refused on the ground is none. It says when it took a knockback its
/// client shows late, or never.
#[test]
fn the_copy_says_what_a_fall_is_counted_by() {
    let worn = Situation {
        elytra: Elytra::Fit,
        ..Situation::default()
    };
    let still = Controls::default();
    // A start on the ground is no glide, whatever follows.
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    for input in 0..5 {
        let jump = Controls {
            jump: input == 0,
            ..still
        };
        let says = agreeing(&motion, jump, &FLOOR);
        let outcome = motion.input(&says, &FLOOR, &worn);
        assert_eq!(outcome.glide, None, "input {input}");
    }
    // A glide begun just above the ground: the landing is short, its speed is not.
    let mut motion = at_rest([0.5, 40.0, 0.5]);
    motion.body.on_ground = false;
    let mut came = Vec::new();
    while !motion.body.on_ground {
        let says = agreeing(&motion, jumps(motion.body.feet[1] < 4.0), &FLOOR);
        let from = motion.body;
        let outcome = motion.input(&says, &FLOOR, &worn);
        let glides = outcome.glide.is_some();
        assert_eq!(glides, motion.body.gliding);
        if let Some(speed) = outcome.glide {
            // Give or take the judgement's pull.
            assert!((speed - from.velocity[1]).abs() < 0.006, "{speed}");
            came.push((speed, motion.body.feet[1] - from.feet[1]));
        }
    }
    let (speed, moved) = came[came.len() - 1];
    assert!(speed < -0.5 && moved > -0.5, "{came:?}");
    // A hit where it is trusted, not shown and shown ten inputs later, or never.
    let snow = Field(|[x, y, _]| match (x, y) {
        (_, ..0) => STONE,
        (1, _) => solid(BlockKind::PowderSnow, 0.6),
        _ => Block::AIR,
    });
    for shows in [true, false] {
        let mut motion = at_rest([0.5, 0.0, 0.5]);
        motion.give(Impulse::To([0.0, 0.4, 0.0]));
        let mut client = at_rest([0.5, 0.0, 0.5]).body;
        let mut late = Vec::new();
        for input in 0..30 {
            if shows && input == 10 {
                client.velocity = [0.0, 0.4, 0.0];
            }
            step(&mut client, &still, &snow);
            let says = Input {
                feet: client.feet,
                velocity: client.velocity,
                controls: still,
                flags: Flags {
                    vertical_collision: client.vertical_collision,
                    ..Flags::default()
                },
            };
            if motion.input(&says, &snow, &Situation::default()).late_push {
                late.push(input);
            }
        }
        assert_eq!(late, [if shows { 10 } else { 20 }]);
    }
}

/// What the server gives a player that it adds to its own velocity every ten inputs
/// of a glide (a riptide throw) does not add up: 4 blocks a tick is the most.
#[test]
fn what_the_server_gives_does_not_add_up() {
    let worn = Situation {
        elytra: Elytra::Fit,
        ..Situation::default()
    };
    let air = Field(|_| Block::AIR);
    let mut motion = gliding([0.5, 200.0, 0.5]);
    let mut from = 0.0;
    for input in 0..400 {
        if input % 10 == 0 {
            let [x, y, z] = motion.next_velocity();
            motion.give(Impulse::To([x, y, z + 3.0]));
        }
        if input == 300 {
            from = motion.body.feet[2];
        }
        let mut own = motion.body;
        own.velocity = motion.next_velocity();
        step(&mut own, &Controls::default(), &air);
        let says = Input {
            feet: own.feet,
            velocity: own.velocity,
            controls: Controls::default(),
            flags: Flags::default(),
        };
        motion.input(&says, &air, &worn);
    }
    assert!(motion.body.gliding);
    let a_second = (motion.body.feet[2] - from) / 5.0;
    assert!((60.0..=80.0).contains(&a_second), "{a_second}");
}

/// An input that is not played changes nothing of what the next ones are judged by:
/// positions that were taken, and disagreements, are not forgotten.
#[test]
fn an_input_that_is_not_played_forgives_nothing() {
    let run = |held: bool| {
        let mut motion = at_rest([0.5, 0.0, 0.5]);
        for _ in 0..100 {
            let mut says = agreeing(&motion, walk(), &FLOOR);
            says.feet[2] += 0.099;
            if held {
                motion.hold(&Input {
                    feet: [0.5, 0.0, 60.0],
                    ..says
                });
            }
            motion.input(&says, &FLOOR, &Situation::default());
        }
        motion.body.feet[2]
    };
    assert_eq!(run(true), run(false));
}

/// The cold slows a walk by 0.05 of its 0.1, before a potion multiplies it; and as
/// it changes with every input, it is no change of effects: an earlier potion that
/// a client has not heard of is remembered through it.
#[test]
fn the_cold_slows_a_walk_and_hides_no_late_potion() {
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    let mut effects = MovementEffects::default();
    for input in 0..=10 {
        effects.cold = input as f32 / 10.0;
        effects.speed = u8::from(input >= 5);
        motion.follow(&effects, &GEAR);
    }
    assert!((motion.body.walk_speed() - 0.05 * 1.2).abs() < 1.0e-6);
    let (late, left) = motion.late_effects.expect("the walk without the potion");
    assert_eq!((late.speed, late.cold, left), (0, 1.0, LATE - 5));
}

/// An impulse that is no number moves nobody.
#[test]
fn an_impulse_that_is_no_number_is_ignored() {
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    let good = motion.clone();
    motion.give(Impulse::To([0.0, f32::NAN, 0.0]));
    motion.give(Impulse::To([f32::INFINITY, 0.0, 0.0]));
    assert_eq!(motion, good);
}

/// The first input after a join or a respawn starts the copy where the client
/// is, but not at a speed it cannot have there, nor on ground there is not.
#[test]
fn a_spawn_gives_no_speed_and_no_ground() {
    for (feet, on_ground) in [([0.5, 0.0, 0.5], true), ([0.5, 1.5, 0.5], false)] {
        let mut motion = Motion::spawned([0.5, 0.0, 0.5]);
        let lie = Input {
            feet,
            velocity: [4.0, 4.0, 4.0],
            controls: walk(),
            flags: Flags {
                vertical_collision: true,
                ..Flags::default()
            },
        };
        let outcome = motion.input(&lie, &FLOOR, &Situation::default());
        assert_eq!(outcome.judgement, Judgement::Trusted(Trust::Spawn));
        assert_eq!((outcome.feet, outcome.on_ground), (feet, on_ground));
        let from = motion.body.feet;
        motion.input(
            &agreeing(&motion, walk(), &FLOOR),
            &FLOOR,
            &Situation::default(),
        );
        let moved = offset(from, motion.body.feet);
        assert!(moved[0].hypot(moved[2]) < 0.4, "{moved:?}");
        assert!(moved[1] < 0.35, "{moved:?}");
    }
}

/// [`FLOOR`], whose blocks are not there before `loaded` says so.
struct Late {
    loaded: std::cell::Cell<bool>,
}

impl Terrain for Late {
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        if self.loaded.get() {
            FLOOR.collisions(area, out);
        }
    }
    fn loaded(&self, _: &Aabb) -> bool {
        self.loaded.get()
    }
    fn block(&self, pos: [i32; 3]) -> Block {
        if self.loaded.get() {
            FLOOR.block(pos)
        } else {
            Block::AIR
        }
    }
}

/// A client whose first input comes before the blocks of a spawn point in the floor
/// is taken on top of it by the next one, and does not sink into it.
#[test]
fn a_spawn_waits_for_its_blocks() {
    let (spawn, top) = ([0.5, -0.62, 0.5], [0.5, 0.0, 0.5]);
    let terrain = Late {
        loaded: false.into(),
    };
    let mut motion = Motion::spawned(spawn);
    let stands = Input {
        feet: top,
        flags: Flags {
            vertical_collision: true,
            ..Flags::default()
        },
        ..Input::default()
    };
    for _ in 0..3 {
        motion.input(&stands, &terrain, &Situation::default());
        assert_eq!(motion.body.feet, spawn, "nothing to stand on yet");
    }
    terrain.loaded.set(true);
    let outcome = motion.input(&stands, &terrain, &Situation::default());
    assert_eq!(outcome.judgement, Judgement::Trusted(Trust::Spawn));
    for _ in 0..5 {
        let outcome = motion.input(&stands, &terrain, &Situation::default());
        assert_eq!((outcome.feet, outcome.correction), (top, None));
    }
}

/// A place behind a wall is not taken under any trust, however near and free it
/// is: the way there is what counts.
#[test]
fn nothing_is_taken_through_a_wall() {
    let behind = [0.5, 0.0, 3.4];
    let from = [0.5, 0.0, 1.65];
    // The spawn, within its two blocks.
    let mut motion = Motion::spawned(from);
    let lie = Input {
        feet: behind,
        controls: walk(),
        ..Input::default()
    };
    motion.input(&lie, &WALLED, &Situation::default());
    assert!(motion.body.feet[2] < 1.8, "spawn: {motion:?}");
    // The same places with no wall between are taken.
    let mut motion = Motion::spawned(from);
    let outcome = motion.input(&lie, &FLOOR, &Situation::default());
    assert_eq!(outcome.feet, behind);
}

/// Up a step and around a corner there is a way, as the simulation moves; the
/// corner a straight line would cut is no wall.
#[test]
fn a_way_goes_up_steps_and_around_corners() {
    let corner = Field(|[x, y, z]| {
        if y < 0 || (x == 1 && z == 0) {
            STONE
        } else {
            Block::AIR
        }
    });
    let (from, to) = ([0.6, 0.0, 0.65], [0.75, 0.0, 1.35]);
    assert!(
        !fits_through(&corner, from, to, 1.8),
        "x first, into the block"
    );
    let to = [0.65, 0.0, 1.35];
    assert!(fits_through(&corner, from, to, 1.8));
    let stairs = Field(|[_, y, z]| {
        if y < 0 {
            STONE
        } else if y == 0 && z == 1 {
            solid(BlockKind::Bed, 0.6)
        } else {
            Block::AIR
        }
    });
    // The field's beds are whole cubes: too high for a step.
    for up in [0.0, 0.5] {
        assert!(!fits_through(&stairs, [0.5, 0.0, 0.6], [0.5, up, 0.9], 1.8));
    }
    let sand = Field(|[_, y, z]| match (y, z) {
        (..0, ..1) => solid(BlockKind::SoulSand, 0.6),
        (..0, _) => STONE,
        _ => Block::AIR,
    });
    assert!(fits_through(
        &sand,
        [0.5, -0.125, 0.6],
        [0.5, 0.0, 0.8],
        1.8
    ));
}

/// A client as a player's game is one: its own body, moved by the simulation
/// with what the server's copy does not know of on top, and what the server
/// tells it `delay` inputs late.
struct Client {
    body: Body,
    gear: MovementGear,
    delay: usize,
    /// The input a hit reaches it in, and its velocity.
    hits: Vec<(usize, [f32; 3])>,
    /// The input new effects reach it in.
    effects: Vec<(usize, MovementEffects)>,
}

/// What slows or speeds a client up that the copy does not simulate.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Odd {
    Nothing,
    /// An item in use: a fifth of the move.
    Eating,
    /// At most 6 food: the sprint key does nothing.
    Hungry,
}

impl Client {
    /// Its body after input `now` with `controls` pressed, and what it says.
    fn play(&mut self, now: usize, controls: Controls, odd: Odd, field: &Field) -> Input {
        if let Some((_, velocity)) = self.hits.iter().find(|(at, _)| *at == now) {
            self.body.velocity = *velocity;
        }
        if let Some((_, effects)) = self.effects.iter().find(|(at, _)| *at == now) {
            effects.act_on(&mut self.body);
        }
        let mut pressed = controls;
        if matches!(odd, Odd::Eating) {
            pressed.forward *= 0.2;
            pressed.strafe *= 0.2;
        }
        if matches!(odd, Odd::Eating | Odd::Hungry) {
            pressed.sprint = false;
        }
        let changes = step_in(&self.gear, &mut self.body, &pressed, field);
        Input {
            feet: self.body.feet,
            velocity: self.body.velocity,
            // As the server reads them: it sprints if it says so.
            controls: Controls {
                sprint: self.body.sprinting,
                ..controls
            },
            flags: Flags {
                vertical_collision: self.body.vertical_collision,
                horizontal_collision: self.body.horizontal_collision,
                sprinting: self.body.sprinting,
                start_jumping: changes.jumped,
                start_swimming: changes.started_swimming,
                stop_swimming: changes.stopped_swimming,
                ..Flags::default()
            },
        }
    }
}

/// The corrections of an honest client at `case` that is `odd`: 300 inputs of
/// keys it changes every few, hit every 40th input and told so `delay` inputs
/// later, its effects changing every 70th, as late. A correction reaches it as
/// late, after the hits before it; it goes back to that input and plays those
/// since again, as the game's client does.
fn corrections(case: &Case, odd: Odd, delay: usize, hit: bool, dice: &mut Dice) -> u32 {
    let mut motion = at_rest(case.start);
    let mut client = Client {
        body: motion.body,
        gear: case.situation.gear,
        delay,
        hits: Vec::new(),
        effects: Vec::new(),
    };
    case.situation.effects.act_on(&mut client.body);
    client.body.elytra = case.situation.elytra == Elytra::Fit;
    let mut situation = case.situation;
    let sneaks = if situation.gear.enchantments.swift_sneak > 0 {
        2
    } else {
        8
    };
    let mut controls = walk();
    let mut pressed = Vec::new();
    // Corrections on their way: the input they reach the client in, the one
    // they are for, and the copy after it.
    let mut told: Vec<(usize, usize, Body)> = Vec::new();
    for now in 0..300 {
        if dice.roll(8) == 0 {
            controls = Controls {
                forward: dice.pick(&[1.0, 1.0, 1.0, 0.0, -1.0]),
                strafe: dice.pick(&[0.0, 0.0, 1.0]),
                yaw: dice.roll(8) as f32 * 45.0,
                jump: dice.roll(3) == 0,
                sneak: dice.roll(sneaks) == 0,
                sprint: dice.roll(2) == 0,
                ..Default::default()
            };
        }
        if hit && now % 40 == 20 {
            let kept = motion.body.velocity;
            let push = [
                kept[0] * 0.5,
                (kept[1] * 0.5 + 0.4).min(0.4),
                kept[2] * 0.5 + 0.4,
            ];
            motion.give(Impulse::To(push));
            client.hits.push((now + client.delay, push));
        }
        if delay > 0 && now % 70 == 35 {
            situation.effects = MovementEffects {
                speed: dice.pick(&[0, 0, 1, 2]),
                slowness: dice.pick(&[0, 0, 1]),
                ..case.situation.effects
            };
            client.effects.push((now + client.delay, situation.effects));
        }
        pressed.push(controls);
        if let Some((_, input, body)) = told.iter().find(|(at, ..)| *at == now) {
            client.body = *body;
            for (again, keys) in pressed.iter().enumerate().take(now).skip(input + 1) {
                client.play(again, *keys, odd, &case.field);
            }
        }
        let input = client.play(now, controls, odd, &case.field);
        let outcome = motion.input(&input, &case.field, &situation);
        if outcome.correction.is_some() {
            // It names the place, the speed and the ground, not the pose.
            let body = Body {
                feet: outcome.feet,
                velocity: outcome.velocity,
                on_ground: outcome.on_ground,
                ..client.body
            };
            told.push((now + 1 + delay, now, body));
        }
    }
    motion.corrections
}

/// What honest clients are corrected over `runs` random runs each, by place,
/// what is odd about them, how late they hear of hits and effects, and whether
/// they are hit.
fn honest_table(runs: u32) -> Vec<(String, u32)> {
    let mut work = Vec::new();
    for case in cases()
        .into_iter()
        .filter(|case| case.goals.contains(&Goal::Far))
    {
        for odd in [Odd::Nothing, Odd::Eating, Odd::Hungry] {
            for (delay, hit) in [(0, false), (0, true), (4, false), (4, true)] {
                work.push((case, odd, delay, hit));
            }
        }
    }
    in_parallel(&work, |&(case, odd, delay, hit)| {
        let mut dice = Dice(0x600d + delay as u64);
        let total = (0..runs)
            .map(|_| corrections(&case, odd, delay, hit, &mut dice))
            .sum();
        let name = format!("{}, {odd:?}, {delay} late, hit {hit}", case.name);
        (name, total)
    })
}

/// A client that hears of hits and effects at once and does what the copy
/// simulates is never corrected, whatever it wears.
#[test]
fn honest_clients_that_hear_in_time_are_never_corrected() {
    for (name, corrections) in honest_table(3) {
        let slowed = name.contains("Eating") || name.contains("Hungry");
        if name.contains(", 0 late") && !slowed {
            assert_eq!(corrections, 0, "{name}");
        }
    }
}

/// The corrections of 200 runs a row (`RUNS`), to compare two rules by. `cargo
/// test -p unastar-rules --release -- --ignored --nocapture honest_clients_table`.
#[test]
#[ignore = "a table to read, not a check"]
fn honest_clients_table() {
    for (name, corrections) in honest_table(size("RUNS", 200) as u32) {
        println!("{name} | {corrections}");
    }
}
