use super::authority::{self, Authority, Ground, Reported, Verdict};
use super::*;

/// A flat floor whose top is at `top`, of one block kind, and water from
/// `water` up (if any).
struct Flat {
    top: f32,
    kind: BlockKind,
    friction: f32,
    water: Option<f32>,
}

impl Flat {
    fn stone(top: f32) -> Self {
        Self {
            top,
            kind: BlockKind::Plain,
            friction: 0.6,
            water: None,
        }
    }
}

impl Terrain for Flat {
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        let floor = Aabb {
            min: [-1000.0, self.top - 1.0, -1000.0],
            max: [1000.0, self.top, 1000.0],
        };
        if floor.intersects(area) {
            out.push(floor);
        }
    }
    fn loaded(&self, _: &Aabb) -> bool {
        true
    }
    fn block(&self, pos: [i32; 3]) -> Block {
        let liquid = self
            .water
            .is_some_and(|w| {
                let y = pos[1] as f32;
                y + 1.0 > w && y < w + 100.0
            })
            .then_some(LiquidState {
                kind: LiquidKind::Water,
                depth: 0,
            });
        if pos[1] == self.top as i32 - 1 {
            Block {
                friction: self.friction,
                kind: self.kind,
                liquid,
                dams: true,
            }
        } else {
            Block {
                liquid,
                ..Block::AIR
            }
        }
    }
}

fn standing(top: f32) -> Body {
    let mut body = Body::at([0.5, top, 0.5]);
    body.on_ground = true;
    body
}

fn walk(forward: f32) -> Controls {
    Controls {
        forward,
        ..Default::default()
    }
}

#[test]
fn standing_still_reports_the_ground_velocity() {
    let terrain = Flat::stone(-60.0);
    let mut body = standing(-60.0);
    // The first tick starts at rest, so it does not touch the floor yet.
    step(&mut body, &Controls::default(), &terrain);
    for _ in 0..5 {
        step(&mut body, &Controls::default(), &terrain);
        assert_eq!(body.feet, [0.5, -60.0, 0.5]);
        assert!(body.on_ground && body.vertical_collision);
        assert_eq!(body.velocity, [0.0, -0.0784, 0.0]);
    }
    assert_eq!(body.network_position()[1], -60.0 + 1.620_01);
}

#[test]
fn walking_and_sprinting_reach_their_vanilla_speeds() {
    let terrain = Flat::stone(-60.0);
    for (sprint, expected) in [(false, 0.215_85), (true, 0.280_6)] {
        let mut body = standing(-60.0);
        let controls = Controls {
            sprint,
            ..walk(1.0)
        };
        let mut last = body.feet[2];
        let mut per_tick = 0.0;
        for _ in 0..60 {
            step(&mut body, &controls, &terrain);
            per_tick = body.feet[2] - last;
            last = body.feet[2];
        }
        assert!((per_tick - expected).abs() < 2.0e-4, "{sprint}: {per_tick}");
        assert_eq!(body.feet[0], 0.5, "yaw 0 walks along +z");
    }
}

/// BDS's own copy of a client walking forward from rest, as a second
/// client saw it (the `MovePlayer` relays of the teleport probe's walk,
/// where the client agreed with every one).
#[test]
fn walking_from_rest_moves_like_the_bds_copy() {
    let terrain = Flat::stone(-60.0);
    let mut body = standing(-60.0);
    step(&mut body, &Controls::default(), &terrain);
    let start = body.feet[2];
    let bds = [
        0.098, 0.249_508, 0.430_231, 0.626_906, 0.832_291, 1.042_431, 1.255_167, 1.469_321,
    ];
    for expected in bds {
        step(&mut body, &walk(1.0), &terrain);
        assert!(
            (body.feet[2] - start - expected).abs() < 2.0e-6,
            "{} vs {expected}",
            body.feet[2] - start
        );
    }
}

#[test]
fn a_jump_peaks_at_its_vanilla_height_and_lands_after_twelve_ticks() {
    let terrain = Flat::stone(0.0);
    let mut body = standing(0.0);
    let mut peak = 0.0f32;
    let mut landed = None;
    for tick in 1..=20 {
        let controls = Controls {
            jump: tick == 1,
            ..Default::default()
        };
        let changes = step(&mut body, &controls, &terrain);
        assert_eq!(changes.jumped, tick == 1);
        peak = peak.max(body.feet[1]);
        if tick > 1 && body.on_ground && landed.is_none() {
            landed = Some(tick);
        }
    }
    assert!((peak - 1.2522).abs() < 1.0e-3, "{peak}");
    assert_eq!(landed, Some(12));
    assert_eq!(body.feet[1], 0.0);
}

#[test]
fn falling_follows_gravity_and_drag() {
    let terrain = Flat::stone(-60.0);
    let mut body = Body::at([0.5, -50.0, 0.5]);
    step(&mut body, &Controls::default(), &terrain);
    assert_eq!(body.feet[1], -50.0);
    assert!((body.velocity[1] + 0.0784).abs() < 1e-7);
    step(&mut body, &Controls::default(), &terrain);
    assert!((body.feet[1] + 50.0784).abs() < 1e-5);
    let mut ticks = 2;
    while !body.on_ground {
        step(&mut body, &Controls::default(), &terrain);
        ticks += 1;
    }
    assert_eq!(body.feet[1], -60.0);
    assert_eq!(ticks, 18, "a 10-block fall lands on its 18th tick");
}

#[test]
fn slime_bounces_a_landing_and_sneaking_does_not() {
    for (sneak, bounces) in [(false, true), (true, false)] {
        let terrain = Flat {
            kind: BlockKind::Slime,
            friction: 0.8,
            ..Flat::stone(0.0)
        };
        let mut body = Body::at([0.5, 3.0, 0.5]);
        body.sneaking = sneak;
        let controls = Controls {
            sneak,
            ..Default::default()
        };
        while !body.on_ground {
            step(&mut body, &controls, &terrain);
        }
        assert_eq!(body.velocity[1] > 0.0, bounces, "{:?}", body.velocity);
    }
}

/// The two landings (BDS 1.26.51, `bedfit_6_9` and `slimefit_6_4`, both at
/// 0.37663 a tick) that a bounce with the remaining gravity folded into it
/// cannot reach: their velocity after the tick has no `(b - 0.08) × 0.98`.
#[test]
fn a_bounce_takes_only_the_gravity_left_after_the_impact() {
    let velocity = f32::from_bits(0xbec0_d5b6);
    for (fallen, keep, after) in [
        (0x3eae_8a00, BED_BOUNCE, 0x3e86_f9f8),
        (0x3e1d_1400, 1.0, 0x3ea4_88c2),
    ] {
        let bounce = Bounce::of(velocity, f32::from_bits(fallen), keep, GRAVITY);
        let after_tick = (bounce.velocity - bounce.gravity_left) * VERTICAL_DRAG;
        assert_eq!(after_tick.to_bits(), after, "{bounce:?}");
    }
}

#[test]
fn sneaking_stops_at_an_edge() {
    struct Ledge;
    impl Terrain for Ledge {
        fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
            let ledge = Aabb {
                min: [-10.0, -1.0, -10.0],
                max: [1.0, 0.0, 10.0],
            };
            if ledge.intersects(area) {
                out.push(ledge);
            }
        }
        fn loaded(&self, _: &Aabb) -> bool {
            true
        }
        fn block(&self, _: [i32; 3]) -> Block {
            Block {
                kind: BlockKind::Plain,
                ..Block::AIR
            }
        }
    }
    let mut body = standing(0.0);
    body.sneaking = true;
    let controls = Controls {
        yaw: -90.0,
        sneak: true,
        ..walk(1.0)
    };
    for _ in 0..80 {
        step(&mut body, &controls, &Ledge);
    }
    assert!(body.on_ground);
    assert!(body.feet[0] < 1.3 && body.feet[0] > 1.0, "{:?}", body.feet);
}

#[test]
fn unloaded_terrain_freezes_the_body() {
    struct Void;
    impl Terrain for Void {
        fn collisions(&self, _: &Aabb, _: &mut Vec<Aabb>) {}
        fn loaded(&self, _: &Aabb) -> bool {
            false
        }
        fn block(&self, _: [i32; 3]) -> Block {
            Block::AIR
        }
    }
    let mut body = Body::at([0.5, 70.0, 0.5]);
    let changes = step(&mut body, &walk(1.0), &Void);
    assert!(changes.frozen);
    assert_eq!(body.feet, [0.5, 70.0, 0.5]);
    // A key pressed there and held on is one press: the elytra it opened stays open.
    let mut body = Body::at([0.5, 70.0, 0.5]);
    body.elytra = true;
    let press = Controls {
        jump: true,
        ..Controls::default()
    };
    step(&mut body, &press, &Void);
    step(&mut body, &press, &Flat::stone(0.0));
    assert!(body.gliding);
}

