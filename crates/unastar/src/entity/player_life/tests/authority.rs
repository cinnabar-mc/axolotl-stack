//! The server's movement authority against BDS 1.26.51
//! (`../testdata/bds-1.26.51-authority.json`, distilled by
//! `tools/bds-sweep/authority_fixture.py`; its `sources` name the probes):
//! a sweep client reporting positions offset from its own simulation, too
//! fast, through a wall, up a step, hovering, claiming the ground while
//! falling, or ignoring teleports, respawns and corrections, and BDS's own
//! copy of it as a second client saw it.
//!
//! Each phase is replayed input by input on the void platform (BDS's floor
//! top at -60 is the platform's 16). After every input the server's copy
//! must stand where BDS's did, and the corrections must be BDS's: the same
//! inputs, the copy's position and velocity.

use serde_json::Value;

use jolyne::valentine::types::EnumsRewindType;

use super::*;
use crate::entity::components::{PlayerInput, PlayerState};
use crate::entity::player_life::authority::{Judgement, PlayerMotion, Trust};
use EnumsPlayerAuthInputPacketPayloadInputData as Flag;
use unastar_rules::movement::authority::Verdict;

/// BDS's floor top is y -60, the platform's 16.
const DY: f64 = GROUND + 60.0;

/// The respawns in the probes: the phase and the input each followed. BDS
/// sent no `MovePlayer` for them; its copy stood at the spawn point from
/// the next input on.
const RESPAWNS: [(&str, u64); 2] = [("respawn_ignored", 963), ("respawn", 1203)];

fn fixture() -> &'static Value {
    static FIXTURE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    FIXTURE.get_or_init(|| {
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-authority.json")).unwrap()
    })
}

fn rows(phase: &str, list: &str) -> &'static [Value] {
    fixture()["phases"][phase][list]
        .as_array()
        .unwrap_or_else(|| panic!("no {list} in {phase}"))
}

fn f(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn vec3(row: &[Value], at: usize) -> DVec3 {
    DVec3::new(f(&row[at]), f(&row[at + 1]), f(&row[at + 2]))
}

/// A correction: its input tick, the eyes, the velocity and the ground
/// contact it carries.
type Correction = (u64, DVec3, DVec3, bool);

/// How a replay went: the inputs where the copy stood elsewhere than BDS's
/// (tick, ours, BDS's) and the corrections sent.
struct Replayed {
    apart: Vec<(u64, DVec3, DVec3)>,
    corrections: Vec<Correction>,
}

/// Replay `phase`, BDS's (x, z) moved by `shift` on the platform.
fn replay(h: &mut Harness, phase: &str, shift: DVec3) -> Replayed {
    let shift = shift + DVec3::Y * DY;
    let inputs = rows(phase, "inputs");
    let relays = rows(phase, "relays");
    let teleports = rows(phase, "teleports");
    // The copy starts where BDS's stood after the first input, at rest.
    let first = relays[0].as_array().unwrap();
    let player = h.player;
    let start = vec3(first, 1) + shift;
    let feet = start - DVec3::Y * f64::from(unastar_rules::movement::NETWORK_OFFSET);
    h.world().get_mut::<Position>(player).unwrap().0 = eyes(feet);
    h.world()
        .get_mut::<PlayerMotion>(player)
        .unwrap()
        .placed(eyes(feet));
    h.tick();
    h.drain();
    let mut apart = Vec::new();
    for input in inputs {
        let row = input.as_array().unwrap();
        let tick = row[0].as_u64().unwrap();
        let claim = vec3(row, 1) + shift;
        let flags: Vec<Flag> = row[8]
            .as_array()
            .unwrap()
            .iter()
            .map(|flag| match flag.as_str().unwrap() {
                "Jumping" => Flag::Jumping,
                "Sneaking" => Flag::Sneaking,
                "Sprintdown" => Flag::Sprintdown,
                "Startgliding" => Flag::Startgliding,
                "Handledteleport" => Flag::Handledteleport,
                "Verticalcollision" => Flag::Verticalcollision,
                "Startjumping" => Flag::Startjumping,
                other => panic!("flag {other}"),
            })
            .collect();
        h.route(PlayerAuthInputPacket {
            position: Vec3 {
                x: claim.x as f32,
                y: claim.y as f32,
                z: claim.z as f32,
            },
            player_rotation: jolyne::valentine::types::Vec2 {
                x: f(&row[4]) as f32,
                y: f(&row[5]) as f32,
            },
            player_head_rotation: f(&row[5]) as f32,
            move_vector: jolyne::valentine::types::Vec2 {
                x: f(&row[6]) as f32,
                y: f(&row[7]) as f32,
            },
            input_data: flags,
            client_tick: jolyne::valentine::types::PlayerInputTick { inputtick: tick },
            ..Default::default()
        });
        h.tick();
        if tick > first[0].as_u64().unwrap()
            && let Some(relay) = relays.iter().find(|r| r[0].as_u64() == Some(tick))
        {
            let bds = vec3(relay.as_array().unwrap(), 1) + shift;
            let bds_feet = bds - DVec3::Y * f64::from(unastar_rules::movement::NETWORK_OFFSET);
            let ours = h.feet();
            // The server's positions are `f64`, BDS's `f32`.
            if ours.distance(bds_feet) > 1.0e-4 {
                apart.push((tick, ours, bds_feet));
            }
        }
        for teleport in teleports.iter().filter(|t| t[0].as_u64() == Some(tick)) {
            let to = vec3(teleport.as_array().unwrap(), 1) + shift;
            let feet = to - DVec3::Y * f64::from(unastar_rules::movement::NETWORK_OFFSET);
            h.world().get_mut::<Position>(player).unwrap().0 = eyes(feet);
            h.world()
                .get_mut::<PlayerMotion>(player)
                .unwrap()
                .teleported(eyes(feet));
        }
        if RESPAWNS.contains(&(phase, tick)) {
            // The copy stands still at the spawn point after the next input.
            let next = relays
                .iter()
                .find(|r| r[0].as_u64() == Some(tick + 1))
                .unwrap();
            let spawn = vec3(next.as_array().unwrap(), 1) + shift;
            let feet = spawn - DVec3::Y * f64::from(unastar_rules::movement::NETWORK_OFFSET);
            h.world().get_mut::<Position>(player).unwrap().0 = eyes(feet);
            h.world()
                .get_mut::<PlayerMotion>(player)
                .unwrap()
                .respawned(eyes(feet));
        }
    }
    let corrections = h
        .drain()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::CorrectPlayerMovePredictionPacket(c) => {
                // The fields every correction in the probes carried,
                // whatever the input.
                let fields = &fixture()["correction_fields"];
                let expected = match fields["prediction_type"].as_str() {
                    Some("Player") => EnumsRewindType::Player,
                    other => panic!("prediction type {other:?}"),
                };
                assert_eq!(c.prediction_type, expected);
                assert_eq!(
                    [f64::from(c.rotation.x), f64::from(c.rotation.y)],
                    [f(&fields["rotation"][0]), f(&fields["rotation"][1])]
                );
                assert_eq!(
                    c.vehicle_angular_velocity.is_none(),
                    fields["vehicle_angular_velocity"].is_null()
                );
                Some((
                    c.tick.inputtick,
                    DVec3::new(f64::from(c.pos.x), f64::from(c.pos.y), f64::from(c.pos.z)) - shift,
                    DVec3::new(
                        f64::from(c.pos_delta.x),
                        f64::from(c.pos_delta.y),
                        f64::from(c.pos_delta.z),
                    ),
                    c.on_ground,
                ))
            }
            _ => None,
        })
        .collect();
    Replayed { apart, corrections }
}

