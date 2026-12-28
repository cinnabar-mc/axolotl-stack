//! `/speed` (ours, not BDS's) as a player goes by it: its copy follows, no client is
//! corrected, and the client is told what makes it as fast.

use jolyne::valentine::PlayerActionPacket;
use jolyne::valentine::types::{EnumsPlayerActionType, Vec2};

use super::authority::copy_feet;
use super::*;
use crate::command::Operator;
use crate::entity::components::PlayerState;
use EnumsPlayerAuthInputPacketPayloadInputData as Flag;

/// Steve, an operator in `mode`, after `line`.
fn faster(mode: GameMode, line: &str) -> Harness {
    let mut h = harness(Difficulty::Easy);
    h.set_mode(mode);
    let player = h.player;
    h.world().entity_mut(player).insert(Operator);
    let start = h.feet();
    h.put(start);
    command(&mut h, line);
    h.tick();
    h.drain();
    h
}

fn command(h: &mut Harness, line: &str) {
    let player = h.player;
    let output = crate::command::run_as_player(h.world(), player, line).unwrap();
    assert!(output.is_success(), "{line}: {output:?}");
}

/// One input at `feet` with the forward key held, looking along +z.
fn forward(h: &mut Harness, feet: DVec3, flags: Vec<Flag>) -> Vec<McpePacketData> {
    let position = reported(feet);
    let keys = Vec2 { x: 0.0, y: 1.0 };
    h.route(PlayerAuthInputPacket {
        position: Vec3 {
            x: position.x as f32,
            y: position.y as f32,
            z: position.z as f32,
        },
        move_vector: keys.clone(),
        raw_move_vector: keys,
        input_data: flags,
        ..Default::default()
    });
    h.tick();
    h.drain()
}

/// The velocities the player's own client was given.
fn motions(packets: &[McpePacketData]) -> Vec<[f32; 3]> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::SetActorMotionPacket(p)
                if p.target_runtime_id.actor_runtime_id == SESSION =>
            {
                assert_eq!(p.tick.inputtick, 0);
                Some([p.motion.x, p.motion.y, p.motion.z])
            }
            _ => None,
        })
        .collect()
}

/// Every input of a flight gets its velocity, and the copy goes the way, also where an
/// input takes it farther than the 64 blocks anybody else may fly.
#[test]
fn a_fast_flight_is_followed() {
    for multiplier in [10.0, 200.0, 1000.0] {
        let step = 0.5445 * multiplier;
        let steers = |sent: &[McpePacketData]| {
            let [[x, y, z]] = motions(sent)[..] else {
                panic!("x{multiplier}: one velocity for an input")
            };
            assert_eq!([x, y], [0.0; 2], "x{multiplier}");
            assert!(
                (f64::from(z) / step - 1.0).abs() < 1.0e-6,
                "x{multiplier}: {z}"
            );
        };
        let mut h = faster(GameMode::Creative, &format!("/speed {multiplier}"));
        let mut feet = h.feet() + DVec3::Y;
        let taking_off = forward(&mut h, feet, vec![Flag::StartFlying]);
        steers(&taking_off);
        for _ in 0..5 {
            feet.z += step;
            let sent = forward(&mut h, feet, Vec::new());
            steers(&sent);
            assert_eq!(corrections(sent).len(), 0, "x{multiplier}");
            assert!(copy_feet(&mut h).distance(feet) < 0.01, "x{multiplier}");
        }
        // On foot the attribute makes it fast, no velocity.
        let landed = forward(&mut h, feet, vec![Flag::StopFlying]);
        assert_eq!(motions(&landed), [[0.0; 3]; 0], "x{multiplier}");
    }
}

/// A walk ten times as fast is taken, and corrected without the command.
#[test]
fn a_fast_walk_is_followed() {
    for (line, followed) in [("/speed 10", true), ("/speed reset", false)] {
        let mut h = faster(GameMode::Survival, line);
        let mut feet = h.feet();
        let mut corrected = 0;
        for _ in 0..10 {
            feet.z += 2.158;
            let sent = forward(&mut h, feet, vec![Flag::VerticalCollision]);
            assert_eq!(motions(&sent), [[0.0; 3]; 0], "{line}");
            corrected += corrections(sent).len();
        }
        assert_eq!(corrected == 0, followed, "{line}: {corrected} corrections");
        assert_eq!(copy_feet(&mut h).distance(feet) < 0.01, followed, "{line}");
    }
}