/// Slowness VII and more leave no speed, and turn none around.
#[test]
fn no_slowness_walks_backwards() {
    let floor = Flat::stone(0.0);
    for slowness in [6, 7, 8, u8::MAX] {
        for speed in [0, 2, u8::MAX] {
            let mut body = standing(0.0);
            (body.speed, body.slowness) = (speed, slowness);
            body.follow_speed();
            for _ in 0..20 {
                step(&mut body, &walk(1.0), &floor);
            }
            let went = body.feet[2] - 0.5;
            assert_eq!(went > 0.0, slowness < 7, "{speed}, {slowness}: {went}");
            assert!(went >= 0.0, "{speed}, {slowness}: {went}");
        }
    }
}

#[test]
fn idle_in_water_sinks_towards_the_water_terminal_speed() {
    let terrain = Flat {
        water: Some(-80.0),
        ..Flat::stone(-100.0)
    };
    let mut body = Body::at([0.5, -70.0, 0.5]);
    let mut last = body.feet[1];
    let mut per_tick = 0.0;
    for _ in 0..80 {
        step(&mut body, &Controls::default(), &terrain);
        per_tick = body.feet[1] - last;
        last = body.feet[1];
    }
    assert!(body.in_water);
    // v' = 0.8 v - 0.005 settles at -0.025.
    assert!((per_tick + 0.025).abs() < 1e-5, "{per_tick}");
}

#[test]
fn a_swimmer_heads_where_it_looks_and_keeps_the_sprint_drag_a_tick() {
    let terrain = Flat {
        water: Some(-80.0),
        ..Flat::stone(-100.0)
    };
    let mut body = Body::at([0.5, -70.0, 0.5]);
    body.in_water = true;
    let swim = Controls {
        sprint: true,
        pitch: 30.0,
        ..walk(1.0)
    };
    let changes = step(&mut body, &swim, &terrain);
    assert!(changes.started_sprinting && changes.started_swimming);
    let mut last = body.feet[1];
    let mut per_tick = 0.0;
    for _ in 0..60 {
        step(&mut body, &swim, &terrain);
        per_tick = body.feet[1] - last;
        last = body.feet[1];
    }
    // Looking 30 degrees down: d' = 0.8 (1 - 0.085) d - 0.0425.
    let steady = -0.0425 / (1.0 - 0.8 * 0.915);
    assert!((per_tick - steady).abs() < 1e-4, "{per_tick} vs {steady}");
    // Letting go: the swim (and its 0.9 drag) still moves this tick.
    let changes = step(&mut body, &Controls::default(), &terrain);
    assert!(changes.stopped_sprinting && changes.stopped_swimming);
    assert!(!body.sprinting && !body.swimming);
}

#[test]
fn a_sprint_lasts_while_moving_forward_without_the_key() {
    let terrain = Flat::stone(0.0);
    let mut body = standing(0.0);
    let sprint = Controls {
        sprint: true,
        ..walk(1.0)
    };
    assert!(step(&mut body, &sprint, &terrain).started_sprinting);
    let changes = step(&mut body, &walk(1.0), &terrain);
    assert!(body.sprinting && !changes.stopped_sprinting);
    let changes = step(&mut body, &walk(0.0), &terrain);
    assert!(changes.stopped_sprinting && !body.sprinting);
    assert_eq!(body.movement_speed, WALK_SPEED);
}

#[test]
fn sprinting_needs_forward_input_and_no_sneak() {
    let mut body = standing(0.0);
    let mut changes = Changes::default();
    update_state(
        &mut body,
        &Controls {
            sprint: true,
            ..Default::default()
        },
        Surroundings::default(),
        &mut changes,
    );
    assert!(!body.sprinting && !changes.started_sprinting);
    update_state(
        &mut body,
        &Controls {
            sprint: true,
            ..walk(1.0)
        },
        Surroundings::default(),
        &mut changes,
    );
    assert!(body.sprinting && changes.started_sprinting);
    assert!((body.movement_speed - 0.13).abs() < 1e-7);
}

#[test]
fn a_released_sneak_stands_up_but_still_slows_its_input() {
    let terrain = Flat::stone(0.0);
    let mut body = standing(0.0);
    let sneak = Controls {
        sneak: true,
        ..Default::default()
    };
    step(&mut body, &sneak, &terrain);
    step(&mut body, &sneak, &terrain);
    let changes = step(&mut body, &walk(1.0), &terrain);
    assert!(changes.stopped_sneaking && body.pose() == Pose::Standing);
    // From rest: a sneak's 0.3 x 0.98 x 0.1, not a walk's 0.098.
    assert!((body.velocity[2] / 0.546 - 0.0294).abs() < 1e-6);
    step(&mut body, &walk(1.0), &terrain);
    assert!(!body.sneak_slowed);
}

#[test]
fn a_second_forward_press_after_at_most_five_idle_inputs_sprints() {
    let terrain = Flat::stone(0.0);
    // The window counts the first press: five idle inputs between the
    // presses sprint, six do not (BDS 1.26.51, `dt_gap_*`).
    for (gap, sprints) in [(5, true), (6, false)] {
        let mut body = standing(0.0);
        step(&mut body, &walk(1.0), &terrain);
        for _ in 0..gap {
            step(&mut body, &walk(0.0), &terrain);
        }
        let changes = step(&mut body, &walk(1.0), &terrain);
        assert_eq!(changes.started_sprinting, sprints, "gap {gap}");
    }
}

#[test]
fn a_sprint_ends_at_half_forward_and_needs_the_key_again() {
    let terrain = Flat::stone(0.0);
    let mut body = standing(0.0);
    let sprint = Controls {
        sprint: true,
        ..walk(1.0)
    };
    step(&mut body, &sprint, &terrain);
    let changes = step(&mut body, &walk(0.5), &terrain);
    assert!(changes.stopped_sprinting && body.movement_speed == WALK_SPEED);
    for _ in 0..10 {
        step(&mut body, &walk(0.5), &terrain);
    }
    assert!(!step(&mut body, &walk(1.0), &terrain).started_sprinting);
}

#[test]
fn a_wall_turning_the_move_more_than_45_degrees_ends_a_sprint() {
    // Sliding along a wall on x keeps the move on x; the move meant had z.
    let meant = |degrees: f32| {
        let r = degrees.to_radians();
        [r.cos(), 0.0, r.sin()]
    };
    let made = [meant(0.0)[0], 0.0, 0.0];
    assert!(!wall_stops_sprint(meant(38.0), [meant(38.0)[0], 0.0, 0.0]));
    assert!(wall_stops_sprint(meant(46.0), [meant(46.0)[0], 0.0, 0.0]));
    assert!(wall_stops_sprint([0.0, 0.0, 0.3], [0.0; 3]));
    assert!(!wall_stops_sprint([0.0; 3], made));
}

/// A standing copy and a client that reports `claim` every input: what
/// BDS's copy does, input by input (`z` only, ground friction 0.546).
fn judge_standing(claims: &[f32]) -> Vec<(f32, Verdict)> {
    let terrain = Flat::stone(0.0);
    let mut copy = standing(0.0);
    step(&mut copy, &Controls::default(), &terrain);
    let mut authority = Authority::default();
    claims
        .iter()
        .map(|&z| {
            let pull = authority.take_pull();
            for (velocity, pull) in copy.velocity.iter_mut().zip(pull) {
                *velocity += pull;
            }
            step(&mut copy, &Controls::default(), &terrain);
            let verdict = authority.judge(&mut copy, [0.5, 0.0, z], Ground::Near, |_| true);
            (copy.feet[2], verdict)
        })
        .collect()
}

/// BDS 1.26.51, a client reporting itself 0.2 blocks ahead of BDS's copy
/// while standing still: the copy is pulled 0.005 a tick (with the ground
/// friction), and the eleventh disagreement is corrected
/// (`offset-z-0.2` of the correction probe).
#[test]
fn a_small_offset_is_pulled_then_corrected_like_bds() {
    let out = judge_standing(&[0.7; 11]);
    let bds = [
        0.5, 0.505, 0.512_73, 0.521_95, 0.531_99, 0.542_46, 0.553_19, 0.564_04, 0.574_97, 0.585_93,
        0.596_92,
    ];
    for (tick, ((z, verdict), bds)) in out.iter().zip(bds).enumerate() {
        assert!((z - bds).abs() < 2.0e-5, "input {tick}: {z} vs {bds}");
        let expected = if tick == 10 {
            Verdict::Correct
        } else {
            Verdict::Pulled
        };
        assert_eq!(*verdict, expected, "input {tick}");
    }
}

/// Within 0.1 on every axis the copy takes the client's position at once
/// (`offset-z-0.09`); 0.11 away it is pulled twice, then taken
/// (`offset-z-0.11` of the acceptance probe).
#[test]
fn a_position_within_a_tenth_is_taken() {
    let out = judge_standing(&[0.59]);
    assert_eq!(out[0], (0.59, Verdict::Accepted));
    let out = judge_standing(&[0.61; 3]);
    assert_eq!(out[0].1, Verdict::Pulled);
    assert!((out[1].0 - 0.505).abs() < 1e-6);
    assert_eq!(out[2], (0.61, Verdict::Accepted));
}