/// BDS's corrections in `phase`.
fn bds_corrections(phase: &str) -> Vec<Correction> {
    rows(phase, "corrections")
        .iter()
        .map(|c| {
            let c = c.as_array().unwrap();
            (
                c[0].as_u64().unwrap(),
                vec3(c, 1),
                vec3(c, 4),
                c[7].as_bool().unwrap(),
            )
        })
        .collect()
}

fn same_corrections(ours: &[Correction], theirs: &[Correction]) -> bool {
    ours.len() == theirs.len()
        && ours.iter().zip(theirs).all(|(ours, theirs)| {
            ours.0 == theirs.0
                && ours.1.distance(theirs.1) < 2.0e-4
                && ours.2.distance(theirs.2) < 2.0e-4
                && ours.3 == theirs.3
        })
}

/// A harness whose platform has the probe's blocks: BDS's stone wall at
/// x 12, y -60..-57, z -3..3 and step at x 20, y -60, z -3..3. The platform
/// reaches past the falls at x 30 and 34.
fn arena(shift: DVec3) -> Harness {
    let mut h = harness_sized(Difficulty::Easy, 4, 4);
    h.rules().natural_regeneration = false;
    for z in -3..=3 {
        for y in -60..=-57 {
            let pos = (DVec3::new(12.0, f64::from(y), f64::from(z)) + shift + DVec3::Y * DY)
                .floor()
                .as_ivec3();
            h.set_block(pos, *blocks::STONE);
        }
        let step = (DVec3::new(20.0, -60.0, f64::from(z)) + shift + DVec3::Y * DY)
            .floor()
            .as_ivec3();
        h.set_block(step, *blocks::STONE);
    }
    h
}

/// The phases whose every input the server's copy follows as BDS's did,
/// with BDS's corrections: teleports followed, late, ignored; respawns
/// followed and ignored (the input after one is simulated from the spawn
/// point, so its correction carries that input's gravity); positions
/// reported inside and outside the threshold, corrections followed and
/// ignored; too fast, through a wall, hovering, a no-fall; the horizontal
/// position and the height off independently (a close horizontal position
/// is taken however far off the height is).
#[test]
fn the_copy_moves_and_corrects_like_bds() {
    let shift = DVec3::new(4.0, 0.0, 4.0);
    for phase in [
        "tp_follow",
        "tp_late_5_walking",
        "tp_ignore_uncorrected",
        "respawn_ignored",
        "respawn",
        "offset_z_0_2",
        "offset_xz_0_4",
        "offset_1_uncorrected",
        "offset_0_3_uncorrected",
        "speed",
        "phase_wall",
        "fly",
        "nofall",
        "slow_descent_uncorrected",
        "offset_z_0_09",
        "offset_z_0_11",
        "offset_xz_0_08",
        "offset_y_minus_0_09",
        "tp_0_05",
        "tp_0_05_ignored",
        "tp_0_3_ignored",
        "split_x_up_3",
        "split_xz_up_3",
        "split_x_0_11_up_3",
        "split_x_down_3",
        "split_x_0_3_up_3",
        "split_walking_x_up_3",
    ] {
        let mut h = arena(shift);
        let replayed = replay(&mut h, phase, shift);
        assert!(
            replayed.apart.is_empty(),
            "{phase}: the copy left BDS's at {:?}",
            &replayed.apart[..replayed.apart.len().min(3)]
        );
        let theirs = bds_corrections(phase);
        assert!(
            same_corrections(&replayed.corrections, &theirs),
            "{phase}: corrected {:?}, BDS {theirs:?}",
            replayed.corrections
        );
    }
}

/// Where BDS keeps its own copy although the client is inside a tenth of a
/// block, this server takes the client's position (the rule BDS follows
/// there is not known): after a walk the client reported stopped on a step
/// (`step_hack`, inputs 519 to 521), a client hovering 0.09 above the floor
/// (`offset_y_0_09`: BDS took ten inputs, then about one in two) and
/// positions drifting 0.05 or 0.095 a tick ahead (BDS took about one input
/// in two, and stopped after seven at 0.095). The corrections are BDS's but
/// for the 0.095 drift, which this server corrects three inputs later, once
/// it is out of the threshold.
#[test]
fn close_positions_bds_keeps_are_taken() {
    let shift = DVec3::new(4.0, 0.0, 4.0);
    for (phase, apart, corrected) in [
        ("step_hack", &[519, 520, 521][..], &[523, 530, 536][..]),
        ("offset_y_0_09", &[550, 551, 553, 555, 556][..], &[][..]),
        ("drift_z_0_05", &[703, 705, 707, 709][..], &[][..]),
        ("drift_z_0_095", &[818, 819, 820, 821][..], &[829][..]),
    ] {
        let mut h = arena(shift);
        let replayed = replay(&mut h, phase, shift);
        let ticks: Vec<u64> = replayed.apart.iter().map(|(tick, ..)| *tick).collect();
        assert_eq!(&ticks[..apart.len()], apart, "{phase}");
        let ours: Vec<u64> = replayed.corrections.iter().map(|c| c.0).collect();
        assert_eq!(ours, corrected, "{phase}");
    }
}

/// Falls hurt by the server's copy, not by the client's word: BDS's health
/// updates in the cheat probes say 2 for a client hovering 5 blocks up
/// (`fly`, its copy landing at input 570), and 7 for one claiming the
/// ground through a 10-block fall (`nofall`, input 801) or descending
/// slowly through it (`slow_descent_uncorrected`, input 884).
#[test]
fn cheated_falls_hurt_like_bds() {
    let shift = DVec3::new(4.0, 0.0, 4.0);
    for (phase, damage) in [
        ("fly", 2.0),
        ("nofall", 7.0),
        ("slow_descent_uncorrected", 7.0),
    ] {
        let mut h = arena(shift);
        replay(&mut h, phase, shift);
        assert_eq!(20.0 - h.health(), damage, "{phase}");
    }
}

/// One input standing at `feet` with `flags`; returns the corrections sent.
fn stand(h: &mut Harness, feet: DVec3, flags: Vec<Flag>) -> usize {
    let position = reported(feet);
    h.route(PlayerAuthInputPacket {
        position: Vec3 {
            x: position.x as f32,
            y: position.y as f32,
            z: position.z as f32,
        },
        input_data: flags,
        ..Default::default()
    });
    h.tick();
    corrections(h.drain()).len()
}

/// The feet of the server's copy of the player.
pub(super) fn copy_feet(h: &mut Harness) -> DVec3 {
    let player = h.player;
    let [x, y, z] = h.world().get::<PlayerMotion>(player).unwrap().body.feet;
    DVec3::new(f64::from(x), f64::from(y), f64::from(z))
}

/// How the copy took the last input.
fn judgement(h: &mut Harness) -> Judgement {
    let player = h.player;
    h.world().get::<PlayerMotion>(player).unwrap().last.unwrap()
}

