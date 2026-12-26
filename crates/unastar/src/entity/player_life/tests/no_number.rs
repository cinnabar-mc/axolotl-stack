//! Inputs with a number that is none. BDS 1.26.51 throws one away whole that has a NaN or
//! infinite number anywhere but in the rotation of a vehicle (two sessions, `corpus-nan.json`
//! of `tools/movement-diff` and `technical/odd_numbers.json`): the player hangs where it is
//! and goes on with its old speed with the next good one. Not measured is infinity in the
//! direction it uses, the sticks and the camera.

use jolyne::valentine::PlayerBlockActionData;
use jolyne::valentine::types::{BlockPos, EnumsPlayerActionType, PlayerInputTick, Vec2};

use super::*;
use crate::entity::components::{BreakingState, PlayerInput, PlayerState, Rotation};
use crate::entity::player_life::authority::PlayerMotion;
use crate::entity::player_life::environment::PlayerFall;
use unastar_rules::movement::Controls;

/// A number of an input, and how to put another there.
type Number = (&'static str, fn(&mut PlayerAuthInputPacket, f32));

/// The numbers of an input that all have to be numbers.
const NEEDED: [Number; 20] = [
    ("the pitch", |input, to| input.player_rotation.x = to),
    ("the yaw", |input, to| input.player_rotation.y = to),
    ("the head's yaw", |input, to| {
        input.player_head_rotation = to
    }),
    ("x", |input, to| input.position.x = to),
    ("y", |input, to| input.position.y = to),
    ("z", |input, to| input.position.z = to),
    ("the speed on x", |input, to| input.pos_delta.x = to),
    ("the speed on y", |input, to| input.pos_delta.y = to),
    ("the speed on z", |input, to| input.pos_delta.z = to),
    ("the strafe key", |input, to| input.move_vector.x = to),
    ("the forward key", |input, to| input.move_vector.y = to),
    ("the pitch it uses at", |input, to| {
        input.interact_rotation.x = to
    }),
    ("the yaw it uses at", |input, to| {
        input.interact_rotation.y = to
    }),
    ("the stick to the side", |input, to| {
        input.analog_move_vector.x = to
    }),
    ("the stick ahead", |input, to| {
        input.analog_move_vector.y = to
    }),
    ("the raw stick to the side", |input, to| {
        input.raw_move_vector.x = to
    }),
    ("the raw stick ahead", |input, to| {
        input.raw_move_vector.y = to
    }),
    ("the camera's x", |input, to| {
        input.camera_orientation.x = to
    }),
    ("the camera's y", |input, to| {
        input.camera_orientation.y = to
    }),
    ("the camera's z", |input, to| {
        input.camera_orientation.z = to
    }),
];

/// Those that may be anything.
const FREE: [Number; 2] = [
    ("the vehicle's pitch", |input, to| {
        input.vehicle_rotation = Some(Vec2 { x: to, y: 0.0 });
    }),
    ("the vehicle's yaw", |input, to| {
        input.vehicle_rotation = Some(Vec2 { x: 0.0, y: to });
    }),
];

const NONE: [f32; 3] = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];

impl Harness {
    /// The next input of a client that saw everything, looking to `yaw`.
    fn next_input(&mut self, yaw: f32) -> PlayerAuthInputPacket {
        let player = self.player;
        let mut body = self.world().get::<PlayerMotion>(player).unwrap().body;
        let controls = Controls {
            yaw,
            ..Controls::default()
        };
        self.predict(&mut body, &controls, 0)
    }

    /// Everything an input of the player can change.
    fn told(&mut self) -> String {
        let player = self.player;
        let of = self.world().entity(player);
        format!(
            "{:?}",
            (
                (of.get::<Position>(), of.get::<Rotation>()),
                (of.get::<PlayerState>(), of.get::<PlayerInput>()),
                (of.get::<PlayerMotion>(), of.get::<PlayerFall>()),
                of.get::<BreakingState>(),
            )
        )
    }
}

/// An input with such a number advances nothing: a falling player hangs in the air, its
/// break neither goes on nor ends, and nobody answers. The next good one goes on from
/// there.
#[test]
fn an_input_with_a_number_that_is_none_advances_nothing() {
    let mut h = harness(Difficulty::Peaceful);
    let block = HOME.floor().as_ivec3() + IVec3::new(1, 4, 0);
    let hit = |kind| PlayerBlockActionData {
        player_action_type: kind,
        position: BlockPos {
            x: block.x,
            y: block.y,
            z: block.z,
        },
        facing: 1,
    };
    h.set_block(block, *blocks::STONE);
    h.put(HOME + DVec3::Y * 6.0);
    let mut start = h.next_input(0.0);
    start.player_block_actions = Some(vec![hit(EnumsPlayerActionType::StartDestroyBlock)]);
    h.route(start);
    h.tick();
    let mut fell = 0.0;
    for _ in 0..4 {
        let from = h.feet().y;
        h.idle();
        fell = from - h.feet().y;
    }
    let player = h.player;
    let broken = h.world().get::<BreakingState>(player).unwrap().ticks;
    assert!(broken > 1, "the break goes on with good inputs");
    h.drain();
    let before = h.told();
    for (number, put) in NEEDED {
        for none in NONE {
            let mut input = h.next_input(90.0);
            input.client_tick = PlayerInputTick { inputtick: 77 };
            input.player_block_actions = Some(vec![hit(EnumsPlayerActionType::AbortDestroyBlock)]);
            put(&mut input, none);
            h.route(input);
            h.tick();
            assert_eq!(h.told(), before, "{number} is {none}");
        }
    }
    assert!(corrections(h.drain()).is_empty());
    let from = h.feet().y;
    h.idle();
    assert!(from - h.feet().y > fell, "it falls on, and faster");
    let state = h.world().get::<BreakingState>(player).unwrap();
    assert_eq!(state.ticks, broken + 1);
}

/// Nor does it use up the time a player has for its inputs, or count as a false place:
/// however many come, the next good one is played.
#[test]
fn inputs_with_a_number_that_is_none_cost_no_time() {
    let mut h = harness(Difficulty::Peaceful);
    h.put(HOME + DVec3::Y * 6.0);
    h.idle();
    for _ in 0..500 {
        let mut input = h.next_input(0.0);
        input.player_rotation.x = f32::NAN;
        h.route(input);
    }
    h.tick();
    let from = h.feet().y;
    h.idle();
    assert!(h.feet().y < from, "the good input after them is played");
}

/// The rotation of a vehicle nobody rides costs no input: the player turns with it.
#[test]
fn a_vehicles_rotation_drops_no_input() {
    let mut h = harness(Difficulty::Peaceful);
    let player = h.player;
    let mut yaw = 0.0;
    for (number, put) in FREE {
        for none in NONE {
            yaw += 5.0;
            let mut input = h.next_input(yaw);
            put(&mut input, none);
            h.route(input);
            h.tick();
            let looks = h.world().get::<Rotation>(player).unwrap().yaw;
            assert_eq!(looks, yaw, "{number} is {none}");
        }
    }
    assert!(corrections(h.drain()).is_empty());
}