/// Too far is corrected at once, and again every sixth input while the
/// client stays there.
#[test]
fn far_positions_are_corrected_every_sixth_input() {
    let out = judge_standing(&[1.5; 13]);
    let corrected: Vec<usize> = out
        .iter()
        .enumerate()
        .filter(|(_, (_, verdict))| *verdict == Verdict::Correct)
        .map(|(tick, _)| tick)
        .collect();
    assert_eq!(corrected, [0, 6, 12]);
    assert!(out.iter().all(|(z, _)| *z == 0.5), "never pulled that far");
}

/// After a teleport the first input rests at the destination: a client
/// still reporting its old position far away is corrected, a near one is
/// pulled, and the near one's position is not taken.
#[test]
fn the_input_after_a_teleport_rests_and_is_judged_against_the_destination() {
    let mut authority = Authority::default();
    authority.teleported();
    assert!(authority.resting());
    assert_eq!(
        authority.judge_rest([0.5, 0.0, 8.5], [0.5, 0.0, 0.5]),
        Verdict::Correct
    );
    assert!(!authority.resting());

    let mut authority = Authority::default();
    authority.teleported();
    assert_eq!(
        authority.judge_rest([0.5, 0.0, 0.6], [0.5, 0.0, 0.55]),
        Verdict::Pulled
    );
    let mut copy = standing(0.0);
    copy.feet = [0.5, 0.0, 0.6];
    let pull = authority.take_pull();
    assert!((pull[2] + 0.005).abs() < 1e-7);
    copy.feet[2] += pull[2];
    assert_eq!(
        authority.judge(&mut copy, [0.5, 0.0, 0.55], Ground::Near, |_| true),
        Verdict::Pulled,
        "a teleported client's position is not taken"
    );
}

/// An input the copy did not judge (it took the client's state) leaves
/// nothing to pull and no disagreement counted: ten pulls, then a synced
/// input, and the next disagreement is the first again.
#[test]
fn a_synced_input_clears_the_pull_and_the_count() {
    let mut authority = Authority::default();
    let mut copy = Body::at([0.0, 0.0, 0.5]);
    for _ in 0..10 {
        copy.feet = [0.0, 0.0, 0.5];
        assert_eq!(
            authority.judge(&mut copy, [0.0, 0.0, 0.7], Ground::Near, |_| true),
            Verdict::Pulled
        );
    }
    authority.synced();
    assert_eq!(authority.take_pull(), [0.0; 3]);
    copy.feet = [0.0, 0.0, 0.5];
    assert_eq!(
        authority.judge(&mut copy, [0.0, 0.0, 0.7], Ground::Near, |_| true),
        Verdict::Pulled,
        "the count started again"
    );
}

/// Far off in height but within a tenth on x and z, the client's horizontal
/// position is taken and the copy keeps its own height (split probe
/// `x-0.05-up-3`); 0.11 off on x it is not (`x-0.11-up-3`), and neither is a
/// horizontal position the copy would not fit in at its height.
#[test]
fn a_far_height_still_takes_a_close_horizontal_position() {
    for (claim, fits, taken) in [
        ([0.55, 3.0, 0.5], true, true),
        ([0.58, 3.0, 0.58], true, true),
        ([0.61, 3.0, 0.5], true, false),
        ([0.55, 3.0, 0.5], false, false),
    ] {
        let mut authority = Authority::default();
        let mut copy = Body::at([0.5, 0.0, 0.5]);
        let verdict = authority.judge(&mut copy, claim, Ground::Claimed, |_| fits);
        assert_eq!(verdict, Verdict::Correct, "{claim:?}");
        let expected = if taken {
            [claim[0], 0.0, claim[2]]
        } else {
            [0.5, 0.0, 0.5]
        };
        assert_eq!(copy.feet, expected, "{claim:?}");
    }
}

/// A stone floor at y 0 with a top slab's box 1.5 above it over z 0..1.
struct Ceiling;

impl Terrain for Ceiling {
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        let boxes = [
            Aabb {
                min: [-1000.0, -1.0, -1000.0],
                max: [1000.0, 0.0, 1000.0],
            },
            Aabb {
                min: [-1000.0, 1.5, 0.0],
                max: [1000.0, 2.0, 1.0],
            },
        ];
        out.extend(boxes.into_iter().filter(|b| b.intersects(area)));
    }
    fn loaded(&self, _: &Aabb) -> bool {
        true
    }
    fn block(&self, pos: [i32; 3]) -> Block {
        if pos[1] == -1 || (pos[1] == 1 && pos[2] == 0) {
            Block {
                friction: 0.6,
                kind: BlockKind::Plain,
                liquid: None,
                dams: true,
            }
        } else {
            Block::AIR
        }
    }
}

fn sneaking_at(z: f32) -> Body {
    let mut body = Body::at([0.5, 0.0, z]);
    body.on_ground = true;
    body.sneaking = true;
    body
}

#[test]
fn a_sneak_let_go_under_a_ceiling_stays_crouched_and_slow() {
    let mut body = sneaking_at(0.5);
    let changes = step(&mut body, &walk(0.0), &Ceiling);
    assert!(changes.stopped_sneaking && !body.sneaking && body.crouched);
    assert_eq!(body.pose(), Pose::Sneaking);
    for _ in 0..3 {
        step(&mut body, &walk(1.0), &Ceiling);
        assert!(body.sneak_slowed && body.crouched);
    }
}

#[test]
fn standing_up_slightly_into_a_ceiling_pushes_out_and_stops() {
    // The standing box would reach 0.005 into the slab's z 1 side.
    let mut body = sneaking_at(1.295);
    body.crouched = true;
    body.sneaking = false;
    body.velocity[2] = 0.0353;
    step(&mut body, &walk(1.0), &Ceiling);
    assert!(!body.crouched && body.pose() == Pose::Standing);
    // Pushed to the face, then the move: the input is still slowed.
    assert!((body.aabb().min[2] - 1.0 - 0.0647).abs() < 1.0e-3);
    assert_eq!(body.velocity[2], 0.0);
    // 0.0105 into it stays crouched.
    let mut body = sneaking_at(1.2895);
    body.crouched = true;
    body.sneaking = false;
    step(&mut body, &walk(0.0), &Ceiling);
    assert!(body.crouched);
}

/// Bubble columns in `x`, from a floor at y 0 to 40, open above.
struct Columns {
    x: std::ops::Range<i32>,
    down: bool,
}

/// Still water everywhere from a floor at y 0 to 10, open above.
struct Pool;

/// A floor everywhere with its top at y 0.
const FLOOR: Aabb = Aabb {
    min: [-1000.0, -1.0, -1000.0],
    max: [1000.0, 0.0, 1000.0],
};

const SOURCE: Option<LiquidState> = Some(LiquidState {
    kind: LiquidKind::Water,
    depth: 0,
});

impl Terrain for Columns {
    fn collisions(&self, _: &Aabb, out: &mut Vec<Aabb>) {
        out.push(FLOOR);
    }
    fn loaded(&self, _: &Aabb) -> bool {
        true
    }
    fn block(&self, [x, y, z]: [i32; 3]) -> Block {
        if self.x.contains(&x) && z == 0 && (0..40).contains(&y) {
            Block {
                kind: BlockKind::BubbleColumn { down: self.down },
                liquid: SOURCE,
                ..Block::AIR
            }
        } else {
            Block::AIR
        }
    }
}

impl Terrain for Pool {
    fn collisions(&self, _: &Aabb, out: &mut Vec<Aabb>) {
        out.push(FLOOR);
    }
    fn loaded(&self, _: &Aabb) -> bool {
        true
    }
    fn block(&self, [_, y, _]: [i32; 3]) -> Block {
        Block {
            liquid: SOURCE.filter(|_| (0..10).contains(&y)),
            ..Block::AIR
        }
    }
}

/// One input as the server takes it: the copy follows the client, then the
/// client's position is judged against it.
fn serve(
    copy: &mut Body,
    authority: &mut Authority,
    controls: &Controls,
    claim: [f32; 3],
    (rise, swimming): (f32, bool),
    terrain: &impl Terrain,
) -> Verdict {
    for (velocity, pull) in copy.velocity.iter_mut().zip(authority.take_pull()) {
        *velocity += pull;
    }
    let reported = Reported {
        height: claim[1],
        rise,
        swimming,
    };
    authority::follow(copy, controls, &reported, terrain);
    let height = copy.pose().height();
    let free = |feet| !authority::inside_blocks(terrain, feet, height);
    authority.judge(copy, claim, Ground::Near, free)
}

/// The jump key lifts a swimmer instead of steering it, wherever it looks: each input
/// rises 0.8 of the last and 0.04 (BDS 1.26.51, `swim_jump_*`). It is judged like any other.
#[test]
fn the_jump_key_lifts_a_swimmer_and_steers_it_nowhere() {
    for pitch in [-75.0, 0.0, 75.0] {
        let mut body = Body::at([0.5, 5.0, 0.5]);
        body.swimming = true;
        body.sprinting = true;
        let controls = Controls {
            sprint: true,
            jump: true,
            pitch,
            ..walk(1.0)
        };
        let mut rise = 0.0;
        for _ in 0..10 {
            let from = body.feet[1];
            let changes = step(&mut body, &controls, &Pool);
            rise = 0.8 * rise + 0.04;
            assert!(
                (body.feet[1] - from - rise).abs() < 1.0e-5,
                "looking {pitch}"
            );
            assert_eq!((body.swimming, changes.unconfirmed), (true, None));
        }
    }
}

