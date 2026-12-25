//! What BDS 1.26.51 made of positions that are not its own copy's, against the server's
//! copy (`unastar_rules::movement::server`), input by input: the 34 probes of a client that
//! reports places off its own simulation, and the captures of one that walks, jumps, swims,
//! falls and is hit, whose own simulation was a little wrong at the time.

use bds_sweep::capture::{Direction, Record};
use bds_sweep::scenario::BlockSpec;
use jolyne::valentine::{EnumsPlayerAuthInputPacketPayloadInputData as Flag, McpePacketData};
use serde_json::Value;
use unastar_rules::movement::impulse::Impulse;
use unastar_rules::movement::server::{Flags, Input, Motion, Situation};
use unastar_rules::movement::{Aabb, Block, Controls, NETWORK_OFFSET, Terrain};

/// Blocks from one corner to another, both inclusive, each so high from its bottom.
struct Fill([i32; 3], [i32; 3], &'static str, f32);

const GROUND: Fill = Fill([-200, -64, -200], [200, -61, 200], "stone", 1.0);

/// Boxes of blocks, the later over the earlier.
struct Scene(Vec<([i32; 3], [i32; 3], Block, f32)>);

impl Scene {
    fn new(fills: impl IntoIterator<Item = Fill>) -> Self {
        let resolved = |Fill(low, high, name, height)| {
            let spec = BlockSpec {
                name: format!("minecraft:{name}"),
                states: std::collections::BTreeMap::new(),
            };
            let block = unastar_data::motion::block(spec.resolve().unwrap().state);
            (low, high, block, height)
        };
        Self(fills.into_iter().map(resolved).collect())
    }

    fn at(&self, pos: [i32; 3]) -> Option<(Block, f32)> {
        let within = |low: &[i32; 3], high: &[i32; 3]| {
            (0..3).all(|axis| (low[axis]..=high[axis]).contains(&pos[axis]))
        };
        let mut fills = self.0.iter().rev();
        let found = fills.find(|(low, high, ..)| within(low, high))?;
        Some((found.2, found.3))
    }
}

impl Terrain for Scene {
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        let (min, max) = area.block_range();
        for x in min[0]..=max[0] {
            for y in min[1]..=max[1] {
                for z in min[2]..=max[2] {
                    let height = self.at([x, y, z]).map_or(0.0, |(_, height)| height);
                    if height > 0.0 {
                        let [x, y, z] = [x, y, z].map(|v| v as f32);
                        out.push(Aabb {
                            min: [x, y, z],
                            max: [x + 1.0, y + height, z + 1.0],
                        });
                    }
                }
            }
        }
    }

    fn loaded(&self, _: &Aabb) -> bool {
        true
    }

    fn block(&self, pos: [i32; 3]) -> Block {
        self.at(pos).map_or(Block::AIR, |(block, _)| block)
    }
}

fn number(value: &Value) -> f32 {
    value.as_f64().unwrap() as f32
}

/// The feet of a row that has its input first and the wire position after it.
fn feet(row: &Value) -> [f32; 3] {
    [
        number(&row[1]),
        number(&row[2]) - NETWORK_OFFSET,
        number(&row[3]),
    ]
}

fn at(rows: &Value, tick: u64) -> Option<&Value> {
    let mut rows = rows.as_array().into_iter().flatten();
    rows.find(|row| row[0].as_u64() == Some(tick))
}

/// A correction: its input, the feet, the velocity and the ground contact it carries.
type Correction = (u64, [f32; 3], [f32; 3], bool);

/// How a phase went: the inputs after which the copy is elsewhere than BDS's, with both
/// places, and the corrections.
#[derive(Default)]
struct Replayed {
    apart: Vec<(u64, [f32; 3], [f32; 3])>,
    corrected: Vec<Correction>,
}

impl Replayed {
    /// What is not as in BDS's `phase`.
    fn unlike(&self, name: &str, phase: &Value) -> Option<String> {
        if let Some((tick, ours, bds)) = self.apart.first() {
            return Some(format!("{name}: at {ours:?} after {tick}, BDS at {bds:?}"));
        }
        let theirs = phase["corrections"].as_array().into_iter().flatten();
        let theirs: Vec<Correction> = theirs
            .map(|row| {
                let velocity = [4, 5, 6].map(|at| number(&row[at]));
                let on_ground = row[7].as_bool().unwrap();
                (row[0].as_u64().unwrap(), feet(row), velocity, on_ground)
            })
            .collect();
        let near = |ours: [f32; 3], bds: [f32; 3]| {
            (0..3).all(|axis| (ours[axis] - bds[axis]).abs() < 2.0e-4)
        };
        let same = |(ours, bds): (&Correction, &Correction)| {
            ours.0 == bds.0 && near(ours.1, bds.1) && near(ours.2, bds.2)
        };
        let all = self.corrected.len() == theirs.len();
        let same = all && self.corrected.iter().zip(&theirs).all(same);
        (!same).then(|| format!("{name}: corrected {:?}, BDS {theirs:?}", self.corrected))
    }
}