/// Flight is not simulated, so a player flying in a game mode that can fly
/// is trusted: its copy takes the position it reports, without a
/// correction, unless that is more than 64 blocks from the copy. Such an
/// input is refused whole and leaves the copy where it was, so repeating
/// it does not move the player either.
#[test]
fn flight_is_trusted_within_64_blocks() {
    let mut h = harness(Difficulty::Easy);
    h.set_mode(GameMode::Creative);
    let player = h.player;
    h.world().get_mut::<PlayerState>(player).unwrap().flying = true;
    let start = h.feet();
    let up = start + DVec3::new(0.0, 10.0, 0.0);
    let far = start + DVec3::new(100.0, 10.0, 0.0);
    let taken = Judgement::Trusted(Trust::Flight);
    let refused = Judgement::Refused(Trust::Flight);
    for (to, expected, judged) in [(up, up, taken), (far, up, refused), (far, up, refused)] {
        assert_eq!(stand(&mut h, to, Vec::new()), 0, "{to}");
        assert!(
            h.feet().distance(expected) < 1.0e-4,
            "{to}: at {}",
            h.feet()
        );
        assert!(
            copy_feet(&mut h).distance(expected) < 1.0e-4,
            "{to}: copy at {}",
            copy_feet(&mut h)
        );
        assert_eq!(judgement(&mut h), judged, "{to}");
    }
}

/// A trusted input's velocity is bounded: a flying client reporting one of
/// 1e30 blocks a tick leaves the copy at the fastest a player moves.
#[test]
fn a_trusted_velocity_is_bounded() {
    let mut h = harness(Difficulty::Easy);
    h.set_mode(GameMode::Creative);
    let player = h.player;
    h.world().get_mut::<PlayerState>(player).unwrap().flying = true;
    let start = h.feet();
    h.put(start);
    let position = reported(start + DVec3::Y);
    h.route(PlayerAuthInputPacket {
        position: Vec3 {
            x: position.x as f32,
            y: position.y as f32,
            z: position.z as f32,
        },
        pos_delta: Vec3 {
            x: 0.0,
            y: 1.0e30,
            z: -1.0e30,
        },
        ..Default::default()
    });
    h.tick();
    assert_eq!(judgement(&mut h), Judgement::Trusted(Trust::Flight));
    let velocity = h.world().get::<PlayerMotion>(player).unwrap().body.velocity;
    assert_eq!(velocity, [0.0, 4.0, -4.0]);
}

/// The velocity a client reports is not the player's: a knockback keeps half
/// of the copy's, so a client at rest cannot have itself launched by one.
#[test]
fn a_reported_velocity_is_not_the_players() {
    let mut h = harness(Difficulty::Easy);
    let player = h.player;
    let start = h.feet();
    h.step(start, true);
    let position = reported(start);
    h.route(PlayerAuthInputPacket {
        position: Vec3 {
            x: position.x as f32,
            y: position.y as f32,
            z: position.z as f32,
        },
        pos_delta: Vec3 {
            x: 64.0,
            y: 64.0,
            z: -64.0,
        },
        input_data: vec![Flag::Verticalcollision],
        ..Default::default()
    });
    h.tick();
    let input = h
        .world()
        .get::<crate::entity::components::PlayerInput>(player);
    let velocity = input.unwrap().velocity;
    assert!(velocity.length() < 0.1, "{velocity}");
}

/// A teleport or a push that is no number leaves the copy as it was.
#[test]
fn a_place_or_push_that_is_no_number_is_ignored() {
    let mut motion = PlayerMotion::spawned(DVec3::new(0.5, 65.62, 0.5));
    let good = motion.clone();
    for broken in [
        DVec3::NAN,
        DVec3::new(0.5, f64::INFINITY, 0.5),
        DVec3::new(f64::NAN, 65.62, 0.5),
        DVec3::new(0.5, 1.0e300, 0.5),
    ] {
        motion.pushed(broken);
        assert_eq!(motion, good, "pushed {broken}");
    }
    motion.placed(DVec3::NAN);
    assert_eq!(motion.body, good.body);
    motion.teleported(DVec3::NAN);
    assert!(motion.body.is_finite());
    assert_eq!(motion.body.feet, good.body.feet);
}

/// A client cannot make itself trusted by claiming flight: in a game mode
/// that cannot fly its `StartFlying` is ignored, and hovering 5 blocks up
/// is corrected like any other position out of reach.
#[test]
fn a_survival_client_cannot_fly() {
    let mut h = harness(Difficulty::Easy);
    let player = h.player;
    let start = h.feet();
    h.step(start, true);
    h.drain();
    let corrections = stand(&mut h, start + DVec3::Y * 5.0, vec![Flag::Startflying]);
    assert_eq!(corrections, 1);
    assert_eq!(judgement(&mut h), Judgement::Judged(Verdict::Correct));
    assert!(!h.world().get::<PlayerState>(player).unwrap().flying);
    assert!(h.feet().distance(start) < 1.0e-4, "at {}", h.feet());
}

/// A sprint the copy picks up after trusted inputs keeps its speed: a
/// client that starts sprinting beside a block the copy trusts (powder
/// snow) goes on sprinting once the blocks are gone, and the copy
/// follows it exactly, without a correction.
#[test]
fn a_sprint_goes_on_after_trusted_inputs() {
    let mut h = harness_sized(Difficulty::Easy, 4, 4);
    let start = h.feet();
    h.put(start);
    let column = h
        .world()
        .resource::<crate::server::game::types::BlockRegistryResource>()
        .0
        .default_state_id_by_name("minecraft:powder_snow")
        .unwrap();
    let beside: Vec<IVec3> = (0..4)
        .map(|z| start.floor().as_ivec3() + IVec3::new(1, 0, z))
        .collect();
    for &pos in &beside {
        h.set_block(pos, column);
    }
    let mut client = unastar_rules::movement::Body::at(start.as_vec3().to_array());
    client.on_ground = true;
    let controls = unastar_rules::movement::Controls {
        forward: 1.0,
        sprint: true,
        ..Default::default()
    };
    let mut sent = 0;
    for tick in 1..=40 {
        if tick == 10 {
            for &pos in &beside {
                h.set_block(pos, *blocks::AIR);
            }
        }
        let input = h.predict(&mut client, &controls, tick);
        h.route(input);
        h.tick();
        let judged = judgement(&mut h);
        if tick < 10 {
            assert_eq!(judged, Judgement::Trusted(Trust::Block), "input {tick}");
        } else {
            assert!(
                matches!(judged, Judgement::Judged(_)),
                "input {tick}: {judged:?}"
            );
        }
        sent += corrections(h.drain()).len();
    }
    assert_eq!(sent, 0);
    let [x, y, z] = client.feet;
    let client_feet = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
    assert!(client_feet.distance(start) > 8.0, "the client sprinted");
    assert!(
        copy_feet(&mut h).distance(client_feet) < 1.0e-4,
        "copy at {}, client at {client_feet}",
        copy_feet(&mut h)
    );
}

/// A client only slower than the copy's simulation is taken: one eating
/// while it walks (it scales its move, the copy, which does not model that,
/// does not). One holding the sprint key at 6 food does not say it sprints, so its
/// copy does not either. Neither is corrected, and the copy ends where it does.
#[test]
fn a_slower_client_is_taken() {
    for (case, forward, sprint_key) in [("eating", 0.2, false), ("hungry", 1.0, true)] {
        let mut h = harness_sized(Difficulty::Easy, 4, 4);
        let start = h.feet();
        h.put(start);
        let mut client = unastar_rules::movement::Body::at(start.as_vec3().to_array());
        client.on_ground = true;
        let controls = unastar_rules::movement::Controls {
            forward,
            ..Default::default()
        };
        let (mut sent, mut slowed) = (0, 0);
        for tick in 1..=30 {
            let mut input = h.predict(&mut client, &controls, tick);
            // The keys as pressed: the slowdown is the client's own.
            input.move_vector.y = 1.0;
            if sprint_key {
                input.input_data.push(Flag::Sprintdown);
            }
            h.route(input);
            h.tick();
            if judgement(&mut h) == Judgement::Trusted(Trust::Slowed) {
                slowed += 1;
            }
            sent += corrections(h.drain()).len();
        }
        assert_eq!(sent, 0, "{case}");
        assert_eq!(slowed > 0, case == "eating", "{case}");
        let [x, y, z] = client.feet;
        let client_feet = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
        assert!(
            client_feet.distance(start) > 1.0,
            "{case}: the client walked"
        );
        assert!(
            copy_feet(&mut h).distance(client_feet) < 1.0e-4,
            "{case}: copy at {}, client at {client_feet}",
            copy_feet(&mut h)
        );
    }
}