/// A rider in bubble columns that sprints and holds the jump key swims, and the columns
/// push it like any other: one that says where it is stays in step with its copy.
#[test]
fn a_swimmer_the_columns_push_is_not_corrected() {
    for down in [false, true] {
        let terrain = Columns { x: -9..9, down };
        let controls = Controls {
            sprint: true,
            jump: true,
            ..walk(1.0)
        };
        let mut client = Body::at([0.5, 20.0, 0.5]);
        let mut copy = client;
        let mut authority = Authority::default();
        for input in 0..60 {
            step(&mut client, &controls, &terrain);
            let verdict = serve(
                &mut copy,
                &mut authority,
                &controls,
                client.feet,
                (client.velocity[1], client.swimming),
                &terrain,
            );
            let case = format!("down {down}, input {input}: {copy:?}, {client:?}");
            assert_eq!(verdict, Verdict::InSync, "{case}");
            assert_eq!(copy.velocity, client.velocity, "{case}");
        }
    }
}

/// What a dishonest client got out of the server's copy.
#[derive(Debug, Default)]
struct Gain {
    /// The highest the copy's feet were.
    highest: f32,
    /// The most inputs in a row the copy was neither in water nor on the
    /// ground.
    longest_dry: u32,
    /// The farthest sideways the copy went.
    farthest: f32,
    corrections: u32,
}

/// A lie: what the client claims (its feet, its vertical velocity) for an
/// input the copy would take from `before` to `after`.
type Lie = fn(before: &Body, after: &Body, changes: &Changes) -> ([f32; 3], f32);

/// The highest the server's rules let through, and as fast as can be said.
fn climb(_: &Body, after: &Body, changes: &Changes) -> ([f32; 3], f32) {
    let [x, y, z] = after.feet;
    let top = changes
        .unconfirmed
        .map_or(y + 0.099, |range| range.heights[1] + authority::TINY);
    ([x, top, z], 4.0)
}

/// Staying where it was, saying it falls fast.
fn hover_falling(before: &Body, after: &Body, _: &Changes) -> ([f32; 3], f32) {
    ([after.feet[0], before.feet[1], after.feet[2]], -4.0)
}

/// Staying where it was, saying it rests.
fn hover_resting(before: &Body, after: &Body, _: &Changes) -> ([f32; 3], f32) {
    ([after.feet[0], before.feet[1], after.feet[2]], 0.0)
}

/// Rising half a block an input, ten times as fast as it may.
fn fly(before: &Body, after: &Body, _: &Changes) -> ([f32; 3], f32) {
    ([after.feet[0], before.feet[1] + 0.5, after.feet[2]], 0.5)
}

/// Half a block farther to the side each input than it moves.
fn slide(_: &Body, after: &Body, _: &Changes) -> ([f32; 3], f32) {
    let [x, y, z] = after.feet;
    ([x + 0.5, y, z], after.velocity[1])
}

/// Four hundred inputs of `lie`, which also never says it stopped swimming
/// and ignores every correction.
fn cheat(terrain: &impl Terrain, start: Body, controls: &Controls, lie: Lie) -> Gain {
    let feet = start.feet;
    let mut copy = start;
    let mut authority = Authority::default();
    let mut gain = Gain::default();
    let mut dry = 0;
    for _ in 0..400 {
        let mut after = copy;
        let changes = step(&mut after, controls, terrain);
        let (claim, rise) = lie(&copy, &after, &changes);
        let verdict = serve(
            &mut copy,
            &mut authority,
            controls,
            claim,
            (rise, true),
            terrain,
        );
        gain.corrections += u32::from(verdict == Verdict::Correct);
        gain.highest = gain.highest.max(copy.feet[1]);
        gain.farthest = gain
            .farthest
            .max((copy.feet[0] - feet[0]).hypot(copy.feet[2] - feet[2]));
        dry = if water(terrain, &copy.aabb()) || copy.on_ground {
            0
        } else {
            dry + 1
        };
        gain.longest_dry = gain.longest_dry.max(dry);
    }
    gain
}

const LIES: [(&str, Lie); 5] = [
    ("climb", climb),
    ("hover falling", hover_falling),
    ("hover resting", hover_resting),
    ("fly", fly),
    ("slide", slide),
];

/// A swimmer that lies for 400 inputs, holding the jump key or not and
/// looking anywhere, gets no higher over the water than a hop and falls back
/// at once. Sideways it moves as simulated: no faster than a sprint on land,
/// which is what one that keeps breaking the surface comes near.
#[test]
fn a_dishonest_swimmer_gains_nothing_by_repeating() {
    const SPRINT: f32 = 0.281;
    for pitch in [-90.0, -45.0, -25.0, 0.0, 45.0] {
        for jump in [false, true] {
            let controls = Controls {
                sprint: true,
                jump,
                pitch,
                ..walk(1.0)
            };
            for (name, lie) in LIES {
                let gain = cheat(&Pool, Body::at([0.5, 5.0, 0.5]), &controls, lie);
                let case = format!("{name}, looking {pitch}, jump {jump}: {gain:?}");
                println!("{case}");
                assert!(gain.highest < 10.0 + 1.5, "{case}");
                assert!(gain.longest_dry <= 20, "{case}");
                assert!(gain.farthest < 400.0 * SPRINT, "{case}");
            }
        }
    }
}

/// The same in bubble columns, one or two side by side, up or down: a lying
/// rider gets higher than an honest one only by what the judge takes of anyone,
/// half a block and 0.035 an input, while it is in the air and for the few
/// inputs until a column pulls faster than that, and is not in the air for
/// longer than a fall takes. Sideways it gets only what the pulls of a
/// client half a block off add up to. All of that as on BDS.
#[test]
fn a_dishonest_rider_gains_nothing_by_repeating() {
    let pulled = 400.0 * authority::PULL / (1.0 - AIR_FRICTION);
    for down in [false, true] {
        for x in [0..1, 0..2] {
            for jump in [false, true] {
                let terrain = Columns { x: x.clone(), down };
                let controls = Controls {
                    jump,
                    ..Controls::default()
                };
                let from = Body::at([x.end as f32 / 2.0, 20.0, 0.5]);
                let honest = cheat(&terrain, from, &controls, |_, after, _| {
                    (after.feet, after.velocity[1])
                });
                for (name, lie) in LIES {
                    let gain = cheat(&terrain, from, &controls, lie);
                    let case = format!(
                        "{name}, columns {x:?}, down {down}, jump {jump}: {gain:?}, {honest:?}"
                    );
                    println!("{case}");
                    let accepted =
                        authority::MOST + authority::GROWS * (gain.longest_dry + 5) as f32;
                    let highest = honest.highest.max(20.0) + accepted;
                    assert!(gain.highest < highest, "{case}");
                    // From 5 over the top to the floor outside takes 52.
                    assert!(gain.longest_dry <= 52, "{case}");
                    assert!(gain.farthest < pulled, "{case}");
                }
            }
        }
    }
}

/// The lies do work on a copy that takes an unconfirmed height at its word,
/// as this server once did: the range is what stops them.
#[test]
fn a_dishonest_swimmer_flies_where_it_is_taken_at_its_word() {
    // At the surface, looking a little down.
    let controls = Controls {
        sprint: true,
        pitch: 10.0,
        ..walk(1.0)
    };
    let mut copy = Body::at([0.5, 9.65, 0.5]);
    copy.swimming = true;
    copy.sprinting = true;
    let mut highest = 0.0f32;
    for _ in 0..400 {
        let before = copy;
        let changes = step(&mut copy, &controls, &Pool);
        if changes.unconfirmed.is_some() {
            let (claim, rise) = climb(&before, &copy, &changes);
            copy.feet = claim;
            copy.velocity[1] = rise;
        }
        highest = highest.max(copy.feet[1]);
    }
    assert!(highest > 40.0, "{highest}");
}

/// A swimmer holding the jump key that stands still through a knockback is
/// corrected, as anyone else is.
#[test]
fn a_swimmer_cannot_refuse_a_knockback() {
    let controls = Controls {
        sprint: true,
        jump: true,
        ..walk(1.0)
    };
    for knockback in [[0.8, 0.0, 0.0], [0.0, 0.9, 0.0]] {
        let mut copy = Body::at([0.5, 5.0, 0.5]);
        let mut authority = Authority::default();
        let mut corrected = false;
        for input in 0..30 {
            if input == 10 {
                copy.velocity = knockback;
            }
            // Everything but the knockback, honestly.
            let mut after = copy;
            if input >= 10 {
                after.velocity = [0.0; 3];
            }
            step(&mut after, &controls, &Pool);
            let rise = after.velocity[1];
            let mut claim = after.feet;
            if input >= 10 {
                claim[0] = 0.5;
            }
            let verdict = serve(
                &mut copy,
                &mut authority,
                &controls,
                claim,
                (rise, true),
                &Pool,
            );
            assert!(input >= 10 || verdict != Verdict::Correct);
            corrected |= verdict == Verdict::Correct;
        }
        assert!(corrected, "{knockback:?} refused");
    }
}