fn probe(name: &str, phase: &Value, scene: &Scene) -> Replayed {
    let relays = &phase["relays"];
    let mut motion = Motion::spawned(feet(&relays[0]));
    motion.placed(feet(&relays[0]));
    let mut replayed = Replayed::default();
    for input in phase["inputs"].as_array().unwrap() {
        let tick = input[0].as_u64().unwrap();
        let [pitch, yaw, strafe, forward] = [4, 5, 6, 7].map(|at| number(&input[at]));
        let flags = input[8].as_array().unwrap();
        let says = Input {
            feet: feet(input),
            controls: Controls {
                pitch,
                yaw,
                strafe,
                forward,
                ..Controls::default()
            },
            flags: Flags {
                vertical_collision: flags.iter().any(|flag| flag == "Verticalcollision"),
                ..Flags::default()
            },
            ..Input::default()
        };
        let outcome = motion.input(&says, scene, &Situation::default());
        if let Some(velocity) = outcome.correction {
            let correction = (tick, outcome.feet, velocity, outcome.on_ground);
            replayed.corrected.push(correction);
        }
        if let Some(bds) = at(relays, tick).filter(|bds| *bds != &relays[0]) {
            let (ours, bds) = (motion.body.feet, feet(bds));
            if (0..3).any(|axis| (ours[axis] - bds[axis]).abs() > 1.0e-4) {
                replayed.apart.push((tick, ours, bds));
            }
        }
        if let Some(to) = at(&phase["teleports"], tick) {
            motion.teleported(feet(to));
        }
        // BDS sent no teleport for these.
        if [("respawn_ignored", 963), ("respawn", 1203)].contains(&(name, tick)) {
            motion.respawned(feet(at(relays, tick + 1).unwrap()));
        }
    }
    replayed
}