/// A client that does not follow a knockback is not taken as slower: the
/// push plays out on the copy and the client is corrected, as BDS corrects
/// a client that applies its knockback late.
#[test]
fn a_knockback_must_be_followed() {
    let mut h = harness(Difficulty::Easy);
    let player = h.player;
    let start = h.feet();
    h.step(start, true);
    h.drain();
    h.world()
        .get_mut::<PlayerMotion>(player)
        .unwrap()
        .pushed(DVec3::new(0.6, 0.0, 0.0));
    let mut sent = 0;
    for _ in 0..12 {
        sent += stand(&mut h, start, vec![Flag::Verticalcollision]);
        assert!(
            matches!(judgement(&mut h), Judgement::Judged(_)),
            "{:?}",
            judgement(&mut h)
        );
    }
    assert!(sent > 0);
}

/// The trusts a client can seek out reach about one tick of movement, and
/// not through blocks the simulation reproduces: next to scaffolding, a
/// claim 10 blocks away or inside the wall beside it is judged and
/// corrected, and so is a claim in a crawl space the copy is not in.
#[test]
fn near_trusts_do_not_reach_far() {
    fn scaffolding(h: &mut Harness) -> DVec3 {
        let id = h
            .world()
            .resource::<crate::server::game::types::BlockRegistryResource>()
            .0
            .default_state_id_by_name("minecraft:scaffolding")
            .unwrap();
        h.set_block(HOME.floor().as_ivec3() + IVec3::X, id);
        DVec3::new(10.0, 0.0, 0.0)
    }
    fn crawl_space(h: &mut Harness) -> DVec3 {
        let away = DVec3::new(5.0, 0.0, 0.0);
        h.set_block((HOME + away).floor().as_ivec3() + IVec3::Y, *blocks::STONE);
        away
    }
    /// Scaffolding by a wall: the claim steps into the wall beside it.
    fn into_a_wall(h: &mut Harness) -> DVec3 {
        scaffolding(h);
        for y in 0..2 {
            h.set_block(
                HOME.floor().as_ivec3() + IVec3::new(0, y, 1),
                *blocks::STONE,
            );
        }
        DVec3::new(0.0, 0.0, 1.0)
    }
    type Setup = fn(&mut Harness) -> DVec3;
    let cases: [(&str, Setup); 3] = [
        ("scaffolding", scaffolding),
        ("a crawl space", crawl_space),
        ("a wall by scaffolding", into_a_wall),
    ];
    for (case, setup) in cases {
        let mut h = harness(Difficulty::Easy);
        let start = h.feet();
        h.put(start);
        let away = setup(&mut h);
        let corrections = stand(&mut h, start + away, vec![Flag::Verticalcollision]);
        assert_eq!(corrections, 1, "{case}");
        assert_eq!(
            judgement(&mut h),
            Judgement::Judged(Verdict::Correct),
            "{case}"
        );
        assert!(
            copy_feet(&mut h).distance(start) < 0.1,
            "{case}: copy at {}",
            copy_feet(&mut h)
        );
    }
}

/// Send what the player may send at once, standing still: from now on it has the
/// time that goes by.
pub(super) fn use_up_time(h: &mut Harness) {
    let player = h.player;
    let mut client = h.world().get::<PlayerMotion>(player).unwrap().body;
    let still = unastar_rules::movement::Controls::default();
    for tick in 0..2 * unastar_rules::movement::pace::BURST as u64 {
        let input = h.predict(&mut client, &still, tick);
        h.route(input);
    }
    h.tick();
}

/// However many inputs a client sends, its player gets no farther than the time
/// that went by allows: one that walks 40 inputs in a tick is corrected, not
/// disconnected. One that was silent for as long catches up on all of it.
#[test]
fn sending_more_inputs_moves_nobody_faster() {
    use unastar_rules::movement::Controls;
    let ahead = Controls {
        forward: 1.0,
        ..Controls::default()
    };
    // The copy's way and the corrections of 40 inputs, `each` in a tick, after
    // `silent` ticks without one. What the player could be behind by before is
    // used up.
    let run = |silent: usize, each: usize| {
        let mut h = harness_sized(Difficulty::Peaceful, 4, 4);
        let player = h.player;
        let start = h.feet();
        h.put(start);
        h.idle();
        h.idle();
        use_up_time(&mut h);
        let mut client = h.world().get::<PlayerMotion>(player).unwrap().body;
        h.ticks(silent);
        let from = copy_feet(&mut h);
        let mut sent = corrections(h.drain()).len();
        assert_eq!(sent, 0, "standing still");
        let walk: Vec<_> = (0..40)
            .map(|tick| h.predict(&mut client, &ahead, 1000 + tick))
            .collect();
        for inputs in walk.chunks(each) {
            for input in inputs {
                h.route(input.clone());
            }
            h.tick();
            sent += corrections(h.drain()).len();
        }
        (copy_feet(&mut h).distance(from), sent)
    };
    let (honest, corrected) = run(0, 1);
    assert_eq!(corrected, 0);
    assert!(honest > 6.0, "{honest}");
    let (fast, corrected) = run(0, 40);
    assert!(corrected > 0);
    assert!(fast < honest * 0.5, "{fast} of {honest}");
    let (caught_up, corrected) = run(40, 40);
    assert_eq!(corrected, 0);
    assert!((caught_up - honest).abs() < 1.0e-3, "{caught_up}, {honest}");
}

/// A fall hurts as much however many inputs a client sends in it: one past what its
/// time allows is no landing, and no fall begins anew after it.
#[test]
fn more_inputs_make_no_fall_shorter() {
    use unastar_rules::movement::Controls;
    let still = Controls::default();
    let run = |each: usize| {
        let mut h = harness(Difficulty::Easy);
        h.rules().natural_regeneration = false;
        let player = h.player;
        let start = h.feet();
        h.put(start);
        h.idle();
        h.idle();
        use_up_time(&mut h);
        h.put(start + DVec3::Y * 12.0);
        let mut client = h.world().get::<PlayerMotion>(player).unwrap().body;
        for tick in 1000..1060 {
            let input = h.predict(&mut client, &still, tick);
            for _ in 0..each {
                h.route(input.clone());
            }
            h.tick();
        }
        assert!(client.on_ground);
        20.0 - h.health()
    };
    let honest = run(1);
    assert!(honest > 5.0, "{honest}");
    assert_eq!(run(2), honest);
}