/// A client hears of a reset late: the inputs on their way are followed, however far they
/// go, and after a second it is judged as anybody.
#[test]
fn a_reset_strands_nobody() {
    let mut h = faster(GameMode::Creative, "/speed 1000");
    let mut feet = h.feet() + DVec3::Y;
    forward(&mut h, feet, vec![Flag::StartFlying]);
    command(&mut h, "/speed reset");
    assert_eq!(motions(&h.drain()), [[0.0; 3]]);
    for _ in 0..5 {
        feet.z += 544.5;
        let sent = forward(&mut h, feet, Vec::new());
        assert_eq!(motions(&sent), [[0.0; 3]; 0]);
    }
    assert!(copy_feet(&mut h).distance(feet) < 0.01);
    for _ in 0..20 {
        forward(&mut h, feet, Vec::new());
    }
    let too_far = feet + DVec3::Z * 100.0;
    forward(&mut h, too_far, Vec::new());
    assert!(copy_feet(&mut h).distance(feet) < 0.01);
}

/// A flight ends where the numbers of blocks still have room, however many inputs it takes.
#[test]
fn a_fast_flight_stays_in_the_world() {
    let mut h = faster(GameMode::Creative, "/speed 1000");
    let edge = DVec3::new(4.0, 100.0, 29_999_600.0);
    h.put(edge);
    forward(&mut h, edge, vec![Flag::StartFlying]);
    let inside = edge + DVec3::Z * 400.0;
    forward(&mut h, inside, Vec::new());
    assert!(copy_feet(&mut h).distance(inside) < 0.01);
    for step in 1..=3 {
        forward(
            &mut h,
            inside + DVec3::Z * 544.0 * f64::from(step),
            Vec::new(),
        );
        assert!(copy_feet(&mut h).distance(inside) < 0.01, "input {step}");
    }
    // The way back is open.
    forward(&mut h, edge, Vec::new());
    assert!(copy_feet(&mut h).distance(edge) < 0.01);
}

/// Inputs from where the player died, sent before its client heard of the respawn, do
/// not bring it back there. Once the client is at the spawn point, or had a second to
/// go there, its speed counts again.
#[test]
fn a_respawn_is_not_undone() {
    for hears in [true, false] {
        let mut h = faster(GameMode::Survival, "/speed 10");
        // On the floor: the platform's own spawn point is in it.
        command(&mut h, "/spawnpoint @s 8 16 8");
        let died_at = h.feet();
        let cow = h.cow();
        h.hit_from(cow, 100.0);
        assert!(h.dead());
        h.route(PlayerActionPacket {
            action: EnumsPlayerActionType::Respawn,
            ..Default::default()
        });
        h.tick();
        assert!(!h.dead());
        h.drain();
        let spawn = h.feet();
        assert!(spawn.distance(died_at) > 2.0);

        let mut stands = |feet: DVec3| {
            let position = reported(feet).as_vec3();
            h.route(PlayerAuthInputPacket {
                position: Vec3 {
                    x: position.x,
                    y: position.y,
                    z: position.z,
                },
                input_data: vec![Flag::VerticalCollision],
                ..Default::default()
            });
            h.tick();
            (copy_feet(&mut h), corrections(h.drain()).len())
        };
        for late in 0..if hears { 5 } else { 20 } {
            let (copy, corrected) = stands(died_at);
            assert!(copy.distance(spawn) < 0.01, "input {late}: {copy}");
            assert_eq!(corrected, usize::from(late % 6 == 0), "input {late}");
        }
        let mut feet = if hears { spawn } else { died_at };
        for _ in 0..5 {
            let (copy, corrected) = stands(feet);
            assert!(copy.distance(feet) < 0.01, "{copy} is not {feet}");
            assert_eq!(corrected, 0);
            feet.z += 2.158;
        }
    }
}

/// The movement attribute carries the speed as a modifier, and the sprint's on top of it.
#[test]
fn a_fast_walk_is_in_the_attribute() {
    let mut h = harness(Difficulty::Easy);
    let player = h.player;
    h.world().entity_mut(player).insert(Operator);
    let told = |h: &mut Harness, line: &str, sprinting: bool| {
        command(h, line);
        h.world().get_mut::<PlayerState>(player).unwrap().sprinting = sprinting;
        h.tick();
        let sent = h.drain();
        let rows = sent.iter().filter_map(|packet| match packet {
            McpePacketData::UpdateAttributesPacket(update) => update
                .attribute_list
                .iter()
                .rfind(|attribute| &*attribute.name == "minecraft:movement")
                .map(|row| (row.current_value, row.default_value, row.modifiers.len())),
            _ => None,
        });
        rows.last()
    };
    let close = |told: Option<(f32, f32, usize)>, speed: f32, modifiers: usize| {
        let (current, default, listed) = told.expect("a new speed is told");
        assert!((current - speed).abs() < 1.0e-5, "{current} is not {speed}");
        assert_eq!((default, listed), (0.1, modifiers));
    };
    close(told(&mut h, "/speed 10", false), 1.0, 1);
    close(told(&mut h, "/speed 10", true), 1.3, 2);
    close(told(&mut h, "/speed 0.5", false), 0.05, 1);
    close(told(&mut h, "/speed", false), 0.1, 0);
    assert_eq!(told(&mut h, "/speed", false), None);
}
