//! How BDS 1.26.51 moves a boat a player rows: one [`Course::row`] for every
//! input of its driver, from the movement keys alone.
//!
//! Measured (`unastar-data/data/measured/technical/boats.json`; the formula
//! was found with `tools/bds-sweep/boat_model.py`): the paddle flags and the
//! yaw a client reports do nothing.

/// Inputs from one stroke of the paddles to the next.
pub const STROKE: u8 = 10;
/// Below this speed a boat turns harder and gains less from a side key.
const SLOW: f64 = 0.1;
const SLOW_TURN: f64 = 1.6;

/// The movement keys held, each -1, 0 or 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Keys {
    pub ahead: i8,
    /// To the right.
    pub right: i8,
}

impl Keys {
    pub const NONE: Self = Self { ahead: 0, right: 0 };

    /// The keys of a move vector (x to the left, z ahead).
    pub fn of_vector(left: f32, ahead: f32) -> Self {
        let sign = |value: f32| i8::from(value > 0.0) - i8::from(value < 0.0);
        Self {
            ahead: sign(ahead),
            right: -sign(left),
        }
    }
}

/// What keys give a boat in an input: blocks along its bow, degrees of turn,
/// and how much more of each in a stroke.
struct Pull {
    push: f64,
    turn: f64,
    stroke_push: f64,
    stroke_turn: f64,
}

impl Pull {
    fn of(keys: Keys) -> Self {
        let (push, turn, stroke_push, stroke_turn) = match (keys.ahead, keys.right != 0) {
            (0, false) => (0.0, 0.0, 0.0, 0.0),
            (0, true) => (0.039_875, 1.196_25, 0.001_375, 0.041_25),
            (1.., false) => (0.079_75, 0.0, 0.002_75, 0.0),
            (1.., true) => (0.062_562_5, 1.0717, 0.002_75, 0.0),
            (..=-1, false) => (0.009_625, 0.0, 0.002_75, 0.0),
            (..=-1, true) => (0.005_25, 0.131_25, 0.002_75, 0.0),
        };
        Self {
            push,
            turn,
            stroke_push,
            stroke_turn,
        }
    }
}

/// How a boat moves across, and how it turns. Its bow points along +x at yaw
/// 0 and along +z at 90 degrees.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Course {
    /// Blocks an input, along x and z.
    pub velocity: [f64; 2],
    /// Degrees.
    pub yaw: f64,
    /// Degrees an input.
    pub turning: f64,
}

impl Course {
    /// One input with `keys` held on a surface that leaves `drag` of a speed
    /// each time, twice an input; every [`STROKE`]th input since the keys were
    /// pressed, the first one too, is a `stroke`. The boat then goes by its
    /// [`velocity`](Self::velocity).
    pub fn row(&mut self, drag: f64, keys: Keys, stroke: bool) {
        let pull = Pull::of(keys);
        let (mut push, mut turn) = (pull.push, pull.turn);
        if stroke {
            push += pull.stroke_push;
            turn += pull.stroke_turn;
        }
        let [x, z] = self.velocity.map(|speed| speed * drag);
        if keys.right != 0 && libm::hypot(x, z) < SLOW {
            push *= drag;
            turn *= SLOW_TURN;
        }
        self.turning = (self.turning * drag + turn * f64::from(keys.right.signum())) * drag;
        self.yaw += self.turning;
        if keys.ahead < 0 {
            push = -push;
        }
        let bow = self.yaw.to_radians();
        self.velocity = [
            (x + push * libm::cos(bow)) * drag,
            (z + push * libm::sin(bow)) * drag,
        ];
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    /// The keys and the drag of a trial's surface.
    fn trial(name: &str) -> Option<(f64, Keys)> {
        let (surface, keys) = name.split_once(", ")?;
        let drag = match surface {
            "water" | "lake" => 0.9,
            "land" | "stone" => 0.6,
            "ice" | "packed_ice" | "packed_lake" => 0.98,
            "blue_ice" => 0.989,
            _ => return None,
        };
        let (ahead, right) = match keys {
            "forward and both paddles" | "forward, no paddle" | "forward, the client turns" => {
                (1, 0)
            }
            "back" => (-1, 0),
            "key left" => (0, -1),
            "key forward and left" => (1, -1),
            "key back and right" => (-1, 1),
            _ => return None,
        };
        Some((drag, Keys { ahead, right }))
    }

    /// Every rowed trial, input by input: places, speeds and yaws. BDS moves
    /// a boat on ice that is faster than a block an input 0.06 to 0.09 less
    /// far now and then; no rule was found for that.
    #[test]
    fn a_boat_is_rowed_as_on_bds() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../unastar-data/data/measured/technical/boats.json"
        ))
        .unwrap();
        let mut trials = 0;
        for (name, case) in fixture["cases"].as_object().unwrap() {
            let Some((drag, keys)) = trial(name) else {
                continue;
            };
            // Rows both sessions share, and those only the first has.
            let mut rows: Vec<(u64, [f64; 5])> = case["rows"]
                .as_array()
                .unwrap()
                .iter()
                .chain(case["only"][0].as_array().unwrap())
                .map(|row| {
                    let value = std::array::from_fn(|i| row[2][i].as_f64().unwrap());
                    (row[0].as_u64().unwrap(), value)
                })
                .collect();
            rows.sort_by_key(|(input, _)| *input);
            let mut course = Course::default();
            let mut at = [0.0; 2];
            let mut start = None;
            let mut input = 0;
            let slips = name.contains("ice, ");
            let mut slipped = 0;
            for (row, [x, z, vx, vz, yaw]) in &rows {
                while input < *row {
                    course.row(drag, keys, input % u64::from(STROKE) == 0);
                    at = [at[0] + course.velocity[0], at[1] + course.velocity[1]];
                    input += 1;
                }
                let [sx, sz] = *start.get_or_insert([x - at[0], z - at[1]]);
                let off = libm::hypot(sx + at[0] - x, sz + at[1] - z);
                let bound = if slips { 0.16 } else { 0.01 };
                assert!(off < bound, "{name}, input {input}: {off} apart");
                let slower = libm::hypot(course.velocity[0] - vx, course.velocity[1] - vz);
                if slower > 1.0e-4 {
                    slipped += 1;
                    let fast = libm::hypot(course.velocity[0], course.velocity[1]) > 1.0;
                    assert!(slips && fast && slower < 0.1, "{name}, {input}: {slower}");
                }
                let turned = (course.yaw - yaw + 180.0).rem_euclid(360.0) - 180.0;
                assert!(turned.abs() < 0.02, "{name}, input {input}: {turned}");
            }
            assert!(input > 20, "{name}");
            assert!(slipped <= 2, "{name}: {slipped}");
            trials += 1;
        }
        assert_eq!(trials, 17);
    }

    #[test]
    fn keys_are_the_signs_of_the_move_vector() {
        let keys = Keys::of_vector(0.7, -0.7);
        assert_eq!((keys.ahead, keys.right), (-1, -1));
        assert_eq!(Keys::of_vector(0.0, -0.0), Keys::NONE);
    }
}