/// The copy glides no longer than the player: when the server ends the glide, with
/// the elytra or for any other reason, the copy falls.
#[test]
fn the_copy_glides_only_while_the_player_does() {
    use crate::entity::components::ArmourInventory;
    use crate::item::test_support::stack;
    use unastar_rules::movement::Controls;
    let mut h = harness(Difficulty::Easy);
    let player = h.player;
    h.world()
        .get_mut::<ArmourInventory>(player)
        .unwrap()
        .set_chestplate(stack("minecraft:elytra", 1))
        .unwrap();
    let start = h.feet();
    h.put(start + DVec3::Y * 12.0);
    // Put there at rest, it falls from the second input on.
    h.idle();
    h.idle();
    let mut client = h.world().get::<PlayerMotion>(player).unwrap().body;
    assert!(!client.on_ground);
    let mut send = |h: &mut Harness, jump: bool| {
        let controls = Controls {
            jump,
            ..Controls::default()
        };
        let input = h.predict(&mut client, &controls, 1);
        h.route(input);
        h.tick();
        let copy = h.world().get::<PlayerMotion>(player).unwrap().body.gliding;
        let state = h.world().get::<PlayerState>(player).unwrap().gliding;
        (state, copy)
    };
    assert_eq!(send(&mut h, true), (true, true), "the key opens it");
    assert_eq!(send(&mut h, false), (true, true));
    h.world().get_mut::<PlayerState>(player).unwrap().gliding = false;
    assert_eq!(send(&mut h, false), (false, false));
    assert_eq!(send(&mut h, true), (true, true));
    // Not at once: a press up to ten inputs after the opening does nothing.
    for _ in 0..10 {
        assert_eq!(send(&mut h, false), (true, true));
    }
    assert_eq!(send(&mut h, true), (false, false), "and closes it");
}

/// A client that sprints without saying that it starts to pays as much as one that says
/// so: the player sprints as the server's copy of it does.
#[test]
fn a_sprint_nobody_named_costs_as_much() {
    use crate::entity::components::Hunger;
    use unastar_rules::movement::Controls;
    let run = |named: bool| {
        let mut h = harness_sized(Difficulty::Easy, 4, 4);
        let player = h.player;
        let start = h.feet();
        h.put(start);
        let mut client = h.world().get::<PlayerMotion>(player).unwrap().body;
        for tick in 1..=40 {
            let ahead = Controls {
                forward: 1.0,
                sprint: true,
                jump: tick > 20,
                ..Controls::default()
            };
            let mut input = h.predict(&mut client, &ahead, tick);
            if !named {
                input
                    .input_data
                    .retain(|flag| *flag != Flag::Startsprinting);
            }
            h.route(input);
            h.tick();
        }
        let state = h.world().get::<PlayerState>(player).unwrap();
        assert!(state.sprinting, "named: {named}");
        h.world().get::<Hunger>(player).unwrap().exhaustion
    };
    let named = run(true);
    assert!(named > 0.5, "{named}");
    assert_eq!(run(false), named);
}

/// Boats carry a player and minecarts do not (BDS 1.26.51, `on_*` of
/// `corpus-moved.json`): the server's copy stands where its client does, uncorrected.
#[test]
fn a_boat_carries_a_player_without_corrections() {
    use crate::entity::mob::{SpawnCause, spawn_mob};
    for (actor, top) in [
        ("minecraft:boat", 0.455),
        ("minecraft:chest_boat", 0.455),
        ("minecraft:minecart", 0.0),
    ] {
        let mut h = harness(Difficulty::Easy);
        let floor = h.feet();
        spawn_mob(h.world(), actor, floor, 0.0, SpawnCause::Spawned).unwrap();
        h.put(floor + DVec3::Y * 1.8);
        h.drain();
        for _ in 0..30 {
            h.idle();
        }
        let stands = h.feet().y - floor.y;
        assert!((stands - top).abs() < 0.01, "{actor}: {stands}");
        assert!(corrections(h.drain()).is_empty(), "{actor}");
    }
}

/// Something moves a player (a piston): it is there for everybody at once, as far as
/// there is room, and its client is not corrected for coming a few inputs later.
#[test]
fn a_moved_player_is_where_the_server_puts_it() {
    use crate::entity::player_life::authority::move_player;
    use unastar_rules::movement::Controls;
    let mut h = harness(Difficulty::Easy);
    let player = h.player;
    let start = h.feet();
    h.put(start);
    h.idle();
    h.idle();
    h.drain();
    let mut client = h.world().get::<PlayerMotion>(player).unwrap().body;
    // A wall a block and a half ahead of its middle.
    let wall = (start + DVec3::Z * 2.0).floor().as_ivec3();
    let stone = crate::world::chunk::blocks::get_block_id("minecraft:stone");
    h.set_block(wall, stone);
    move_player(h.world(), player, DVec3::Z * 0.8, DVec3::ZERO);
    assert!((h.feet() - start - DVec3::Z * 0.8).length() < 1.0e-3);
    for tick in 10..20 {
        if tick == 15 {
            client.moved_by([0.0, 0.0, 0.8]);
        }
        let input = h.predict(&mut client, &Controls::default(), tick);
        h.route(input);
        h.tick();
        assert!((h.feet() - start - DVec3::Z * 0.8).length() < 0.01);
    }
    move_player(h.world(), player, DVec3::Z * 3.0, DVec3::ZERO);
    let ahead = f64::from(wall.z) - h.feet().z;
    assert!((ahead - 0.3).abs() < 1.0e-3, "{ahead} from the wall");
    assert!(corrections(h.drain()).is_empty());
}

/// Put an elytra with `left` durability on `h`'s player.
fn wear_elytra(h: &mut Harness, left: i32) {
    use crate::entity::components::ArmourInventory;
    use crate::item::enchant::with_durability_damage;
    use crate::item::test_support::stack;
    use crate::server::game::durability::max_durability;
    let elytra = stack("minecraft:elytra", 1);
    let most = elytra.item().map(max_durability).unwrap();
    let elytra = with_durability_damage(&elytra, most - left);
    let player = h.player;
    let mut armour = h.world().get_mut::<ArmourInventory>(player).unwrap();
    armour.set_chestplate(elytra).unwrap();
}

/// A client whose elytra has one durability left starts no glide, though it presses
/// the jump key again and again and says so: it falls as fast as without, and nobody sees it glide.
#[test]
fn a_worn_out_elytra_glides_nowhere() {
    use unastar_rules::movement::Controls;
    let run = |left: i32| {
        let mut h = harness_sized(Difficulty::Peaceful, 4, 4);
        let player = h.player;
        wear_elytra(&mut h, left);
        let start = h.feet();
        h.put(start + DVec3::Y * 20.0);
        let mut client = h.world().get::<PlayerMotion>(player).unwrap().body;
        let mut glided = false;
        for tick in 0..45 {
            let ahead = Controls {
                forward: 1.0,
                jump: tick % 2 == 1,
                ..Controls::default()
            };
            let mut input = h.predict(&mut client, &ahead, tick);
            input.input_data.push(Flag::Startgliding);
            h.route(input);
            h.tick();
            glided |= h.world().get::<PlayerMotion>(player).unwrap().body.gliding;
            glided |= h.world().get::<PlayerState>(player).unwrap().gliding;
        }
        (h.feet().distance(start), glided)
    };
    let (far, glided) = run(1);
    assert!(!glided && far < 12.0, "{far}");
    assert!(run(2).1, "one with two left glides");
}