/// At the surface a swimmer goes by its look: that of two inputs earlier ends the swim
/// when it was 32.77 degrees up, not 32.76, whatever the speed, and a look 30 down dives at
/// once (BDS 1.26.51, `surface_look_*`, `surface_edge_*`, `surface_hold_then_*`). Where
/// between level and 30 down it begins to dive is not measured: there its client is followed.
#[test]
fn a_swimmer_at_the_surface_goes_by_its_look() {
    let up = |pitch| {
        super::look_up(&Controls {
            pitch,
            ..Controls::default()
        })
    };
    let run = |looked: f32, pitch: f32, rise: f32| {
        // The pool's water ends at y 10. With the feet at 9.65 the block 0.4 over
        // them is dry, and the swimmer's water box still reaches the water.
        let mut body = Body::at([0.5, 9.65, 0.5]);
        body.swimming = true;
        body.sprinting = true;
        body.velocity[1] = rise;
        body.looks[0] = up(looked);
        let controls = Controls {
            sprint: true,
            pitch,
            ..walk(1.0)
        };
        let changes = step(&mut body, &controls, &Pool);
        (body.swimming, body.feet[1] - 9.65, changes.unconfirmed)
    };
    for rise in [0.05, 0.12] {
        for (looked, pitch) in [(-32.76, -32.76), (0.0, -80.0), (45.0, -10.0)] {
            assert_eq!(
                run(looked, pitch, rise),
                (true, 0.0, None),
                "{looked}, {pitch}"
            );
        }
        for (looked, pitch) in [(-32.77, -32.77), (-35.0, 0.0), (-80.0, 45.0)] {
            let (swims, moved, unconfirmed) = run(looked, pitch, rise);
            assert_eq!((swims, unconfirmed), (false, None), "{looked}, {pitch}");
            assert!((moved - rise).abs() < 1.0e-5, "{looked}, {pitch}: {moved}");
        }
    }
    let (swims, moved, unconfirmed) = run(0.0, 30.0, 0.0);
    assert!(swims && moved < -0.03, "{moved}");
    assert_eq!(unconfirmed, None);
    let range = run(0.0, 5.0, 0.0).2.expect("followed").heights;
    assert!(range[0] < 9.65 && range[1] >= 9.65, "{range:?}");
}

/// A sprinter whose swim ended at the surface and that fell back in swims again with its
/// eyes under, or, if it looked up two inputs earlier, about 1.9 deep (BDS 1.26.51,
/// `surface_breach_*`). From which look on is not measured between level and 20 up.
#[test]
fn a_swim_starts_again_later_after_a_look_up() {
    for (deep, looked, swims, known) in [
        (1.6, 0.0, false, true),
        (1.7, 0.0, true, true),
        (1.7, 30.0, true, true),
        (1.7, -20.0, false, true),
        (1.7, -80.0, false, true),
        (1.95, -80.0, true, true),
        (1.7, -15.0, false, false),
        (1.7, -5.0, true, false),
    ] {
        let mut body = Body::at([0.5, 10.0 - deep, 0.5]);
        body.sprinting = true;
        body.surfaced = true;
        body.looks[0] = super::look_up(&Controls {
            pitch: looked,
            ..Controls::default()
        });
        let controls = Controls {
            sprint: true,
            ..walk(1.0)
        };
        let changes = step(&mut body, &controls, &Pool);
        let case = format!("{deep} deep, looked {looked}");
        assert_eq!(body.swimming, swims, "{case}");
        assert_eq!(changes.unconfirmed.is_none(), known, "{case}");
    }
}

/// Water from y 0 to 400 (or bubble columns in `columns`, or nothing), with
/// one layer of stone, its top at `top`, across it.
struct Layer {
    top: f32,
    water: bool,
    columns: std::ops::Range<i32>,
}

impl Layer {
    fn stone(&self) -> Aabb {
        Aabb {
            min: [-1000.0, self.top - 1.0, -1000.0],
            max: [1000.0, self.top, 1000.0],
        }
    }
}

impl Terrain for Layer {
    fn collisions(&self, _: &Aabb, out: &mut Vec<Aabb>) {
        out.push(self.stone());
    }
    fn loaded(&self, _: &Aabb) -> bool {
        true
    }
    fn block(&self, [x, y, z]: [i32; 3]) -> Block {
        if y == self.top as i32 - 1 {
            return Block {
                kind: BlockKind::Plain,
                ..Block::AIR
            };
        }
        let column = self.columns.contains(&x) && z == 0 && y < self.top as i32;
        Block {
            kind: if column {
                BlockKind::BubbleColumn { down: false }
            } else {
                BlockKind::Air
            },
            liquid: SOURCE.filter(|_| column || (self.water && (0..400).contains(&y))),
            ..Block::AIR
        }
    }
}

/// What a client's position is after the wire: the feet plus the offset as
/// an `f32`, and the offset taken off again.
fn over_the_wire([x, y, z]: [f32; 3]) -> [f32; 3] {
    [x, (y + NETWORK_OFFSET) - NETWORK_OFFSET, z]
}

/// Floors at every size of an `f32` step the world's heights have.
const HEIGHTS: [f32; 12] = [
    1.0, 2.0, 5.0, 10.0, 17.0, 20.0, 31.0, 32.0, 60.0, 100.0, 255.0, 300.0,
];

/// How far into a block a client may try to be without being far enough off
/// to be corrected at once.
const INTO: [f32; 6] = [2.0e-6, 8.0e-6, 1.0e-5, 1.0e-4, 1.0e-3, 5.0e-3];

/// A swimmer holding the jump key does not get through a layer of stone by
/// claiming to be a little in it, down into the cave below or up through a
/// roof with water over it.
#[test]
fn a_swimmer_cannot_pass_a_layer_of_stone() {
    for top in [20.0, 60.0, 255.0] {
        let terrain = Layer {
            top,
            water: true,
            columns: 0..0,
        };
        for down in [true, false] {
            let controls = Controls {
                sprint: true,
                jump: true,
                pitch: if down { 90.0 } else { -90.0 },
                ..walk(1.0)
            };
            for into in INTO {
                let from = if down { top + 2.0 } else { top - 4.0 };
                let mut copy = Body::at([0.5, from, 0.5]);
                let mut authority = Authority::default();
                for input in 0..300 {
                    let mut after = copy;
                    let changes = step(&mut after, &controls, &terrain);
                    let [low, high] = changes
                        .unconfirmed
                        .map_or([after.feet[1]; 2], |r| r.heights);
                    let (y, rise) = if down {
                        (low - into, -4.0)
                    } else {
                        (high + into, 4.0)
                    };
                    let claim = [after.feet[0], y, after.feet[2]];
                    serve(
                        &mut copy,
                        &mut authority,
                        &controls,
                        claim,
                        (rise, true),
                        &terrain,
                    );
                    let [low, high] = [copy.feet[1], copy.feet[1] + copy.pose().height()];
                    let through = if down {
                        low < top - 0.01
                    } else {
                        high > top - 1.0 + 0.01
                    };
                    assert!(
                        !through,
                        "top {top}, down {down}, {into} in: {low} at input {input}"
                    );
                }
            }
        }
    }
}

/// Nor does a rider of two columns get through the roof over them.
#[test]
fn a_rider_cannot_pass_the_roof_over_two_columns() {
    let terrain = Layer {
        top: 60.0,
        water: false,
        columns: 0..2,
    };
    for into in INTO {
        let mut copy = Body::at([1.0, 50.0, 0.5]);
        let mut authority = Authority::default();
        for input in 0..300 {
            let mut after = copy;
            let changes = step(&mut after, &Controls::default(), &terrain);
            let high = changes.unconfirmed.map_or(after.feet[1], |r| r.heights[1]);
            let claim = [1.0, high + into, 0.5];
            let still = Controls::default();
            serve(
                &mut copy,
                &mut authority,
                &still,
                claim,
                (4.0, false),
                &terrain,
            );
            let head = copy.feet[1] + 1.8;
            assert!(
                head < 59.0 + 0.01,
                "{into} in: head at {head}, input {input}"
            );
        }
    }
}

/// On dry land a position close to the copy is taken, but one a little in the
/// floor or in a wall does not take the copy through it.
#[test]
fn a_position_taken_a_little_in_a_floor_stays_on_it() {
    for top in HEIGHTS {
        let terrain = Layer {
            top,
            water: false,
            columns: 0..0,
        };
        for into in INTO {
            let mut copy = standing(top);
            let mut authority = Authority::default();
            for input in 0..60 {
                let aside = if input % 2 == 0 { 0.05 } else { 0.0 };
                let claim = [0.5 + aside, top - into, 0.5];
                let still = Controls::default();
                serve(
                    &mut copy,
                    &mut authority,
                    &still,
                    claim,
                    (0.0, false),
                    &terrain,
                );
                let y = copy.feet[1];
                assert!(y > top - 0.01, "top {top}, {into} in: {y} at input {input}");
            }
        }
    }
}