/// Whatever a client says of its place, the server's copy is where BDS's was after every
/// input, and is corrected at the same ones with the same state: teleports followed, late
/// and ignored, places off by 0.05 to 3 blocks on one axis or more, too fast, through a
/// wall, onto a step, hovering, claiming the ground.
#[test]
fn the_copy_follows_and_corrects_a_client_like_bds() {
    let bds: Value = serde_json::from_str(include_str!(
        "../../unastar/src/entity/player_life/testdata/bds-1.26.51-authority.json"
    ))
    .unwrap();
    let scene = Scene::new([
        GROUND,
        Fill([12, -60, -3], [12, -57, 3], "stone", 1.0),
        Fill([20, -60, -3], [20, -60, 3], "stone", 1.0),
    ]);
    let phases = bds["phases"].as_object().unwrap();
    assert_eq!(phases.len(), 34);
    let unlike = |(name, phase): (&String, &Value)| probe(name, phase, &scene).unlike(name, phase);
    let failures: Vec<String> = phases.iter().filter_map(unlike).collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// An input as the client sent it.
fn sent(hex: &Value) -> (u64, Input) {
    let record = Record {
        seq: 0,
        t_ms: 0,
        dir: Direction::C2s,
        name: "PlayerAuthInput".to_owned(),
        hex: hex.as_str().unwrap().to_owned(),
    };
    let McpePacketData::PlayerAuthInputPacket(packet) = record.decode().unwrap() else {
        panic!("not an input");
    };
    let has = |flag| packet.input_data.contains(&flag);
    let (at, moves) = (&packet.position, &packet.pos_delta);
    let input = Input {
        feet: [at.x, at.y - NETWORK_OFFSET, at.z],
        velocity: [moves.x, moves.y, moves.z],
        controls: Controls {
            forward: packet.analog_move_vector.y,
            strafe: packet.analog_move_vector.x,
            yaw: packet.player_rotation.y,
            pitch: packet.player_rotation.x,
            jump: has(Flag::Jumping),
            sneak: has(Flag::Sneaking),
            sprint: has(Flag::Sprinting),
        },
        flags: Flags {
            vertical_collision: has(Flag::Verticalcollision),
            horizontal_collision: has(Flag::Horizontalcollision),
            sprinting: has(Flag::Sprinting),
            start_jumping: has(Flag::Startjumping),
            start_swimming: has(Flag::Startswimming),
            stop_swimming: has(Flag::Stopswimming),
            ..Flags::default()
        },
    };
    (packet.client_tick.inputtick, input)
}

/// The inputs the two hits of the capture `push` came before.
const HITS: [u64; 2] = [1291, 1331];

fn capture(name: &str, phase: &Value, scene: &Scene) -> (Replayed, Vec<(u64, bool)>) {
    let inputs: Vec<(u64, Input)> = phase["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(sent)
        .collect();
    let first = inputs[0].1;
    let mut motion = Motion::spawned(first.feet);
    motion.placed(first.feet);
    if name == "swim" {
        // It sinks already, as fast before this input as after it.
        motion.body.feet[1] -= first.velocity[1];
        motion.body.velocity[1] = first.velocity[1];
        motion.body.on_ground = false;
    }
    let (mut replayed, mut moving) = (Replayed::default(), Vec::new());
    for (tick, says) in inputs {
        if name == "push" && HITS.contains(&tick) {
            motion.give(Impulse::To([-0.4, 0.4, 0.0]));
        }
        let moved = motion.body.moved;
        let outcome = motion.input(&says, scene, &Situation::default());
        if motion.body.moved != moved {
            moving.push((tick, motion.body.moved));
        }
        if let Some(velocity) = outcome.correction {
            let correction = (tick, outcome.feet, velocity, outcome.on_ground);
            replayed.corrected.push(correction);
            // The client went to where BDS put it: so the copy does, or the rounding would
            // add up from one correction to the next.
            if let Some(bds) = at(&phase["corrections"], tick) {
                motion.body.feet = feet(bds);
                motion.body.velocity = [4, 5, 6].map(|at| number(&bds[at]));
            }
        }
        if let Some(to) = at(&phase["teleports"], tick) {
            motion.teleported(feet(to));
        }
    }
    (replayed, moving)
}

/// So is a client that means to be honest: whose bounce off slime or a bed is a little
/// off, that shows a hit an input late, or lets go of its keys in the water an input later
/// than BDS. None of these phases was used to find the rules.
#[test]
fn an_honest_client_is_corrected_where_bds_did() {
    let bds: Value = serde_json::from_str(include_str!(
        "../../unastar/src/entity/player_life/testdata/bds-1.26.51-movement.json"
    ))
    .unwrap();
    let pool = || vec![Fill([14, -63, -6], [26, -56, 6], "water", 0.0)];
    let on = |x: i32, y: i32, name, height| vec![Fill([x, y, 0], [x, y, 0], name, height)];
    let cases = [
        ("walk", vec![]),
        ("sprint", vec![]),
        ("jump", vec![]),
        ("sprint_jump", vec![]),
        ("sneak", vec![]),
        ("swim", pool()),
        ("fall_3", vec![]),
        ("fall_5", vec![]),
        ("fall_10", vec![]),
        ("fall_12_5", vec![]),
        (
            "water_10",
            vec![Fill([44, -62, 0], [44, -61, 0], "water", 0.0)],
        ),
        ("hay_10", on(48, -61, "hay_block", 1.0)),
        ("slime_10", on(52, -61, "slime", 1.0)),
        ("bed_10", on(56, -60, "bed", 0.5625)),
        ("slime_sneak_10", on(64, -61, "slime", 1.0)),
        ("sprint_exhaustion", vec![]),
        ("jumps_exhaustion", vec![]),
        ("sprint_jumps_exhaustion", vec![]),
        ("swim_exhaustion", pool()),
        ("push", vec![]),
    ];
    let mut failures = Vec::new();
    for (name, fills) in cases {
        let scene = Scene::new(std::iter::once(GROUND).chain(fills));
        let phase = &bds["phases"][name];
        let (replayed, moving) = capture(name, phase, &scene);
        failures.extend(replayed.unlike(name, phase));
        // As BDS told of it.
        let told: &[(u64, bool)] = match name {
            "push" => &[(1291, true), (1304, false), (1331, true), (1344, false)],
            "swim" => &[(814, true), (861, false)],
            _ => continue,
        };
        assert_eq!(moving, told, "{name}");
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