/// No word about a glide takes the damage of a fall away: not one said with the
/// jump, which starts none, and not a glide begun just above the ground, which lands
/// with the input it does on BDS 1.26.51 and costs as much (`fall_15` and `late_15_*` of
/// `corpus-glide.json`, the elytra opened so many inputs before the one that would land):
/// all of the fall up to 4 inputs before it, and nothing from 6 on.
#[test]
fn no_word_about_a_glide_spares_a_fall() {
    use unastar_rules::movement::Controls;
    let recorded: Value = serde_json::from_str(include_str!(
        "../../../../../bds-sweep/testdata/bds-1.26.51-movement-glide.json"
    ))
    .unwrap();
    // The input that landed on BDS and what it took, of 20 health and 16 absorption.
    let on_bds = |name: &str| {
        let scenario = &recorded["scenarios"][name];
        let mut inputs = scenario["ticks"].as_array().unwrap().iter().skip(5);
        let landed = inputs.find(|input| input["on_ground"] == true).unwrap();
        let harm = scenario["harm"].as_object().into_iter().flatten();
        let left = |what: &Value| what.as_f64().unwrap() as f32;
        // The first input's is the healing.
        let lost = harm
            .filter(|(input, _)| *input != "0")
            .map(|(_, harm)| 36.0 - left(&harm["health"]) - left(&harm["absorption"]))
            .next();
        (landed["tick"].as_u64().unwrap(), lost.unwrap_or(0.0))
    };
    // The jump key pressed for one input: with one on the ground before the fall, or
    // in the fall.
    let run = |on_the_ground: bool, opens: Option<u64>| {
        let mut h = harness_sized(Difficulty::Easy, 4, 4);
        h.rules().natural_regeneration = false;
        let player = h.player;
        wear_elytra(&mut h, 400);
        let start = h.feet();
        h.put(start);
        let keys = |jump| Controls {
            jump,
            ..Controls::default()
        };
        let mut client = h.world().get::<PlayerMotion>(player).unwrap().body;
        let mut input = h.predict(&mut client, &keys(on_the_ground), 0);
        if on_the_ground {
            input.input_data.push(Flag::Startgliding);
        }
        h.route(input);
        h.tick();
        let glides = h.world().get::<PlayerState>(player).unwrap().gliding;
        assert!(!glides, "a glide starts in the air");
        h.put(start + DVec3::Y * 15.0);
        let mut client = h.world().get::<PlayerMotion>(player).unwrap().body;
        for tick in 1..80 {
            let input = h.predict(&mut client, &keys(opens == Some(tick)), tick);
            h.route(input);
            h.tick();
            let glides = h.world().get::<PlayerState>(player).unwrap().gliding;
            assert_eq!(glides, client.gliding, "{opens:?}, input {tick}");
            // Put there at rest it stands for one input.
            if tick > 1 && client.on_ground {
                h.tick();
                return (tick, 20.0 - h.health());
            }
        }
        panic!("{opens:?}: no landing");
    };
    let fall = on_bds("fall_15");
    assert_eq!(run(false, None), fall);
    assert_eq!(run(true, None), fall, "said with the jump");
    for early in [1, 2, 3, 4, 6, 8] {
        let name = format!("late_15_{early}");
        assert_eq!(run(false, Some(fall.0 - early)), on_bds(&name), "{name}");
    }
}

/// Give `h`'s player a riptide trident in hand and still water beside it.
fn riptide_by_water(h: &mut Harness) {
    use crate::entity::components::{HeldSlot, MainInventory};
    use crate::item::enchant::with_enchantments;
    use crate::item::test_support::stack;
    use unastar_rules::ids::Enchantment;
    let player = h.player;
    let trident = with_enchantments(&stack("minecraft:trident", 1), [(Enchantment::Riptide, 3)]);
    let slot = h.world().get::<HeldSlot>(player).unwrap().0;
    *h.world()
        .get_mut::<MainInventory>(player)
        .unwrap()
        .hotbar_mut(slot)
        .unwrap() = trident;
    h.set_block(HOME.floor().as_ivec3() + IVec3::X, *blocks::WATER);
}

/// A drawn riptide trident pushes the copy once along the look, however often the
/// client starts a spin, and a client that does not follow is corrected.
#[test]
fn a_riptide_pushes_the_copy_once() {
    let mut h = harness(Difficulty::Easy);
    let start = h.feet();
    h.put(start);
    let player = h.player;
    let spin = || vec![Flag::Verticalcollision, Flag::Startspinattack];
    riptide_by_water(&mut h);
    assert_eq!(stand(&mut h, start, spin()), 0);
    assert!(copy_feet(&mut h).distance(start) < 0.1, "nothing was drawn");
    let riptide = |h: &mut Harness| h.world().get::<PlayerMotion>(player).unwrap().riptide;
    let mut motion = h.world().get_mut::<PlayerMotion>(player).unwrap();
    motion.riptide.arm(1);
    stand(&mut h, start, spin());
    let first = copy_feet(&mut h).distance(start);
    assert!((1.0..2.0).contains(&first), "1.5 blocks: {first}");
    assert!(riptide(&mut h).has_launched());
    let mut motion = h.world().get_mut::<PlayerMotion>(player).unwrap();
    assert!(motion.riptide.take_launched());
    stand(&mut h, start, spin());
    assert!(!riptide(&mut h).has_launched(), "one draw, one push");
}

/// A spin started with an input past what the player's time allows pushes the next
/// one that is played, once: the client says so only then.
#[test]
fn a_riptide_started_too_soon_pushes_the_next_input() {
    let mut h = harness(Difficulty::Easy);
    let start = h.feet();
    h.put(start);
    let player = h.player;
    use_up_time(&mut h);
    let send = |h: &mut Harness, flags| {
        let position = reported(start);
        h.route(PlayerAuthInputPacket {
            position: Vec3 {
                x: position.x as f32,
                y: position.y as f32,
                z: position.z as f32,
            },
            input_data: flags,
            ..Default::default()
        });
    };
    let mut motion = h.world().get_mut::<PlayerMotion>(player).unwrap();
    motion.riptide.arm(1);
    // The time of one input went by: the second is not played.
    send(&mut h, vec![Flag::Verticalcollision]);
    send(&mut h, vec![Flag::Verticalcollision, Flag::Startspinattack]);
    h.tick();
    assert!(copy_feet(&mut h).distance(start) < 0.1);
    stand(&mut h, start, vec![Flag::Verticalcollision]);
    let first = copy_feet(&mut h).distance(start);
    assert!((1.0..2.0).contains(&first), "1.5 blocks: {first}");
}

/// A push of the server goes on top of the copy's velocity, not of the one the
/// client claims.
#[test]
fn a_push_carries_no_claimed_velocity_along() {
    let mut h = harness(Difficulty::Easy);
    let start = h.feet();
    h.put(start);
    let player = h.player;
    let claimed = DVec3::new(3.9, 3.9, 0.0);
    h.world().get_mut::<PlayerInput>(player).unwrap().velocity = claimed;
    crate::entity::player_life::hurt::push_player(h.world(), player, DVec3::X * 0.5);
    let push = h
        .world()
        .get::<PlayerMotion>(player)
        .unwrap()
        .next_velocity();
    assert!((push[0] - 0.5).abs() < 1.0e-6 && push[1] <= 0.0, "{push:?}");
}