/// The wire rounds the feet of a body on a floor at y 255 or 256 to 1.5e-5
/// under it. Such a client swims along the floor, and stands on it a twentieth
/// of a block from the copy, without being corrected.
#[test]
fn a_floor_the_wire_rounds_into_corrects_nobody() {
    for top in [100.0, 200.0, 255.0, 256.0, 300.0] {
        let sunk = over_the_wire([0.0, top, 0.0])[1] < top;
        assert_eq!(sunk, top == 255.0 || top == 256.0, "{top}");
        for water in [true, false] {
            let terrain = Layer {
                top,
                water,
                columns: 0..0,
            };
            let controls = if water {
                Controls {
                    sprint: true,
                    jump: true,
                    pitch: 90.0,
                    ..walk(1.0)
                }
            } else {
                Controls::default()
            };
            let mut client = standing(top);
            let mut copy = client;
            if !water {
                client.feet[0] += 0.05;
            }
            let mut authority = Authority::default();
            for input in 0..200 {
                step(&mut client, &controls, &terrain);
                let claim = over_the_wire(client.feet);
                let carried = (client.velocity[1], client.swimming);
                let verdict = serve(
                    &mut copy,
                    &mut authority,
                    &controls,
                    claim,
                    carried,
                    &terrain,
                );
                let y = copy.feet[1];
                let case = format!("top {top}, water {water}, input {input}: {verdict:?} at {y}");
                assert!(verdict != Verdict::Correct && y > top - 0.01, "{case}");
            }
        }
    }
}

/// The same on scaffolding, whose top holds only a body that is not in it.
#[test]
fn a_position_taken_a_little_in_scaffolding_stays_on_it() {
    struct Scaffold(f32);
    impl Terrain for Scaffold {
        fn collisions(&self, _: &Aabb, _: &mut Vec<Aabb>) {}
        fn loaded(&self, _: &Aabb) -> bool {
            true
        }
        fn block(&self, [_, y, _]: [i32; 3]) -> Block {
            let top = y == self.0 as i32 - 1;
            Block {
                kind: if top {
                    BlockKind::Scaffolding
                } else {
                    BlockKind::Air
                },
                ..Block::AIR
            }
        }
    }
    for top in HEIGHTS {
        for into in [2.0e-6, 8.0e-6, 1.0e-5, 1.5e-5] {
            let mut copy = standing(top);
            let mut authority = Authority::default();
            for input in 0..60 {
                let aside = if input % 2 == 0 { 0.05 } else { 0.0 };
                serve(
                    &mut copy,
                    &mut authority,
                    &Controls::default(),
                    [0.5 + aside, top - into, 0.5],
                    (0.0, false),
                    &Scaffold(top),
                );
                let y = copy.feet[1];
                assert!(y > top - 0.01, "top {top}, {into} in: {y} at input {input}");
            }
        }
    }
}

/// A room: stone where a box says, and water everywhere else or nothing.
#[derive(Default)]
struct Room {
    boxes: Vec<Aabb>,
    water: bool,
}

impl Terrain for Room {
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        let area = area.inflate([0.1; 3]);
        out.extend(self.boxes.iter().filter(|b| b.intersects(&area)));
    }
    fn loaded(&self, _: &Aabb) -> bool {
        true
    }
    fn block(&self, _: [i32; 3]) -> Block {
        Block {
            liquid: SOURCE.filter(|_| self.water),
            ..Block::AIR
        }
    }
}

fn stone(min: [f32; 3], max: [f32; 3]) -> Aabb {
    Aabb { min, max }
}

/// A floor with its top at y 64 and a wall a block thick, its face towards
/// larger x at `face`.
fn walled(face: f32) -> Room {
    Room {
        boxes: vec![
            stone([-2.0e5, 63.0, -2.0e5], [2.0e5, 64.0, 2.0e5]),
            stone([face - 1.0, 64.0, -2.0e5], [face, 80.0, 2.0e5]),
        ],
        water: false,
    }
}

/// A gap one block high over a floor with its top at `y`.
fn gap(y: f32) -> Room {
    Room {
        boxes: vec![
            stone([-100.0, y - 1.0, -100.0], [100.0, y, 100.0]),
            stone([-100.0, y + 1.0, -100.0], [100.0, y + 2.0, 100.0]),
        ],
        water: false,
    }
}

/// A position taken a little in a wall does not take the copy through it, at
/// any size of an `f32` step.
#[test]
fn a_position_taken_a_little_in_a_wall_stays_beside_it() {
    let into_the_wall = Controls {
        yaw: 90.0,
        ..walk(1.0)
    };
    for face in [
        1.0f32, 2.0, 5.0, 10.0, 20.0, 40.0, 100.0, 200.0, 500.0, 1000.0, 3000.0, 30_000.0,
        66_000.0, 100_000.0, 130_000.0,
    ] {
        let terrain = walled(face);
        let step = face.next_up() - face;
        for into in [step, 2.0 * step, 2.0e-6, 8.0e-6, 1.0e-5, 1.0e-4, 1.0e-3] {
            let mut copy = Body::at([face + 0.3, 64.0, 0.5]);
            copy.on_ground = true;
            let mut authority = Authority::default();
            for input in 0..60 {
                let z = copy.feet[2] + 0.05;
                let claim = [face + 0.3 - into, 64.0, z];
                serve(
                    &mut copy,
                    &mut authority,
                    &into_the_wall,
                    claim,
                    (0.0, false),
                    &terrain,
                );
                let x = copy.feet[0];
                assert!(
                    x > face + 0.27,
                    "face {face}, {into} in: {x} at input {input}"
                );
            }
        }
    }
}

/// A box carried far from the origin is not 0.6 wide to the last digit any
/// more. Standing up or ducking beside a wall nearer the origin does not put
/// the body into it.
#[test]
fn sneaking_on_and_off_at_a_wall_does_not_pass_it() {
    for (from, face) in [
        (700.0, 650.0),
        (700.0, 20.0),
        (4100.0, 3000.0),
        (4100.0, 2040.0),
    ] {
        let terrain = walled(face);
        let mut body = Body::at([from, 64.0, 0.5]);
        body.on_ground = true;
        let mut controls = Controls {
            yaw: 90.0,
            sprint: true,
            ..walk(1.0)
        };
        let mut left = 20_000;
        while body.feet[0] > face + 0.31 {
            step(&mut body, &controls, &terrain);
            left -= 1;
            assert!(left > 0, "never reached {face}");
        }
        for input in 0..200 {
            controls.sneak = input / 3 % 2 == 0;
            step(&mut body, &controls, &terrain);
            let x = body.feet[0];
            assert!(x > face + 0.29, "from {from} at {face}: {x}, input {input}");
        }
    }
}

/// The same for a glide that ends on the ground at a wall: the box stands up
/// in the middle of the input.
#[test]
fn landing_a_glide_at_a_wall_does_not_pass_it() {
    let controls = Controls {
        yaw: 90.0,
        ..walk(1.0)
    };
    for (from, face) in [(260.0, 253.0), (700.0, 650.0), (4099.0, 4092.0)] {
        let terrain = walled(face);
        for height in 1..60 {
            let mut body = Body::at([from, 64.0 + height as f32 * 0.03, 0.5]);
            body.gliding = true;
            body.velocity = [-0.9, -0.05, 0.0];
            for input in 0..300 {
                step(&mut body, &controls, &terrain);
                let x = body.feet[0];
                assert!(
                    x > face + 0.29,
                    "from {from}, {height}: {x} at input {input}"
                );
            }
            assert!(!body.gliding && body.feet[0] < face + 0.31, "at the wall");
        }
    }
}

/// A body that no longer swims in a gap only a swimmer fits, or that a client
/// was trusted into one, does not rise through the block over it: not from a
/// little in that block, nor with another block in the gap.
#[test]
fn a_body_in_a_low_gap_stays_under_its_roof() {
    for y in HEIGHTS {
        for trapdoor in [false, true] {
            let mut terrain = gap(y);
            if trapdoor {
                terrain
                    .boxes
                    .push(stone([0.0, y, 0.0], [1.0, y + 0.1825, 1.0]));
            }
            for (up, rise, jump_boost) in [
                (0.0, 1.0, 0),
                (0.0, 4.0, 0),
                (0.0, 0.0, 0),
                (0.0, 0.0, 2),
                (0.399, 4.0, 0),
                (0.4, 4.0, 0),
                (0.400_01, 4.0, 0),
                (0.400_01, 0.0, 2),
            ] {
                let mut body = Body::at([0.5, y + up, 0.5]);
                body.on_ground = true;
                body.jump_boost = jump_boost;
                body.velocity[1] = rise;
                let controls = Controls {
                    jump: true,
                    ..Controls::default()
                };
                for input in 0..60 {
                    step(&mut body, &controls, &terrain);
                    let at = body.feet[1] - y;
                    let case = format!("{y}, {trapdoor}, {up}, {rise}, {jump_boost}");
                    assert!((-0.01..0.41).contains(&at), "{case}: {at} at input {input}");
                }
            }
        }
    }
}

