//! What BDS 1.26.51 made of positions that are not its own copy's
//! (`crates/unastar/src/entity/player_life/testdata/bds-1.26.51-authority.json`, 34 phases
//! of a sweep client that reports places off its own simulation), against the server's copy
//! (`unastar_rules::movement::server`), input by input.

use bds_sweep::scenario::BlockSpec;
use serde_json::Value;
use unastar_rules::movement::server::{Flags, Input, Motion, Situation};
use unastar_rules::movement::{Aabb, Block, Controls, NETWORK_OFFSET, Terrain};

/// The probe's world: a stone floor with its top at -60, a wall at x 12 and a step at x 20,
/// both 7 blocks wide.
struct Probe(Block);

const WALL: Aabb = Aabb {
    min: [12.0, -60.0, -3.0],
    max: [13.0, -56.0, 4.0],
};
const STEP: Aabb = Aabb {
    min: [20.0, -60.0, -3.0],
    max: [21.0, -59.0, 4.0],
};

impl Probe {
    fn new() -> Self {
        let stone = BlockSpec {
            name: "minecraft:stone".to_owned(),
            states: std::collections::BTreeMap::new(),
        };
        Self(unastar_data::motion::block(stone.resolve().unwrap().state))
    }
}

impl Terrain for Probe {
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        let (min, max) = area.block_range();
        for x in min[0]..=max[0] {
            for y in min[1]..=max[1] {
                for z in min[2]..=max[2] {
                    if self.block([x, y, z]) == self.0 {
                        let min = [x as f32, y as f32, z as f32];
                        out.push(Aabb {
                            min,
                            max: min.map(|low| low + 1.0),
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
        let middle = pos.map(|v| v as f32 + 0.5);
        let within = |of: &Aabb| {
            (0..3).all(|axis| of.min[axis] < middle[axis] && middle[axis] < of.max[axis])
        };
        if pos[1] < -60 || within(&WALL) || within(&STEP) {
            self.0
        } else {
            Block::AIR
        }
    }
}

fn numbers<const N: usize>(row: &Value, from: usize) -> [f32; N] {
    std::array::from_fn(|at| row[from + at].as_f64().unwrap() as f32)
}

fn feet(row: &Value) -> [f32; 3] {
    let [x, y, z] = numbers(row, 1);
    [x, y - NETWORK_OFFSET, z]
}

fn at(rows: &Value, tick: u64) -> Option<&Value> {
    let mut rows = rows.as_array().unwrap().iter();
    rows.find(|row| row[0].as_u64() == Some(tick))
}

/// A correction: its input, the feet, the velocity and the ground contact it carries.
type Correction = (u64, [f32; 3], [f32; 3], bool);

/// How a phase went: the inputs after which the copy is elsewhere than BDS's, with both
/// places, and those it is corrected at.
#[derive(Default)]
struct Replayed {
    apart: Vec<(u64, [f32; 3], [f32; 3])>,
    corrected: Vec<Correction>,
}

fn replay(name: &str, phase: &Value) -> Replayed {
    let probe = Probe::new();
    let relays = &phase["relays"];
    let mut motion = Motion::spawned(feet(&relays[0]));
    motion.placed(feet(&relays[0]));
    let mut replayed = Replayed::default();
    for input in phase["inputs"].as_array().unwrap() {
        let tick = input[0].as_u64().unwrap();
        let [pitch, yaw, strafe, forward] = numbers(input, 4);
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
        let outcome = motion.input(&says, &probe, &Situation::default());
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
/// input, and is corrected at the same ones with the same state: teleports followed, late and ignored, places
/// off by 0.05 to 3 blocks on one axis or more, too fast, through a wall, onto a step,
/// hovering, claiming the ground.
#[test]
fn the_copy_follows_and_corrects_a_client_like_bds() {
    let bds: Value = serde_json::from_str(include_str!(
        "../../unastar/src/entity/player_life/testdata/bds-1.26.51-authority.json"
    ))
    .unwrap();
    let phases = bds["phases"].as_object().unwrap();
    assert_eq!(phases.len(), 34);
    let mut failures = Vec::new();
    for (name, phase) in phases {
        let ours = replay(name, phase);
        if let Some((tick, ours, bds)) = ours.apart.first() {
            failures.push(format!("{name}: at {ours:?} after {tick}, BDS at {bds:?}"));
        }
        let theirs: Vec<Correction> = phase["corrections"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let velocity = [4, 5, 6].map(|at| row[at].as_f64().unwrap() as f32);
                let on_ground = row[7].as_bool().unwrap();
                (row[0].as_u64().unwrap(), feet(row), velocity, on_ground)
            })
            .collect();
        let near = |ours: [f32; 3], bds: [f32; 3]| {
            (0..3).all(|axis| (ours[axis] - bds[axis]).abs() < 2.0e-4)
        };
        let same = |(ours, bds): (&Correction, &Correction)| {
            (ours.0, ours.3) == (bds.0, bds.3) && near(ours.1, bds.1) && near(ours.2, bds.2)
        };
        let all = ours.corrected.len() == theirs.len();
        if !(all && ours.corrected.iter().zip(&theirs).all(same)) {
            failures.push(format!(
                "{name}: corrected {:?}, BDS {theirs:?}",
                ours.corrected
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