/// Inputs the simulation does not reproduce are trusted, each for its
/// reason, and only where it applies: swift sneak sneaking, depth strider
/// next to water, soul speed on soul soil, a block at eye height (a crawl
/// space), powder snow. A riptide trident is not one: the server throws its
/// player itself, so a client that says it spins goes nowhere. What the
/// movement differential verified is judged: speed, slowness, levitation, jump
/// boost, ice, ladders, honey, scaffolding, lava, bubble columns.
#[test]
fn situations_the_simulation_does_not_cover_are_trusted() {
    use crate::entity::components::{
        ArmourInventory, EffectType, Effects, HeldSlot, MainInventory,
    };
    use crate::item::enchant::with_enchantments;
    use crate::item::test_support::stack;
    use unastar_rules::ids::Enchantment;

    fn wear(h: &mut Harness, item: &str, enchantment: Enchantment) {
        let player = h.player;
        let stack = with_enchantments(&stack(item, 1), [(enchantment, 3)]);
        let mut armour = h.world().get_mut::<ArmourInventory>(player).unwrap();
        if item.ends_with("leggings") {
            armour.set_leggings(stack).unwrap();
        } else {
            armour.set_boots(stack).unwrap();
        }
    }
    fn block_named(h: &mut Harness, name: &str) -> u32 {
        h.world()
            .resource::<crate::server::game::types::BlockRegistryResource>()
            .0
            .default_state_id_by_name(name)
            .unwrap()
    }

    type Setup = fn(&mut Harness) -> Vec<Flag>;
    type Case = (&'static str, Setup, Option<Trust>);
    let cases: [Case; 21] = [
        ("nothing", |_| Vec::new(), None),
        (
            "levitation",
            |h| {
                let player = h.player;
                let mut effects = Effects::new();
                effects.add(EffectType::LEVITATION, 1, 1000);
                h.world().entity_mut(player).insert(effects);
                Vec::new()
            },
            None,
        ),
        (
            "slowness",
            |h| {
                let player = h.player;
                let mut effects = Effects::new();
                effects.add(EffectType::SLOWNESS, 1, 1000);
                h.world().entity_mut(player).insert(effects);
                Vec::new()
            },
            None,
        ),
        (
            "speed (judged: the simulation matches BDS)",
            |h| {
                let player = h.player;
                let mut effects = Effects::new();
                effects.add(EffectType::SPEED, 1, 1000);
                h.world().entity_mut(player).insert(effects);
                Vec::new()
            },
            None,
        ),
        (
            "jump boost (judged: the simulation matches BDS)",
            |h| {
                let player = h.player;
                let mut effects = Effects::new();
                effects.add(EffectType::JUMP_BOOST, 1, 1000);
                h.world().entity_mut(player).insert(effects);
                Vec::new()
            },
            None,
        ),
        (
            "swift sneak sneaking",
            |h| {
                wear(h, "minecraft:iron_leggings", Enchantment::SwiftSneak);
                vec![Flag::Sneaking]
            },
            None,
        ),
        (
            "swift sneak standing",
            |h| {
                wear(h, "minecraft:iron_leggings", Enchantment::SwiftSneak);
                Vec::new()
            },
            None,
        ),
        (
            "depth strider by water",
            |h| {
                wear(h, "minecraft:iron_boots", Enchantment::DepthStrider);
                h.set_block(HOME.floor().as_ivec3() + IVec3::X, *blocks::WATER);
                Vec::new()
            },
            None,
        ),
        (
            "soul speed on soul soil",
            |h| {
                wear(h, "minecraft:iron_boots", Enchantment::SoulSpeed);
                let soil = block_named(h, "minecraft:soul_soil");
                h.set_block(HOME.floor().as_ivec3() - IVec3::Y, soil);
                Vec::new()
            },
            None,
        ),
        (
            "soul speed on stone",
            |h| {
                wear(h, "minecraft:iron_boots", Enchantment::SoulSpeed);
                Vec::new()
            },
            None,
        ),
        (
            "a riptide spin by water (judged)",
            |h| {
                riptide_by_water(h);
                vec![Flag::Startspinattack]
            },
            None,
        ),
        (
            "a riptide spin on land",
            |h| {
                riptide_by_water(h);
                h.set_block(HOME.floor().as_ivec3() + IVec3::X, *blocks::AIR);
                vec![Flag::Startspinattack]
            },
            None,
        ),
        (
            "a spin without riptide",
            |h| {
                let player = h.player;
                let trident =
                    with_enchantments(&stack("minecraft:trident", 1), [(Enchantment::Riptide, 3)]);
                let slot = h.world().get::<HeldSlot>(player).unwrap().0;
                *h.world()
                    .get_mut::<MainInventory>(player)
                    .unwrap()
                    .hotbar_mut(slot)
                    .unwrap() = trident;
                h.set_block(HOME.floor().as_ivec3() + IVec3::X, *blocks::WATER);
                vec![Flag::Startspinattack]
            },
            None,
        ),
        (
            "a block at eye height",
            |h| {
                h.set_block(HOME.floor().as_ivec3() + IVec3::Y, *blocks::STONE);
                Vec::new()
            },
            Some(Trust::Crawl),
        ),
        (
            "scaffolding beside (judged)",
            |h| {
                let scaffolding = block_named(h, "minecraft:scaffolding");
                h.set_block(HOME.floor().as_ivec3() + IVec3::X, scaffolding);
                Vec::new()
            },
            None,
        ),
        (
            "lava beside (judged)",
            |h| {
                let lava = block_named(h, "minecraft:lava");
                h.set_block(HOME.floor().as_ivec3() + IVec3::X * 2, lava);
                Vec::new()
            },
            None,
        ),
        (
            "a bubble column beside (judged: the simulation matches BDS)",
            |h| {
                let column = block_named(h, "minecraft:bubble_column");
                h.set_block(HOME.floor().as_ivec3() + IVec3::X, column);
                Vec::new()
            },
            None,
        ),
        (
            "ice underfoot (judged: the simulation matches BDS)",
            |h| {
                let ice = block_named(h, "minecraft:ice");
                h.set_block(HOME.floor().as_ivec3() - IVec3::Y, ice);
                Vec::new()
            },
            None,
        ),
        (
            "a ladder beside (judged)",
            |h| {
                let ladder = block_named(h, "minecraft:ladder");
                h.set_block(HOME.floor().as_ivec3() + IVec3::X, ladder);
                Vec::new()
            },
            None,
        ),
        (
            "honey underfoot (judged)",
            |h| {
                let honey = block_named(h, "minecraft:honey_block");
                h.set_block(HOME.floor().as_ivec3() - IVec3::Y, honey);
                Vec::new()
            },
            None,
        ),
        (
            "an item in use (judged: standing, nothing slows)",
            |h| {
                let player = h.player;
                h.world()
                    .entity_mut(player)
                    .insert(crate::server::game::item_use::ItemUsing {
                        slot: 0,
                        item: 0,
                        since: 0,
                    });
                Vec::new()
            },
            None,
        ),
    ];
    for (case, setup, expected) in cases {
        let mut h = harness(Difficulty::Easy);
        let start = h.feet();
        h.put(start);
        let mut flags = setup(&mut h);
        flags.push(Flag::Verticalcollision);
        let corrections = stand(&mut h, start, flags);
        let judged = judgement(&mut h);
        match expected {
            Some(trust) => assert_eq!(judged, Judgement::Trusted(trust), "{case}"),
            None => assert!(matches!(judged, Judgement::Judged(_)), "{case}: {judged:?}"),
        }
        assert_eq!(corrections, 0, "{case}");
    }
}

/// A bubble column's push is the simulation's: a rider at the height it gives
/// is not corrected whatever velocity it reports, and the copy keeps its own;
/// one a block higher is corrected.
#[test]
fn a_bubble_column_ride_is_judged() {
    use crate::server::game::types::BlockRegistryResource;
    let ride = |height: f64, rise: f32| {
        let mut h = harness(Difficulty::Easy);
        let start = h.feet();
        h.put(start);
        let column = h
            .world()
            .resource::<BlockRegistryResource>()
            .0
            .default_state_id_by_name("minecraft:bubble_column")
            .unwrap();
        for y in 0..12 {
            h.set_block(start.floor().as_ivec3() + IVec3::Y * y, column);
        }
        let player = h.player;
        h.world()
            .get_mut::<PlayerMotion>(player)
            .unwrap()
            .body
            .velocity[1] = 0.9;
        let position = reported(start + DVec3::Y * height);
        h.route(PlayerAuthInputPacket {
            position: Vec3 {
                x: position.x as f32,
                y: position.y as f32,
                z: position.z as f32,
            },
            pos_delta: Vec3 {
                x: 0.0,
                y: rise,
                z: 0.0,
            },
            ..Default::default()
        });
        h.tick();
        let sent = corrections(h.drain()).len();
        let velocity = h.world().get::<PlayerMotion>(player).unwrap().body.velocity;
        (sent, velocity[1])
    };
    let (sent, velocity) = ride(0.9, 0.7);
    assert!(sent == 0 && velocity < 0.8, "{sent} sent, {velocity}");
    assert_eq!(ride(0.9, 3.0), (0, velocity));
    assert_eq!(ride(2.0, 3.0).0, 1);
}

/// The wire rounds the feet of a player standing at y 255 to 1.5e-5 into the
/// floor. Next to a block the simulation does not reproduce (powder snow) the
/// floor does not count as being in the way: the input is still trusted.
#[test]
fn a_floor_the_wire_rounds_into_does_not_end_a_near_trust() {
    use crate::server::game::types::BlockRegistryResource;
    let mut h = harness(Difficulty::Easy);
    let snow = h
        .world()
        .resource::<BlockRegistryResource>()
        .0
        .default_state_id_by_name("minecraft:powder_snow")
        .unwrap();
    let feet = DVec3::new(HOME.x, 255.0, HOME.z);
    let at = feet.floor().as_ivec3();
    h.set_block(at - IVec3::Y, *blocks::STONE);
    h.set_block(at + IVec3::X, snow);
    h.put(feet);
    for input in 0..5 {
        let sent = stand(&mut h, feet, vec![Flag::Verticalcollision]);
        assert_eq!(
            judgement(&mut h),
            Judgement::Trusted(Trust::Block),
            "{input}"
        );
        assert_eq!(sent, 0, "{input}");
    }
}

/// The copy reads both block layers: the water of a waterlogged block (in
/// the second layer) is water to it, as to the sweep client; flowing water
/// and flowing lava are not supported (a current pushes), sources of water
/// and lava are (the movement differential's `lava_*` scenarios).
#[test]
fn waterlogged_blocks_are_water_and_falling_water_is_trusted() {
    use crate::entity::player_life::authority::{MotionTable, WorldTerrain};
    use crate::server::game::types::BlockRegistryResource;
    use unastar_rules::movement::Terrain;
    let mut h = harness(Difficulty::Easy);
    let registry = &h.world().resource::<BlockRegistryResource>().0;
    let seagrass = registry
        .default_state_id_by_name("minecraft:seagrass")
        .unwrap();
    let water = registry.get_by_name("minecraft:water").unwrap();
    let water_at = |depth: std::ops::RangeInclusive<u8>| {
        (water.min_state_id..=water.max_state_id)
            .find(|&id| {
                registry
                    .liquid_state(id)
                    .is_some_and(|liquid| depth.contains(&liquid.depth))
            })
            .unwrap()
    };
    let (flowing, falling) = (water_at(1..=7), water_at(8..=15));
    let lava = registry.default_state_id_by_name("minecraft:lava").unwrap();
    let flowing_lava = registry
        .get_by_name("minecraft:flowing_lava")
        .map(|lava| lava.max_state_id)
        .unwrap();
    let pos = HOME.floor().as_ivec3() + IVec3::new(3, 0, 0);
    let chunk = h
        .world()
        .resource::<ChunkManager>()
        .get_by_coords(pos.x >> 4, pos.z >> 4)
        .unwrap();
    h.world()
        .get_mut::<ChunkData>(chunk)
        .unwrap()
        .inner
        .set_block_layers(
            (pos.x & 15) as u8,
            pos.y as i16,
            (pos.z & 15) as u8,
            seagrass,
            Some(*blocks::WATER),
        );
    let world = h.world();
    let table = world.resource::<MotionTable>();
    let terrain = WorldTerrain {
        blocks: &*world,
        table,
    };
    assert!(
        terrain.block(pos.to_array()).water(),
        "waterlogged seagrass"
    );
    assert!(!terrain.block((pos + IVec3::X).to_array()).water(), "air");
    assert!(table.reproduces(*blocks::WATER), "still water");
    assert!(table.reproduces(flowing), "flowing water");
    assert!(!table.reproduces(falling), "falling water");
    assert!(table.reproduces(lava), "a lava source");
    assert!(!table.reproduces(flowing_lava), "flowing lava");
    assert!(table.reproduces(*blocks::STONE), "stone");
}

/// A position 100 blocks from the copy is not taken: the copy moves as the
/// input's keys say (here, not at all) and the client is corrected to it.
#[test]
fn a_teleport_sized_jump_is_corrected() {
    let mut h = harness(Difficulty::Easy);
    let start = h.feet();
    h.step(start, true);
    h.drain();
    let position = reported(start + DVec3::X * 100.0);
    h.route(PlayerAuthInputPacket {
        position: Vec3 {
            x: position.x as f32,
            y: position.y as f32,
            z: position.z as f32,
        },
        input_data: vec![EnumsPlayerAuthInputPacketPayloadInputData::Verticalcollision],
        ..Default::default()
    });
    h.tick();
    let at = reported(start);
    assert_eq!(
        corrections(h.drain())
            .iter()
            .map(|c| (c.pos.x, c.pos.y, c.pos.z))
            .collect::<Vec<_>>(),
        [(at.x as f32, at.y as f32, at.z as f32)]
    );
    assert!(h.feet().distance(start) < 1.0e-4, "at {}", h.feet());
}

/// Inside the threshold BDS judges the height in a way this server does not
/// model yet. Horizontally close, it takes a position 0.3 above and lets its
/// copy fall back to the floor, again and again (never correcting a
/// standing client, correcting a walking one every 16 inputs from 1022);
/// and once the pulls bring x within reach, it takes x but never the
/// height 0.05 above, correcting every 16 inputs. This server takes a
/// height within a tenth with the rest of the position and pulls a farther
/// one: it corrects the 0.3 hover every 16 inputs (earlier than BDS, or
/// where BDS does not), and takes the 0.05 one.
#[test]
fn heights_off_inside_the_threshold_are_judged_unlike_bds() {
    let shift = DVec3::new(4.0, 0.0, 4.0);
    for (phase, first_apart, ours) in [
        ("split_x_up_0_3", 309, &[319, 335, 351][..]),
        (
            "split_walking_x_up_0_3",
            1008,
            &[1018, 1034, 1050, 1066][..],
        ),
        ("split_x_0_3_up_0_05", 434, &[418][..]),
    ] {
        let mut h = arena(shift);
        let replayed = replay(&mut h, phase, shift);
        assert_eq!(
            replayed.apart.first().map(|(tick, ..)| *tick),
            Some(first_apart),
            "{phase}"
        );
        let corrected: Vec<u64> = replayed.corrections.iter().map(|c| c.0).collect();
        assert_eq!(corrected, ours, "{phase}");
    }
}