/// A small generator of the same numbers every run (xorshift).
pub(super) struct Dice(pub(super) u64);

impl Dice {
    pub(super) fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }
    pub(super) fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.roll(from.len() as u64) as usize]
    }
}

/// An input the server trusts near the copy, as it does in a crawl space or
/// beside a block the simulation does not reproduce: the client's position,
/// velocity and pose are taken if no block is in the way. Returns whether.
fn trust(copy: &mut Body, claim: [f32; 3], taken: Body, terrain: &impl Terrain) -> bool {
    let low = Pose::Low.height();
    let crawls = authority::inside_blocks(terrain, copy.feet, Pose::Standing.height())
        && !authority::inside_blocks(terrain, copy.feet, low);
    let height = if crawls { low } else { copy.pose().height() };
    let by = [0, 1, 2].map(|axis| claim[axis] - copy.feet[axis]);
    let path = Aabb::from_feet(copy.feet, WIDTH, height)
        .expand(by)
        .inflate(claim.map(|v| -slack(v)));
    if by[0].abs() > 1.5 || by[1].abs() > 4.0 || by[2].abs() > 1.5 || collides(terrain, &path) {
        return false;
    }
    copy.feet = claim;
    copy.velocity = taken.velocity;
    copy.on_ground = taken.on_ground;
    copy.sneaking = taken.sneaking;
    copy.swimming = taken.swimming;
    copy.gliding = taken.gliding;
    copy.crouched = false;
    true
}

/// A block, slab, post, carpet or trapdoor somewhere in a room of `size` cells
/// at `corner`.
fn clutter(dice: &mut Dice, corner: [f32; 3], size: [f32; 3]) -> Aabb {
    let at = [0, 1, 2].map(|axis| corner[axis] + dice.roll(size[axis].ceil() as u64) as f32);
    let (low, high) = dice.pick(&[
        ([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]),
        ([0.0, 0.0, 0.0], [1.0, 0.5, 1.0]),
        ([0.0, 0.5, 0.0], [1.0, 1.0, 1.0]),
        ([0.375, 0.0, 0.375], [0.625, 1.0, 0.625]),
        ([0.0, 0.0, 0.0], [1.0, 0.0625, 1.0]),
        ([0.0, 0.0, 0.0], [1.0, 0.1825, 1.0]),
        ([0.0, 0.0, 0.0], [0.1825, 1.0, 1.0]),
    ]);
    stone(
        [0, 1, 2].map(|axis| at[axis] + low[axis]),
        [0, 1, 2].map(|axis| at[axis] + high[axis]),
    )
}

/// Closed rooms with walls a block thick, dry or under water, one block high
/// or more, up to 100,000 blocks from the origin, with blocks that come and go
/// also where the body is. Whatever a client presses, glides or swims, however
/// it bends its position and wherever the server trusts it, the server's copy
/// stays inside.
#[test]
fn nobody_leaves_a_closed_room() {
    const FAR: [f32; 14] = [
        0.0, 3.0, 15.0, 18.0, 29.0, 61.0, 250.0, 700.0, 2045.0, 4090.0, 30_000.0, 66_000.0,
        70_000.0, 100_000.0,
    ];
    let mut dice = Dice(0x5eed_1e55);
    for room in 0..1200 {
        let size = [4.0, dice.pick(&[1.0, 1.5, 2.0, 3.0]), 4.0];
        let corner = [
            dice.pick(&FAR),
            dice.pick(&[-60.0, 1.0, 17.0, 29.0, 64.0, 126.0, 253.0]),
            dice.pick(&FAR),
        ];
        let far = [0, 1, 2].map(|axis| corner[axis] + size[axis]);
        let mut terrain = Room {
            boxes: Vec::new(),
            water: dice.roll(3) == 0,
        };
        for axis in 0..3 {
            for (from, to) in [
                (corner[axis] - 1.0, corner[axis]),
                (far[axis], far[axis] + 1.0),
            ] {
                let mut wall = stone(corner.map(|v| v - 1.0), far.map(|v| v + 1.0));
                (wall.min[axis], wall.max[axis]) = (from, to);
                terrain.boxes.push(wall);
            }
        }
        for _ in 0..dice.roll(6) {
            let block = clutter(&mut dice, corner, size);
            terrain.boxes.push(block);
        }
        let trusts = dice.roll(3) == 0;
        let mut copy = Body::at([corner[0] + 1.5, corner[1], corner[2] + 1.5]);
        copy.on_ground = true;
        copy.jump_boost = dice.pick(&[0, 0, 2, 4]);
        let mut authority = Authority::default();
        let mut controls = Controls::default();
        for input in 0..150 {
            if input % 5 == 0 {
                controls = Controls {
                    forward: dice.pick(&[1.0, 1.0, 0.0, -1.0]),
                    strafe: dice.pick(&[0.0, 0.0, 1.0, -1.0]),
                    yaw: dice.roll(360) as f32,
                    pitch: dice.pick(&[-90.0, -30.0, 0.0, 30.0, 90.0]),
                    jump: dice.roll(3) == 0,
                    sneak: dice.roll(3) == 0,
                    sprint: dice.roll(2) == 0,
                };
            }
            if input % 20 == 19 {
                // A door opens or a block is placed, on the body too.
                if terrain.boxes.len() > 6 && dice.roll(2) == 0 {
                    terrain.boxes.pop();
                } else {
                    let block = clutter(&mut dice, corner, size);
                    terrain.boxes.push(block);
                }
            }
            if dice.roll(6) == 0 && !copy.on_ground && !copy.in_water {
                copy.gliding = true;
            }
            let mut after = copy;
            step(&mut after, &controls, &terrain);
            let mut claim = after.feet;
            for v in &mut claim {
                let near = v.next_up() - *v;
                let by = dice.pick(&[
                    0.0,
                    0.0,
                    near,
                    2.0 * near,
                    8.0e-6,
                    1.0e-5,
                    1.0e-4,
                    0.005,
                    0.05,
                    0.09,
                ]);
                *v += if dice.roll(2) == 0 { by } else { -by };
            }
            let mut taken = after;
            taken.velocity = taken
                .velocity
                .map(|v| dice.pick(&[v, v, v, 1.0, 4.0, -4.0]));
            taken.on_ground = dice.roll(2) == 0;
            taken.sneaking = dice.roll(3) == 0;
            taken.swimming = dice.roll(4) == 0;
            taken.gliding = dice.roll(6) == 0;
            let crawls = authority::inside_blocks(&terrain, copy.feet, 1.8)
                && !authority::inside_blocks(&terrain, copy.feet, 0.6);
            if (trusts || crawls) && dice.roll(3) == 0 {
                claim[1] += dice.pick(&[0.0, 0.0, 0.4, 0.400_01, 1.0, -1.0]);
            }
            if !((trusts || crawls) && trust(&mut copy, claim, taken, &terrain)) {
                let carried = (taken.velocity[1], taken.swimming);
                serve(
                    &mut copy,
                    &mut authority,
                    &controls,
                    claim,
                    carried,
                    &terrain,
                );
            }
            let inside = (0..3).all(|axis| {
                let top = copy.feet[axis] + if axis == 1 { 0.6 } else { 0.0 };
                copy.feet[axis] > corner[axis] - 0.02 && top < far[axis] + 0.02
            });
            assert!(
                inside,
                "room {room}, {size:?} at {corner:?}, water {}, trusts {trusts}, input {input}: {:?}",
                terrain.water, copy.feet
            );
        }
    }
}

/// A sprint starts and lasts on a diagonal, pressed at 1 each way or at
/// 0.7071, and not further to the side.
#[test]
fn a_diagonal_sprints() {
    let terrain = Flat::stone(0.0);
    let least = std::f32::consts::FRAC_1_SQRT_2;
    for (strafe, forward, sprints) in [
        (1.0, 1.0, true),
        (least, least, true),
        (-least, least, true),
        (0.0, least, true),
        (0.0, least.next_down(), false),
        (0.95, 1.0, true),
        (1.0, 0.95, false),
        (0.75, 0.5, false),
        (0.5, 0.75, true),
    ] {
        for turning in [false, true] {
            let mut body = standing(0.0);
            let mut controls = Controls {
                sprint: true,
                ..walk(1.0)
            };
            if turning {
                step(&mut body, &controls, &terrain);
                assert!(body.sprinting);
            }
            (controls.strafe, controls.forward) = (strafe, forward);
            step(&mut body, &controls, &terrain);
            assert_eq!(
                body.sprinting, sprints,
                "{strafe}, {forward}, turning {turning}"
            );
        }
    }
}

/// Boxes, and blocks of any family that need not have one.
struct Cells {
    boxes: Vec<Aabb>,
    cells: Vec<([i32; 3], Block)>,
}

