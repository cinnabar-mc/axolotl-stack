//! The movement corpus (`tools/movement-diff/corpus.json`) through
//! `unastar_rules::movement`, against BDS 1.26.51's own simulation of it
//! (`testdata/bds-1.26.51-movement-diff.json`, extracted by
//! `movement-diff extract` from the run `tools/movement-diff/bds_run.py`
//! made).
//!
//! Every scenario must match BDS bit for bit: the wire position on every
//! tick, ground contact on every tick, and the velocity on the ticks BDS
//! corrected (about one in six). The scenarios unastar does not match yet
//! are listed in [`KNOWN_GAPS`] with the tick they first differ at; they
//! must still differ there, so a fix shows up as a failure until the list
//! is updated.

use bds_sweep::scenario::{
    Corpus, DenseVelocities, DenseVelocity, Effect, HarnessCheck, HarnessRuns, Scenario,
    ScenarioTrace, TickState, Traces, set_block, simulate,
};
use unastar_rules::movement::authority::Verdict;
use unastar_rules::movement::impulse::Impulse;
use unastar_rules::movement::server::{
    Elytra, Flags, Input, Judgement, MAX_TRUSTED_MOVE, Motion, MovementEffects, Situation,
};
use unastar_rules::movement::{Aabb, NETWORK_OFFSET, Solid, rest, step};

/// Scenarios unastar does not simulate like BDS yet: the first tick that
/// differs, and why.
const KNOWN_GAPS: &[(&str, u32, &str)] = &[
    (
        "powder_snow_walk_into",
        19,
        "the cold of powder snow grows by the server's clock, not by the player's inputs: here two inputs had the same",
    ),
    (
        "random_344",
        45,
        "a sprint jump at the edge of a trapdoor: x off after two air ticks",
    ),
    (
        "random_388",
        20,
        "1 ULP on z in a jump from a sneak let go against a block",
    ),
    (
        "surface_swim_d2_p70_l20",
        48,
        "a swimmer falling back into the water after it broke the surface: BDS starts its swim again later than with its eyes under",
    ),
];

/// The first tick and field where `ours` differs from BDS's `theirs`.
fn first_difference(ours: &[TickState], theirs: &[TickState]) -> Option<(u32, &'static str)> {
    assert_eq!(ours.len(), theirs.len(), "tick counts differ");
    ours.iter().zip(theirs).find_map(|(ours, theirs)| {
        assert_eq!(ours.tick, theirs.tick);
        let bits = |v: [f32; 3]| v.map(f32::to_bits);
        if bits(ours.position.0) != bits(theirs.position.0) {
            return Some((ours.tick, "position"));
        }
        if let (Some(a), Some(b)) = (ours.velocity, theirs.velocity)
            && bits(a.0) != bits(b.0)
        {
            return Some((ours.tick, "velocity"));
        }
        if let (Some(a), Some(b)) = (ours.on_ground, theirs.on_ground)
            && a != b
        {
            return Some((ours.tick, "on_ground"));
        }
        None
    })
}

/// The committed BDS traces, with BDS's velocity after every input where
/// the shifted runs showed it (`movement-diff velocities`).
fn bds_traces() -> Traces {
    let mut bds: Traces =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-movement-diff.json")).unwrap();
    let dense: DenseVelocities = serde_json::from_str(include_str!(
        "../testdata/bds-1.26.51-movement-diff-velocities.json"
    ))
    .unwrap();
    for (name, outcome) in dense.scenarios {
        let DenseVelocity::Known { velocities } = outcome else {
            continue;
        };
        let trace = bds.scenarios.get_mut(&name).unwrap();
        assert_eq!(trace.ticks.len(), velocities.len(), "{name}");
        for (state, velocity) in trace.ticks.iter_mut().zip(velocities) {
            if let Some(velocity) = velocity {
                assert!(
                    state
                        .velocity
                        .is_none_or(|v| v.0.map(f32::to_bits) == velocity.0.map(f32::to_bits)),
                    "{name} tick {}: the shifted runs disagree with the committed one",
                    state.tick
                );
                state.velocity = Some(velocity);
            }
        }
    }
    bds
}