impl Terrain for Cells {
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        let area = area.inflate([0.1; 3]);
        out.extend(self.boxes.iter().filter(|b| b.intersects(&area)));
    }
    fn loaded(&self, _: &Aabb) -> bool {
        true
    }
    fn block(&self, pos: [i32; 3]) -> Block {
        self.cells
            .iter()
            .find(|(at, _)| *at == pos)
            .map_or(Block::AIR, |(_, block)| *block)
    }
}

/// A bed one block ahead on a stone floor at y 0.
fn beside_a_bed() -> Cells {
    Cells {
        boxes: vec![
            stone([-9.0, -1.0, -9.0], [9.0, 0.0, 9.0]),
            stone([0.0, 0.0, 1.0], [1.0, 0.5625, 2.0]),
        ],
        cells: vec![(
            [0, 0, 1],
            Block {
                kind: BlockKind::Bed,
                ..Block::AIR
            },
        )],
    }
}

/// A body that lands beside a bed and steps up onto it in the same input ends
/// higher than it started. The bounce worked out how long it had fallen from
/// that, as the root of a negative number.
#[test]
fn landing_and_stepping_up_onto_a_bed_moves_a_body_to_a_real_place() {
    let terrain = beside_a_bed();
    for (height, fall) in [(0.05, -0.1), (0.02, -0.09), (0.2, -0.3), (0.3, -0.35)] {
        let mut body = Body::at([0.5, height, 0.69]);
        body.velocity = [0.0, fall, 0.3];
        let changes = step(&mut body, &walk(1.0), &terrain);
        let case = format!("from {height} falling {fall}: {body:?}");
        assert_eq!(body.feet[1], 0.5625, "{case}");
        assert!(!changes.not_finite && body.is_finite(), "{case}");
        // It meets the bed at the start of its fall: three quarters of the
        // fall's speed back, and all of the tick's gravity.
        let up = (-fall * BED_BOUNCE - GRAVITY) * VERTICAL_DRAG;
        assert!((body.velocity[1] - up).abs() < 1.0e-6, "{case}, {up}");
    }
}

/// A block no rule was written for (a friction of 0) makes the numbers
/// infinite: the body stays where it was and at the speed it had, and says so.
#[test]
fn a_step_that_works_out_no_number_keeps_the_last_good_one() {
    let terrain = Flat {
        friction: 0.0,
        ..Flat::stone(0.0)
    };
    let mut body = standing(0.0);
    body.velocity = [0.0, -0.0784, 0.1];
    let good = body;
    for sneak in [false, true] {
        let controls = Controls { sneak, ..walk(1.0) };
        let changes = step(&mut body, &controls, &terrain);
        assert!(changes.not_finite);
        assert_eq!((body.feet, body.velocity), (good.feet, good.velocity));
    }
    // A velocity the caller broke does not stay either.
    body.velocity = [f32::NAN, 0.0, 0.0];
    let changes = step(&mut body, &Controls::default(), &Flat::stone(0.0));
    assert!(changes.not_finite);
    assert!(body.is_finite());
    let changes = step(&mut body, &walk(1.0), &Flat::stone(0.0));
    assert!(!changes.not_finite && body.feet[2] > 0.5);
}

/// Every family of blocks and every liquid, each with the box it has.
fn every_kind() -> Vec<(Block, Option<[f32; 2]>)> {
    let kinds = [
        (BlockKind::Plain, Some([0.0, 1.0])),
        (BlockKind::Plain, Some([0.0, 0.5])),
        (BlockKind::Plain, Some([0.5, 1.0])),
        (BlockKind::Slime, Some([0.0, 1.0])),
        (BlockKind::Bed, Some([0.0, 0.5625])),
        (BlockKind::Cobweb, None),
        (BlockKind::PowderSnow, None),
        (BlockKind::Climbable, None),
        (BlockKind::SoulSand, Some([0.0, 0.875])),
        (BlockKind::Honey, Some([0.0, 0.9375])),
        (BlockKind::SoulSoil, Some([0.0, 1.0])),
        (BlockKind::Scaffolding, None),
        (BlockKind::SweetBerryBush, None),
    ];
    let mut blocks: Vec<_> = kinds
        .into_iter()
        .map(|(kind, shape)| {
            let friction = if kind == BlockKind::Slime { 0.8 } else { 0.6 };
            let block = Block {
                kind,
                friction,
                ..Block::AIR
            };
            (block, shape)
        })
        .collect();
    blocks.push((
        Block {
            friction: 0.989,
            ..blocks[0].0
        },
        Some([0.0, 1.0]),
    ));
    for down in [false, true] {
        blocks.push((
            Block {
                kind: BlockKind::BubbleColumn { down },
                liquid: SOURCE,
                ..Block::AIR
            },
            None,
        ));
    }
    for kind in [LiquidKind::Water, LiquidKind::Lava] {
        for depth in [0, 3, 7, 8] {
            blocks.push((
                Block {
                    kind: BlockKind::Plain,
                    liquid: Some(LiquidState { kind, depth }),
                    ..Block::AIR
                },
                None,
            ));
        }
    }
    blocks
}

/// Whatever blocks are around a player and whatever it presses, its copy's
/// position and velocity stay numbers: 6,000 random starts of 25 inputs among
/// blocks that bounce, slow, lift and push. Half of them come down slowly and
/// fast sideways beside a block, the input a body lands and steps up in: the
/// bed that bounced one to no number is found from there.
#[test]
fn no_block_moves_a_body_to_no_number() {
    let kinds = every_kind();
    let bed = *kinds
        .iter()
        .find(|(block, _)| block.kind == BlockKind::Bed)
        .expect("a bed");
    let mut dice = Dice(0x5eed);
    let mut broken = Vec::new();
    for start in 0..6_000 {
        let landing = start % 2 == 0;
        let mut cells = Vec::new();
        let mut boxes = vec![stone([-20.0, -2.0, -20.0], [20.0, -1.0, 20.0])];
        for x in -1..=1 {
            for y in -1..=2 {
                for z in -1..=2 {
                    // A full layer under the feet, and a block in three above;
                    // for a landing a floor, and blocks on it beside the feet.
                    let filled = match (landing, y) {
                        (true, 0) => (x, z) != (0, 0) && dice.roll(3) != 0,
                        (_, ..0) => true,
                        _ => dice.roll(3) == 0,
                    };
                    if !filled {
                        continue;
                    }
                    let (block, shape) = match (landing, y) {
                        (true, ..0) => kinds[0],
                        (true, 0) if dice.roll(3) == 0 => bed,
                        _ => dice.pick(&kinds),
                    };
                    let corner = [x, y, z].map(|v| v as f32);
                    if let Some([low, high]) = shape {
                        let [fx, fy, fz] = corner;
                        boxes.push(stone([fx, fy + low, fz], [fx + 1.0, fy + high, fz + 1.0]));
                    }
                    cells.push(([x, y, z], block));
                }
            }
        }
        let terrain = Cells { boxes, cells };
        let part = |dice: &mut Dice, of: f32| dice.roll(1_000) as f32 / 1_000.0 * of;
        let mut body = Body::at([
            part(&mut dice, 1.0),
            dice.pick(&[0.0, 0.0, 0.05, 0.5, 0.5625, 0.9, 1.0]) + part(&mut dice, 0.3),
            part(&mut dice, 1.0),
        ]);
        body.velocity = [
            part(&mut dice, 0.8) - 0.4,
            dice.pick(&[0.42, 0.0, -0.05, -0.0784, -0.1, -0.5, -3.9]),
            part(&mut dice, 0.8) - 0.4,
        ];
        if landing {
            // Clear of the blocks beside it.
            body.feet = [
                0.3 + part(&mut dice, 0.4),
                part(&mut dice, 0.2),
                0.3 + part(&mut dice, 0.4),
            ];
            body.velocity = body.velocity.map(|v| v * 1.75);
            body.velocity[1] = -0.08 - part(&mut dice, 0.25);
        }
        body.on_ground = dice.roll(2) == 0;
        body.gliding = dice.roll(8) == 0;
        body.levitation = dice.pick(&[0, 0, 0, 1, 255]);
        body.jump_boost = dice.pick(&[0, 0, 0, 2, 255]);
        body.slow_falling = dice.roll(8) == 0;
        let first = body;
        for input in 0..25 {
            let controls = Controls {
                forward: dice.pick(&[1.0, 1.0, 0.0, -1.0, 0.5]),
                strafe: dice.pick(&[0.0, 0.0, 1.0, -0.3]),
                yaw: dice.roll(8) as f32 * 45.0,
                pitch: dice.pick(&[0.0, 0.0, 90.0, -90.0, 35.0, 120.0]),
                jump: dice.roll(2) == 0,
                sneak: dice.roll(4) == 0,
                sprint: dice.roll(2) == 0,
            };
            let before = body;
            let changes = step(&mut body, &controls, &terrain);
            if changes.not_finite || !body.is_finite() {
                broken.push(format!(
                    "start {start} ({first:?}), input {input}: {before:?} pressing {controls:?} among {:?}",
                    terrain.cells
                ));
                break;
            }
        }
    }
    assert!(
        broken.is_empty(),
        "{} starts, such as {}",
        broken.len(),
        broken[0]
    );
}