#[test]
fn unastar_moves_like_bds_in_every_scenario() {
    let corpus = Corpus::parse(include_str!("../../../tools/movement-diff/corpus.json")).unwrap();
    let bds = bds_traces();
    let mut failures = Vec::new();
    for scenario in &corpus.scenarios {
        let theirs = &bds
            .scenarios
            .get(&scenario.name)
            .unwrap_or_else(|| panic!("no BDS trace of {}", scenario.name))
            .ticks;
        let ours = simulate(scenario).unwrap().ticks;
        let difference = first_difference(&ours, theirs);
        let gap = KNOWN_GAPS
            .iter()
            .find(|(name, ..)| *name == scenario.name)
            .map(|(_, tick, _)| *tick);
        match (difference, gap) {
            (None, None) => {}
            (Some((tick, _)), Some(expected)) if tick == expected => {}
            (Some((tick, field)), _) => failures.push(format!(
                "{}: {field} differs from BDS at tick {tick} (known gap: {gap:?})",
                scenario.name
            )),
            (None, Some(tick)) => failures.push(format!(
                "{}: matches BDS now; remove its known gap (tick {tick})",
                scenario.name
            )),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The measured scenarios (`corpus-measure.json`) unastar does not move like
/// BDS in yet, by the rule it is missing: a scenario's name, or with a `_` at
/// the end what several names begin with.
const MEASURED_GAPS: &[(&str, &[&str])] = &[
    (
        "BDS moves a player by the analog move vector or the direction keys, and the scenario gives the simulation the move vector",
        &[
            "share_start_claimed_move_",
            "share_start_key_only_analog_",
            "share_start_key_only_move_",
            "share_keep_move_",
            "share_start_claimed_analog_",
            "share_keep_analog_",
            "vector_only_analog",
            "vector_only_analog_claimed",
            "vector_analog_",
            "key_up_",
            "key_left_no_",
            "move_",
        ],
    ),
    (
        "the jump key lifts a swimmer instead of steering it",
        &["swim_jump_"],
    ),
    (
        "the look two inputs earlier decides whether a swimmer holds at the surface, stops or swims again, and a dive from there starts at once",
        &[
            "surface_breach_d3_",
            "surface_breach_d4_then_pm70",
            "surface_edge_p20x20_p60x2",
            "surface_edge_p20x21_",
            "surface_edge_p25x16_",
            "surface_edge_p25x18_",
            "surface_edge_p34_5",
            "surface_edge_p34_75",
            "surface_edge_p35",
            "surface_edge_p60x9_",
            "surface_edge_p75x7_",
            "surface_hold_knocked",
            "surface_hold_then_p30",
            "surface_hold_then_p45",
            "surface_hold_then_p75",
            "surface_hold_then_pm80",
            "surface_hold_then_pm90",
            "surface_look_b20_p60_at0",
            "surface_look_b20_p60_at1",
            "surface_look_b20_p60_at12",
            "surface_look_b20_p60_at2",
            "surface_look_b20_p60_at23",
            "surface_look_b40_",
            "surface_look_s3277",
            "surface_look_s3278",
            "surface_look_s3279",
            "surface_look_s328",
            "surface_look_s329",
            "surface_look_s330",
            "surface_look_s331",
            "surface_look_s332",
        ],
    ),
    (
        "slime under water still bounces",
        &["column_launch_", "fall_slime_under_water_2"],
    ),
    (
        "a sign or an open fence gate stops a current's pull towards the water under it",
        &[
            "current_drop_gate",
            "current_drop_gate_",
            "current_drop_sign",
            "current_drop_sign_last",
        ],
    ),
    (
        "a crawling player moves 0.0648 a tick and stands up by a rule of its own",
        &[
            "crawl_exit_",
            "crawl_jump",
            "crawl_sprint_",
            "crawl_under_",
            "crawl_walk_out",
            "tunnel_",
        ],
    ),
    (
        "falling water beside a wall and flowing lava push",
        &["falling_", "lava_"],
    ),
];

/// Every measured scenario moves as on BDS, bit for bit, and a player moving
/// so is not corrected, but for those in [`MEASURED_GAPS`], which must still
/// differ.
#[test]
fn unastar_moves_like_bds_in_the_measured_scenarios() {
    assert_moves_like_bds(
        include_str!("../../../tools/movement-diff/corpus-measure.json"),
        include_str!("../testdata/bds-1.26.51-movement-measure.json"),
        MEASURED_GAPS,
        &[],
    );
}

/// The gear scenarios (`corpus-gear.json`) unastar does not move like BDS in
/// yet, as [`MEASURED_GAPS`].
const GEAR_GAPS: &[(&str, &[&str])] = &[(
    "the cold of powder snow grows by the server's clock (as in `powder_snow_walk_into`)",
    &["wv_powder_snow_1"],
)];

/// So do those of a player in depth strider, soul speed or swift sneak, or under
/// weaving.
#[test]
fn unastar_moves_like_bds_in_enchanted_gear() {
    assert_moves_like_bds(
        include_str!("../../../tools/movement-diff/corpus-gear.json"),
        include_str!("../testdata/bds-1.26.51-movement-gear.json"),
        GEAR_GAPS,
        &[],
    );
}

/// The glides and falls (`corpus-glide.json`) unastar does not move like BDS in,
/// as [`MEASURED_GAPS`].
const GLIDE_GAPS: &[(&str, &[&str])] = &[(
    "the fall kills the player, and BDS has it respawn",
    &["stop_0_55", "stop_0_6", "stop_0_7"],
)];

/// The glides at a pitch no head can have that the server corrects although they
/// move as on BDS: there they gain speed and height from nothing, and the server
/// goes by the pitch from -90 to 90 with the same sine (`pitch_in_range`). At 400,
/// which is 40, it is the same; and so is a swimmer's at any pitch.
const CORRECTED_PITCHES: &[&str] = &[
    "pitch_95_glide",
    "pitch_m95_glide",
    "pitch_180_glide",
    "pitch_m320_glide",
];

/// So do glides, opened and closed by the jump key, falls before and out of them,
/// and what is sent with a pitch no head can have.
#[test]
fn unastar_glides_like_bds() {
    assert_moves_like_bds(
        include_str!("../../../tools/movement-diff/corpus-glide.json"),
        include_str!("../testdata/bds-1.26.51-movement-glide.json"),
        GLIDE_GAPS,
        CORRECTED_PITCHES,
    );
}

/// The scenarios of `corpus-elytra.json` that do not move as on BDS bit for bit, as
/// [`MEASURED_GAPS`]. Their glides open and close with the same inputs
/// ([`an_elytra_opens_and_closes_like_bds`]).
const ELYTRA_GAPS: &[(&str, &[&str])] = &[
    ("a creative flight is the client's", &["fly_"]),
    (
        "after a jump of the yaw BDS looks one entry of its sine table beside it: a few millionths of a block",
        &["wear_"],
    ),
];

/// So do glides after a press too soon after the opening to close them.
#[test]
fn unastar_closes_an_elytra_like_bds() {
    assert_moves_like_bds(
        include_str!("../../../tools/movement-diff/corpus-elytra.json"),
        include_str!("../testdata/bds-1.26.51-movement-elytra.json"),
        ELYTRA_GAPS,
        &[],
    );
}

/// The flights that end otherwise than here: BDS ends one by a double tap of the jump
/// key, claimed or not, and unastar by the client's `StopFlying` alone.
const ENDED_BY_CLAIM: &[&str] = &["fly_stop_claimed", "fly_stop_tap", "fly_double_unclaimed"];

/// Taken as the server takes it, a client that moves as BDS's trace opens and closes its
/// elytra with the same inputs and is not corrected: also when it closes it again and
/// again, starts to fly in a glide, or ends a flight by a double tap of the jump key,
/// whose second press opens it.
#[test]
fn an_elytra_opens_and_closes_like_bds() {
    let corpus = Corpus::parse(include_str!(
        "../../../tools/movement-diff/corpus-elytra.json"
    ))
    .unwrap();
    let bds: Traces =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-movement-elytra.json")).unwrap();
    let mut glided = 0;
    for scenario in &corpus.scenarios {
        let name = scenario.name.as_str();
        if ENDED_BY_CLAIM.contains(&name) {
            continue;
        }
        let trace = &bds.scenarios[name];
        let world = scenario.world().unwrap();
        let mut motion = Motion::spawned(scenario.start.feet);
        motion.placed(scenario.start.feet);
        motion.body = scenario.start_body();
        rest(&mut motion.body, &world);
        let mut flies = false;
        for (input, theirs) in scenario.read_inputs().iter().zip(&trace.ticks) {
            // The fall after some of the flights kills the player.
            if name.starts_with("fly_") && theirs.tick == 45 {
                break;
            }
            for event in scenario
                .events
                .iter()
                .filter(|e| e.after + 1 == theirs.tick)
            {
                flies |= event.press.iter().any(|flag| flag == "startflying");
                flies &= !event.press.iter().any(|flag| flag == "stopflying");
            }
            let [x, y, z] = theirs.position.0;
            let claim = [x, y - NETWORK_OFFSET, z];
            let before = motion.body.feet;
            let sent = Input {
                feet: claim,
                velocity: [0, 1, 2].map(|axis| claim[axis] - before[axis]),
                controls: input.controls,
                flags: Flags::default(),
            };
            let situation = Situation {
                flight: flies.then_some(MAX_TRUSTED_MOVE),
                elytra: if scenario.elytra(theirs.tick) && !flies {
                    Elytra::Fit
                } else {
                    Elytra::None
                },
                ..Situation::default()
            };
            let outcome = motion.input(&sent, &world, &situation);
            assert_eq!(outcome.correction, None, "{name} tick {}", theirs.tick);
            let pose = trace.poses.range(..=theirs.tick).next_back();
            let glides = pose.is_some_and(|(_, pose)| pose.gliding);
            assert_eq!(motion.body.gliding, glides, "{name} tick {}", theirs.tick);
            glided += u32::from(glides);
        }
    }
    assert!(glided > 500, "{glided}");
}

/// The scenarios whose blocks the server sets between two inputs: BDS runs a command in
/// a tick of its own, one input before the one it was sent after to three after it. Each
/// time the commands of a scenario may come is tried, and one must match to the end.
fn assert_blocks_move_like_bds(corpus: &Corpus, traces: &str) {
    let bds: Traces = serde_json::from_str(traces).unwrap();
    let mut failures = Vec::new();
    for scenario in &corpus.scenarios {
        let name = scenario.name.as_str();
        let theirs = &bds.scenarios[name];
        let mut times: Vec<u32> = scenario.events.iter().map(|event| event.after).collect();
        times.dedup();
        let late = |[first, second]: [u32; 2]| {
            let mut scenario = scenario.clone();
            for event in &mut scenario.events {
                event.after += if event.after == times[0] {
                    first
                } else {
                    second
                };
                event.after -= 1;
            }
            scenario
        };
        let mut best = (0, "nothing");
        let found = (0..5)
            .flat_map(|first| (0..5).map(move |second| [first, second]))
            .find(|delays| {
                let ours = simulate(&late(*delays)).unwrap();
                let difference = first_difference(&ours.ticks, &theirs.ticks);
                if let Some(difference) = difference {
                    best = best.max(difference);
                }
                difference.is_none()
            });
        let Some(delays) = found else {
            failures.push(format!("{name}: {} differs at tick {}", best.1, best.0));
            continue;
        };
        if let Some((tick, apart)) = first_correction(&late(delays), theirs, false) {
            failures.push(format!("{name}: corrected at tick {tick}, {apart} apart"));
        }
        // How high it is, one after the other: BDS tells of a pose with its own tick.
        let mut heights: Vec<f32> = Vec::new();
        for height in theirs.poses.values().map(|pose| pose.height) {
            if heights.last() != Some(&height) {
                heights.push(height);
            }
        }
        let ours = pose_heights(&late(delays));
        if !heights.is_empty() && ours != heights {
            failures.push(format!("{name}: {ours:?} high, BDS {heights:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The heights of the box of a player that plays `scenario`, without repetitions.
fn pose_heights(scenario: &Scenario) -> Vec<f32> {
    let mut world = scenario.world().unwrap();
    let mut body = scenario.start_body();
    rest(&mut body, &world);
    let mut heights: Vec<f32> = Vec::new();
    for (tick, input) in (1..).zip(scenario.read_inputs()) {
        scenario.change(&mut world, tick - 1).unwrap();
        step(&mut body, &input.controls, &world);
        let height = body.pose().height();
        // As BDS tells it: 1.49, 1.8 and 0.6.
        if heights.last() != Some(&height) {
            heights.push(height);
        }
    }
    heights
}

/// The two sand fall for about 17 inputs: what lands is set here.
const SAND_LANDS: &[(&str, u32)] = &[
    ("two_sand_fall_on_open_jump", 26),
    ("two_sand_fall_on_open_still", 27),
];

/// So does a player that two blocks, a door or falling sand close on.
#[test]
fn unastar_moves_like_bds_when_blocks_close_on_the_player() {
    let mut corpus = Corpus::parse(include_str!(
        "../../../tools/movement-diff/corpus-blocks-on-a-player.json"
    ))
    .unwrap();
    for scenario in &mut corpus.scenarios {
        let Some((_, after)) = SAND_LANDS.iter().find(|(name, _)| *name == scenario.name) else {
            continue;
        };
        for (event, y) in scenario.events.iter_mut().zip([100, 101]) {
            event.after = *after;
            event.command = Some(format!("/setblock 0 {y} 2 sand"));
        }
    }
    assert_blocks_move_like_bds(
        &corpus,
        include_str!("../testdata/bds-1.26.51-movement-blocks-on-a-player.json"),
    );
}

/// So does one that any kind of block is set into: off its middle, between two, with a
/// wall behind it, in water, or with a key held.
#[test]
fn unastar_is_pushed_out_of_blocks_like_bds() {
    assert_blocks_move_like_bds(
        &Corpus::parse(include_str!(
            "../../../tools/movement-diff/corpus-closing.json"
        ))
        .unwrap(),
        include_str!("../testdata/bds-1.26.51-movement-closing.json"),
    );
}

/// What a move of a piston does to the player or to the world.
#[derive(Clone, Copy)]
enum Move {
    /// A block or its place, as `/setblock` has it.
    Set(&'static str),
    /// Along z by this much, on what it stands on.
    Along(f32),
    /// Along the axis until the player's low side is there.
    Out(usize, f32),
    /// The same, by a head half way out, which stays there until the next step.
    Head(usize, f32),
    /// Slime throws it on along the axis at a block a tick, whatever its speed was.
    Throw(usize),
}
/// What the server does before which input.
type Moves = &'static [(u32, &'static [Move])];
use Move::{Along, Head, Out, Set, Throw};

const NORTH_ARM: &str = "0 100 2 piston_arm_collision [\"facing_direction\"=2]";
const LOW_ARM: &str = "0 99 3 piston_arm_collision [\"facing_direction\"=2]";
const UP_ARM: &str = "0 100 3 piston_arm_collision [\"facing_direction\"=1]";
const FLOOR_ARM: &str = "0 99 3 sticky_piston_arm_collision [\"facing_direction\"=1]";
const GONE: Move = Set("0 99 3 air");
const STONE_OUT: Move = Set("0 100 3 stone");
const SLIME_OUT: Move = Set("0 100 3 slime");
const HONEY_OUT: Move = Set("0 100 3 honey_block");
const CARRIED_STONE: Move = Set("0 99 4 stone");
const CARRIED_SLIME: Move = Set("0 99 4 slime");
const CARRIED_HONEY: Move = Set("0 99 4 honey_block");

/// The pistons of `corpus-moved.json`, all 32: what each does to the player and before
/// which input it came to that in the recording, for BDS moves it in its own tick. How
/// far follows from the boxes, by `crates/unastar/src/server/game/redstone/piston_actors.rs`,
/// which `crates/unastar/src/entity/player_life/tests/moved.rs` plays the scenes with:
/// here the simulation is to go on from there.
const PISTONS: &[(&str, Moves)] = &[
    (
        "side_head_plain_in",
        &[(24, &[Head(2, 2.5)]), (26, &[Out(2, 3.0), Set(NORTH_ARM)])],
    ),
    (
        "side_head_plain_edge",
        &[(24, &[Out(2, 3.0), Set(NORTH_ARM)])],
    ),
    (
        "side_head_sticky_in",
        &[(23, &[Head(2, 2.5)]), (24, &[Out(2, 3.0), Set(NORTH_ARM)])],
    ),
    (
        "side_head_sticky_edge",
        &[(24, &[Out(2, 3.0), Set(NORTH_ARM)])],
    ),
    (
        "side_stone_plain_in",
        &[(24, &[Out(2, 4.0), Set(NORTH_ARM), STONE_OUT])],
    ),
    (
        "side_stone_plain_edge",
        &[(25, &[Out(2, 4.0), Set(NORTH_ARM), STONE_OUT])],
    ),
    (
        "side_stone_sticky_in",
        &[(24, &[Out(2, 4.0), Set(NORTH_ARM), STONE_OUT])],
    ),
    (
        "side_stone_sticky_edge",
        &[(25, &[Out(2, 4.0), Set(NORTH_ARM), STONE_OUT])],
    ),
    (
        "side_honey_plain_in",
        &[(26, &[Out(2, 3.9375), Set(NORTH_ARM), HONEY_OUT])],
    ),
    (
        "side_honey_plain_edge",
        &[(25, &[Out(2, 3.9375), Set(NORTH_ARM), HONEY_OUT])],
    ),
    (
        "side_honey_sticky_in",
        &[(24, &[Out(2, 3.9375), Set(NORTH_ARM), HONEY_OUT])],
    ),
    (
        "side_honey_sticky_edge",
        &[(25, &[Out(2, 3.9375), Set(NORTH_ARM), HONEY_OUT])],
    ),
    (
        "side_slime_plain_in",
        &[(26, &[Out(2, 4.0), Throw(2), Set(NORTH_ARM), SLIME_OUT])],
    ),
    (
        "side_slime_plain_edge",
        &[(24, &[Out(2, 4.0), Throw(2), Set(NORTH_ARM), SLIME_OUT])],
    ),
    (
        "side_slime_sticky_in",
        &[(24, &[Out(2, 4.0), Throw(2), Set(NORTH_ARM), SLIME_OUT])],
    ),
    (
        "side_slime_sticky_edge",
        &[(23, &[Out(2, 4.0), Throw(2), Set(NORTH_ARM), SLIME_OUT])],
    ),
    (
        "up_head_plain",
        &[(22, &[Head(1, 100.5)]), (23, &[Out(1, 101.0), Set(UP_ARM)])],
    ),
    (
        "up_head_sticky",
        &[(23, &[Head(1, 100.5)]), (25, &[Out(1, 101.0), Set(UP_ARM)])],
    ),
    ("up_stone_plain", &[(24, &[Out(1, 101.0), STONE_OUT])]),
    ("up_stone_sticky", &[(24, &[Out(1, 101.0), STONE_OUT])]),
    (
        "up_slime_plain",
        &[(26, &[Out(1, 101.0), Throw(1), SLIME_OUT])],
    ),
    (
        "up_slime_sticky",
        &[(25, &[Out(1, 101.0), Throw(1), SLIME_OUT])],
    ),
    (
        "carry_stone_plain",
        &[
            (24, &[GONE, Along(1.0)]),
            (26, &[Along(0.2), Set(LOW_ARM), CARRIED_STONE]),
        ],
    ),
    (
        "carry_stone_sticky",
        &[
            (23, &[GONE, Along(1.0)]),
            (25, &[Along(0.2), Set(LOW_ARM), CARRIED_STONE]),
        ],
    ),
    ("carry_honey_plain", &[(23, &[Along(0.5), CARRIED_HONEY])]),
    ("carry_honey_sticky", &[(24, &[Along(0.5), CARRIED_HONEY])]),
    (
        "carry_slime_plain",
        &[
            (22, &[GONE, Along(1.0)]),
            (23, &[Along(0.2), Throw(2), Set(LOW_ARM), CARRIED_SLIME]),
        ],
    ),
    (
        "carry_slime_sticky",
        &[
            (23, &[GONE, Along(1.0)]),
            (25, &[Along(0.2), Throw(2), Set(LOW_ARM), CARRIED_SLIME]),
        ],
    ),
    (
        "walk_side_head",
        &[(28, &[Head(2, 2.5)]), (30, &[Out(2, 3.0), Set(NORTH_ARM)])],
    ),
    (
        "walk_side_stone",
        &[(29, &[Out(2, 4.0), Set(NORTH_ARM), STONE_OUT])],
    ),
    (
        "walk_side_slime",
        &[(29, &[Out(2, 4.0), Throw(2), Set(NORTH_ARM), SLIME_OUT])],
    ),
    (
        "walk_up_slime",
        &[
            // Once the slime moves it slows nobody any more: the head is there.
            (17, &[Set(FLOOR_ARM)]),
            (19, &[Out(1, 101.0), Throw(1), SLIME_OUT]),
        ],
    ),
];

/// A player that a piston pushes, throws or takes along goes on from there as on BDS
/// 1.26.51, until the piston goes back.
#[test]
fn unastar_goes_on_like_bds_after_a_push() {
    let corpus = Corpus::parse(include_str!(
        "../../../tools/movement-diff/corpus-moved.json"
    ))
    .unwrap();
    let bds: Traces =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-movement-moved.json")).unwrap();
    let has_piston = |scenario: &&Scenario| {
        let mut fills = scenario.world.iter();
        fills.any(|fill| fill.block.name.ends_with("piston"))
    };
    let scenes: Vec<&str> = corpus
        .scenarios
        .iter()
        .filter(has_piston)
        .map(|scenario| scenario.name.as_str())
        .collect();
    assert_eq!(scenes.len(), PISTONS.len() + 1, "all but `boat_pushed_in`");
    let mut failures = Vec::new();
    for (name, moves) in PISTONS {
        let scenario = corpus.get(name).unwrap();
        let mut world = scenario.world().unwrap();
        let mut body = scenario.start_body();
        rest(&mut body, &world);
        for (input, theirs) in scenario
            .read_inputs()
            .iter()
            .zip(&bds.scenarios[*name].ticks)
        {
            let now = moves.iter().filter(|(tick, _)| *tick == theirs.tick);
            for what in now.flat_map(|(_, moves)| *moves) {
                let mut out = |axis: usize, to: f32| {
                    let mut by = [0.0; 3];
                    by[axis] = to - body.aabb().min[axis];
                    body.moved_by(by);
                    world.solids.clear();
                };
                match *what {
                    Set(block) => {
                        let (pos, block) = set_block(block).unwrap();
                        world.put(pos, block.state, 0).unwrap();
                    }
                    Along(way) => body.moved_by([0.0, 0.0, way]),
                    Out(axis, to) => out(axis, to),
                    Head(axis, to) => {
                        out(axis, to);
                        let mut min = [0.0, 100.0, if axis == 2 { 2.0 } else { 3.0 }];
                        min[axis] = to - 1.0;
                        let max = min.map(|low| low + 1.0);
                        world.solids.push(Solid {
                            aabb: Aabb { min, max },
                            top_only: false,
                        });
                    }
                    Throw(axis) => {
                        body.velocity = [0.0; 3];
                        body.velocity[axis] = 1.0;
                        body.on_ground &= axis != 1;
                    }
                }
            }
            step(&mut body, &input.controls, &world);
            let ours = TickState::from((theirs.tick, &body));
            if let Some((tick, field)) = first_difference(&[ours], std::slice::from_ref(theirs)) {
                failures.push(format!(
                    "{name}: {field} differs at tick {tick}: {:?}, BDS {:?}",
                    body.feet, theirs.position.0
                ));
                break;
            }
            // The piston goes back after input 50.
            if theirs.tick == 50 {
                break;
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// An actor: its name, its box, and what of it is not compared to the end.
type Thing = (
    &'static str,
    Option<(f32, f32, bool)>,
    &'static [(&'static str, u32)],
);
/// The actors of `corpus-moved.json` a player can stand on, by how wide and high they
/// are, and whether only their top is solid; a minecart is nothing to it. Some scenarios
/// count up to an input: a shulker lifts its lid, and a player pushes a boat it walks on
/// or into, and neither place is recorded.
const SOLIDS: &[Thing] = &[
    (
        "boat",
        Some((1.4, 0.455, false)),
        &[("on", 45), ("into", 32), ("jump_onto", 29)],
    ),
    (
        "chest_boat",
        Some((1.4, 0.455, false)),
        &[("on", 45), ("into", 32), ("jump_onto", 29)],
    ),
    (
        "boat_across",
        Some((1.4, 0.455, false)),
        &[("on", 45), ("into", 32), ("jump_onto", 29)],
    ),
    ("minecart", None, &[]),
    ("happy_ghast", Some((4.0, 4.0, true)), &[]),
    ("shulker", Some((0.9998, 0.98, false)), &[("on", 22)]),
];

/// A player stands on boats, shulkers and happy ghasts and runs into them as on BDS.
#[test]
fn unastar_stands_on_actors_like_bds() {
    let corpus = Corpus::parse(include_str!(
        "../../../tools/movement-diff/corpus-moved.json"
    ))
    .unwrap();
    let bds: Traces =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-movement-moved.json")).unwrap();
    let mut failures = Vec::new();
    let mut played = 0;
    for (thing, solid, known) in SOLIDS {
        for way in ["on", "jump_on", "into", "jump_onto"] {
            let name = format!("{way}_{thing}");
            let Some(scenario) = corpus.get(&name) else {
                continue;
            };
            played += 1;
            let mut world = scenario.world().unwrap();
            // `/summon <thing> <x> <y> <z>`, after the second input.
            let summoned = scenario
                .events
                .iter()
                .find_map(|e| e.command.as_ref()?.strip_prefix("/summon "));
            let at: Vec<f32> = summoned
                .unwrap()
                .split(' ')
                .skip(1)
                .take(3)
                .map(|v| v.parse().unwrap())
                .collect();
            if let Some((width, height, top_only)) = *solid {
                let aabb = Aabb::from_feet([at[0], at[1], at[2]], width, height);
                world.solids.push(Solid { aabb, top_only });
            }
            let until = known.iter().find(|(known, _)| *known == way);
            let until = until.map_or(scenario.read_inputs().len() as u32 - 2, |(_, tick)| *tick);
            let mut body = scenario.start_body();
            rest(&mut body, &world);
            for (input, theirs) in scenario
                .read_inputs()
                .iter()
                .zip(&bds.scenarios[&name].ticks)
            {
                if theirs.tick >= until {
                    break;
                }
                step(&mut body, &input.controls, &world);
                let ours = TickState::from((theirs.tick, &body));
                if let Some((tick, field)) = first_difference(&[ours], std::slice::from_ref(theirs))
                {
                    failures.push(format!(
                        "{name}: {field} differs at tick {tick}: {:?}, BDS {:?}",
                        body.feet, theirs.position.0
                    ));
                    break;
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert_eq!(played, 22);
}

/// Each scenario of `corpus` moves as in BDS's `traces` and is not corrected, but for
/// the `gaps`, which must still differ, and those `corrected` on purpose.
fn assert_moves_like_bds(corpus: &str, traces: &str, gaps: &[(&str, &[&str])], corrected: &[&str]) {
    let corpus = Corpus::parse(corpus).unwrap();
    let bds: Traces = serde_json::from_str(traces).unwrap();
    let covers = |entry: &str, name: &str| {
        name == entry || (entry.ends_with('_') && name.starts_with(entry))
    };
    let entries = || gaps.iter().flat_map(|(_, entries)| *entries);
    let mut failures: Vec<String> = entries()
        .filter(|entry| !corpus.scenarios.iter().any(|s| covers(entry, &s.name)))
        .map(|entry| format!("{entry}: no such scenario"))
        .collect();
    for scenario in &corpus.scenarios {
        let name = &scenario.name;
        let theirs = &bds.scenarios[name];
        let difference = first_difference(&simulate(scenario).unwrap().ticks, &theirs.ticks);
        match (difference, entries().any(|entry| covers(entry, name))) {
            (Some(_), true) => {}
            (Some((tick, field)), false) => {
                failures.push(format!("{name}: {field} differs from BDS at tick {tick}"));
            }
            (None, true) => failures.push(format!("{name}: matches BDS now; remove its gap")),
            (None, false) => {
                let meant = corrected.contains(&name.as_str());
                for teleported in [false, true] {
                    match first_correction(scenario, theirs, teleported) {
                        Some((tick, _)) if !meant => {
                            failures.push(format!("{name}: corrected at tick {tick}"));
                        }
                        None if meant => failures.push(format!("{name}: not corrected")),
                        _ => {}
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The measured scenarios whose player, moving as BDS moved it, the server
/// still corrects, by the rule that is missing.
const MEASURED_CORRECTIONS: &[(&str, &[&str])] = &[
    (
        "BDS moves a player by the analog move vector or the direction keys, the server by the move vector",
        &[
            "key_left_no_analog",
            "key_up_down_no_analog",
            "key_up_left_no_vector",
            "key_up_no_vector",
            "move_diagonal_no_analog_slant",
            "share_keep_analog_0",
            "share_keep_analog_1",
            "share_keep_move_1",
            "share_keep_move_no_analog_0",
            "share_keep_move_no_analog_1",
            "share_start_key_only_analog_0",
            "share_start_key_only_analog_1",
            "share_start_key_only_move_1",
            "share_start_key_only_move_no_analog_0",
            "share_start_key_only_move_no_analog_1",
            "share_start_claimed_analog_0",
            "share_start_claimed_analog_1",
            "share_start_claimed_move_1",
            "share_start_claimed_move_no_analog_0",
            "share_start_claimed_move_no_analog_1",
            "vector_analog_sideways",
            "vector_only_analog",
            "vector_only_analog_claimed",
        ],
    ),
    (
        "slime under water still bounces",
        &[
            "column_launch_deep",
            "column_launch_top",
            "fall_slime_under_water_2",
        ],
    ),
    (
        "a sign or an open fence gate stops a current's pull towards the water under it",
        &[
            "current_drop_gate",
            "current_drop_gate_last",
            "current_drop_sign",
            "current_drop_sign_last",
        ],
    ),
    (
        "a crawling player moves 0.0648 a tick and stands up by a rule of its own (the server follows it in a crawl space, not out of one)",
        &[
            "crawl_jump",
            "crawl_sprint_out",
            "crawl_walk_out",
            "tunnel_swim_keys_let_go",
        ],
    ),
];

/// No player who moves as BDS moved it is corrected in the measured scenarios
/// either, those in [`MEASURED_GAPS`] included, but for the ones listed.
#[test]
fn a_player_moving_as_bds_measured_is_corrected_only_where_listed() {
    let corpus = Corpus::parse(include_str!(
        "../../../tools/movement-diff/corpus-measure.json"
    ))
    .unwrap();
    let bds: Traces = serde_json::from_str(include_str!(
        "../testdata/bds-1.26.51-movement-measure.json"
    ))
    .unwrap();
    let listed: Vec<&str> = MEASURED_CORRECTIONS
        .iter()
        .flat_map(|(_, names)| *names)
        .copied()
        .collect();
    let mut failures = Vec::new();
    for scenario in &corpus.scenarios {
        let name = scenario.name.as_str();
        let corrected = [false, true]
            .iter()
            .find_map(|teleported| first_correction(scenario, &bds.scenarios[name], *teleported));
        match (corrected, listed.contains(&name)) {
            (Some((tick, apart)), false) => {
                failures.push(format!(
                    "{name}: corrected at tick {tick}, {apart} blocks apart"
                ));
            }
            (None, true) => failures.push(format!("{name}: not corrected now; remove it")),
            _ => {}
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A client that moves exactly as BDS's trace of `scenario`, taken as the
/// server takes its inputs (`movement::server`): the first input the server
/// would correct, with how far apart the two are. `teleported` starts the copy
/// as a teleport leaves it, taking no position until a correction.
fn first_correction(
    scenario: &Scenario,
    trace: &ScenarioTrace,
    teleported: bool,
) -> Option<(u32, f32)> {
    let mut world = scenario.world().unwrap();
    let mut situation = Situation {
        elytra: Elytra::Fit,
        effects: MovementEffects {
            jump_boost: scenario.effect_level(Effect::JumpBoost),
            slow_falling: scenario.effect_level(Effect::SlowFalling) > 0,
            speed: scenario.effect_level(Effect::Speed),
            slowness: scenario.effect_level(Effect::Slowness),
            levitation: scenario.effect_level(Effect::Levitation),
            weaving: scenario.effect_level(Effect::Weaving) > 0,
            cold: 0.0,
        },
        ..Situation::default()
    };
    let start = scenario.start.feet;
    let mut motion = Motion::spawned(start);
    motion.placed(start);
    motion.body = scenario.start_body();
    if teleported {
        motion.teleported(start);
        let still = Input {
            feet: start,
            ..Input::default()
        };
        let rested = motion.input(&still, &world, &situation);
        assert_eq!(rested.judgement, Judgement::Judged(Verdict::InSync));
    } else {
        rest(&mut motion.body, &world);
    }
    let mut wear = scenario.elytra_wear();
    for (input, theirs) in scenario.read_inputs().iter().zip(&trace.ticks) {
        scenario.change(&mut world, theirs.tick - 1).unwrap();
        let push = scenario.velocity_after(theirs.tick - 1);
        if let Some(velocity) = push {
            motion.give(Impulse::To(velocity));
        }
        let [x, y, z] = theirs.position.0;
        let claim = [x, y - NETWORK_OFFSET, z];
        situation.gear.enchantments = scenario.enchantments(theirs.tick);
        if wear.ends_glide(motion.body.gliding) {
            motion.end_glide();
        }
        situation.elytra = if scenario.elytra(theirs.tick) && !wear.used_up() {
            Elytra::Fit
        } else if scenario.wears_elytra(theirs.tick) {
            Elytra::WornOut
        } else {
            Elytra::None
        };
        // What the client reports beside its position: the velocity BDS
        // corrected it to where a correction shows it, else the copy's with
        // the two moves' difference; whether it swims, as BDS's poses show it,
        // else as the simulation does; and the simulation's other flags.
        let mut own = motion.body;
        own.enchantments = situation.gear.enchantments;
        own.elytra = situation.elytra == Elytra::Fit;
        own.velocity = push.unwrap_or(own.velocity);
        step(&mut own, &input.controls, &world);
        let velocity = theirs.velocity.map_or_else(
            || [0, 1, 2].map(|axis| own.velocity[axis] + claim[axis] - own.feet[axis]),
            |velocity| velocity.0,
        );
        let swims = trace
            .poses
            .range(..=theirs.tick)
            .next_back()
            .map_or(own.swimming, |(_, pose)| pose.swimming);
        let sent = Input {
            feet: claim,
            velocity,
            controls: input.controls,
            flags: Flags {
                vertical_collision: own.vertical_collision,
                horizontal_collision: own.horizontal_collision,
                sprinting: own.sprinting,
                start_swimming: swims,
                stop_swimming: !swims,
                ..Flags::default()
            },
        };
        let outcome = motion.input(&sent, &world, &situation);
        if matches!(
            outcome.judgement,
            Judgement::Judged(Verdict::Correct | Verdict::Rejected)
        ) {
            let apart = [0, 1, 2].map(|axis| claim[axis] - outcome.feet[axis]);
            let apart = apart.iter().map(|d| d * d).sum::<f32>().sqrt();
            return Some((theirs.tick, apart));
        }
    }
    None
}

/// The simulation leaves a height unconfirmed (so not judged by it alone) only
/// for a swimmer that has come up to the surface: every other movement a trace
/// of the corpus shows is judged.
#[test]
fn only_swimmers_at_the_surface_are_unconfirmed() {
    let corpus = Corpus::parse(include_str!("../../../tools/movement-diff/corpus.json")).unwrap();
    let mut found = Vec::new();
    for scenario in &corpus.scenarios {
        let world = scenario.world().unwrap();
        let mut body = scenario.start_body();
        rest(&mut body, &world);
        let mut unconfirmed = false;
        for (tick, input) in (1u32..).zip(scenario.read_inputs()) {
            if let Some(velocity) = scenario.velocity_after(tick - 1) {
                body.velocity = velocity;
            }
            body.elytra = scenario.elytra(tick);
            let changes = step(&mut body, &input.controls, &world);
            if changes.unconfirmed.is_some() {
                assert!(body.surfaced, "{} input {tick}", scenario.name);
                unconfirmed = true;
            }
        }
        if unconfirmed {
            found.push(scenario.name.as_str());
        }
    }
    assert!(found.contains(&"surface_swim_d2_p70_l20"), "{found:?}");
    assert!(
        found
            .iter()
            .all(|name| name.starts_with("surface_swim_") || *name == "water_sprint_swim"),
        "{found:?}"
    );
}

/// The server never corrects a player who moves as BDS moved it, in any
/// scenario, the known gaps included: what the simulation does not get right
/// must be trusted or stay within what the authority takes.
#[test]
fn a_player_moving_as_bds_did_is_never_corrected() {
    let corpus = Corpus::parse(include_str!("../../../tools/movement-diff/corpus.json")).unwrap();
    let bds = bds_traces();
    let mut failures = Vec::new();
    for scenario in &corpus.scenarios {
        for teleported in [false, true] {
            let trace = &bds.scenarios[&scenario.name];
            if let Some((tick, apart)) = first_correction(scenario, trace, teleported) {
                failures.push(format!(
                    "{} (teleported: {teleported}): corrected at tick {tick}, {apart} blocks apart",
                    scenario.name
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn every_scenario_has_a_bds_trace() {
    let corpus = Corpus::parse(include_str!("../../../tools/movement-diff/corpus.json")).unwrap();
    let bds: Traces =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-movement-diff.json")).unwrap();
    for scenario in &corpus.scenarios {
        let trace = &bds.scenarios[&scenario.name];
        assert_eq!(
            trace.ticks.len() as u32,
            scenario.ticks(),
            "{}",
            scenario.name
        );
    }
    for (name, ..) in KNOWN_GAPS {
        assert!(
            corpus.get(name).is_some(),
            "known gap {name} is not a scenario"
        );
    }
}

/// What a known-answer scenario must read from BDS after each input, worked
/// out here from first principles, not from `unastar_rules::movement`: the
/// wire position (`f32`) and ground contact, and the velocity after it.
/// A known answer after one input: the wire position, ground contact and
/// velocity.
type Known = ([f32; 3], bool, [f32; 3]);

fn known_answer(name: &str, ticks: u32) -> Option<Vec<Known>> {
    const OFFSET: f32 = 1.620_01;
    let (x, mut feet, z) = match name {
        "known_still" => (0.5f32, 100.0f32, 0.5f32),
        "known_free_fall" => (0.5, 119.0, 0.5),
        _ => return None,
    };
    let falls = name == "known_free_fall";
    let mut velocity = 0.0f32;
    let mut out = Vec::new();
    for tick in 1..=ticks {
        // BDS's teleport leaves the body on the ground for the first input:
        // it moves nothing; a standing body is stopped by the floor.
        if falls && tick > 1 {
            feet += velocity;
        }
        velocity = (velocity - 0.08) * 0.98;
        let grounded = !falls || tick == 1;
        out.push(([x, feet + OFFSET, z], grounded, [0.0, velocity, 0.0]));
        if !falls {
            velocity = 0.0;
        }
    }
    Some(out)
}

#[test]
fn bds_reads_the_known_answers_bit_for_bit() {
    let corpus = Corpus::parse(include_str!("../../../tools/movement-diff/corpus.json")).unwrap();
    let bds: Traces =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-movement-diff.json")).unwrap();
    let mut checked = 0;
    for scenario in &corpus.scenarios {
        let Some(expected) = known_answer(&scenario.name, scenario.ticks()) else {
            continue;
        };
        checked += 1;
        let trace = &bds.scenarios[&scenario.name].ticks;
        for (state, (position, on_ground, velocity)) in trace.iter().zip(expected) {
            let bits = |v: [f32; 3]| v.map(f32::to_bits);
            assert_eq!(
                bits(state.position.0),
                bits(position),
                "{} tick {}: position {:?}, known answer {position:?}",
                scenario.name,
                state.tick,
                state.position.0
            );
            assert_eq!(
                state.on_ground,
                Some(on_ground),
                "{} tick {}",
                scenario.name,
                state.tick
            );
            if let Some(read) = state.velocity {
                assert_eq!(
                    bits(read.0),
                    bits(velocity),
                    "{} tick {}: velocity {:?}, known answer {velocity:?}",
                    scenario.name,
                    state.tick,
                    read.0
                );
            }
        }
    }
    assert_eq!(checked, 2, "the corpus has both known-answer scenarios");
}

/// The other BDS runs of the corpus (`movement-diff check`): a second
/// session, other reported offsets and flags from the keys alone must give
/// the committed traces bit for bit, but in the scenarios each lists with
/// its reason.
#[test]
fn other_bds_runs_give_the_committed_traces() {
    let bds: Traces =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-movement-diff.json")).unwrap();
    let checks: HarnessRuns = serde_json::from_str(include_str!(
        "../testdata/bds-1.26.51-movement-diff-checks.json"
    ))
    .unwrap();
    for kind in [
        HarnessCheck::Repeat,
        HarnessCheck::Offset,
        HarnessCheck::Flags,
    ] {
        assert!(
            checks.runs.iter().any(|run| run.check == kind),
            "no {kind:?} run is recorded"
        );
    }
    let mut failures = Vec::new();
    for run in &checks.runs {
        assert!(
            run.digests.len() >= 225,
            "{} did not play the whole corpus",
            run.run
        );
        for (name, digest) in &run.digests {
            let trace = bds
                .scenarios
                .get(name)
                .unwrap_or_else(|| panic!("{name} of {} is not in the committed run", run.run));
            let committed = trace.velocities();
            let velocities_agree = run.velocities.get(name).is_some_and(|theirs| {
                theirs.iter().all(|(tick, v)| {
                    committed
                        .get(tick)
                        .is_none_or(|ours| ours.0.map(f32::to_bits) == v.0.map(f32::to_bits))
                })
            });
            let same = *digest == trace.digest() && velocities_agree;
            let listed = run.differs.contains_key(name);
            if same == listed {
                failures.push(format!(
                    "{} ({:?}): {name} {}",
                    run.run,
                    run.check,
                    if same {
                        "matches now; drop it from `differs`"
                    } else {
                        "differs"
                    }
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
