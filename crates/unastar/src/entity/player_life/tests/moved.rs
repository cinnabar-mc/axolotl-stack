//! What moves a player beside its own keys, in the running server: pistons and the lid of
//! a shulker box, as BDS 1.26.51 moved one in the scenes of
//! `tools/movement-diff/corpus-moved.json`. Every piston is a real one, powered by a real
//! block of redstone; the client plays along as a vanilla one does.

use serde_json::Value;

use super::*;
use crate::entity::player_life::authority::PlayerMotion;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use unastar_rules::movement::{Controls, NETWORK_OFFSET};

/// From a scene's coordinates to the platform's: the floor's top is at 100 there. Only the
/// height is another: 4 blocks to a side an `f32` rounds otherwise, and a block pushes a
/// player out for an input less.
const OFFSET: IVec3 = IVec3::new(0, GROUND as i32 - 100, 0);

/// How long after the recording's last input a scene goes on: BDS came to its moves a
/// few inputs earlier or later than this server does.
const LONGER: u32 = 5;

/// The scenes with a piston that are not played here, and why.
const LEFT_OUT: [(&str, &str); 3] = [
    (
        "carry_slime_sticky",
        "BDS had two inputs between the two ticks of the move, here is one: the player falls less",
    ),
    (
        "walk_up_slime",
        "where on its walk the player is thrown depends on the input BDS came to the push at",
    ),
    ("boat_pushed_in", "it is the boat that is pushed"),
];

fn corpus() -> Vec<Value> {
    let corpus: Value = serde_json::from_str(include_str!(
        "../../../../../../tools/movement-diff/corpus-moved.json"
    ))
    .unwrap();
    corpus["scenarios"].as_array().unwrap().clone()
}

/// The feet of BDS's player after each input of `scene`, on the platform.
fn recorded(scene: &str) -> Vec<DVec3> {
    let bds: Value = serde_json::from_str(include_str!(
        "../../../../../bds-sweep/testdata/bds-1.26.51-movement-moved.json"
    ))
    .unwrap();
    let ticks = bds["scenarios"][scene]["ticks"].as_array().unwrap();
    ticks
        .iter()
        .map(|tick| {
            let eyes = vec3(&tick["position"]["value"]);
            eyes - DVec3::Y * f64::from(NETWORK_OFFSET) + OFFSET.as_dvec3()
        })
        .collect()
}

fn vec3(value: &Value) -> DVec3 {
    DVec3::from_array([0, 1, 2].map(|axis| value[axis].as_f64().unwrap()))
}

fn pos(value: &Value) -> IVec3 {
    vec3(value).as_ivec3()
}

/// The block state of a fill of the corpus.
fn state(block: &Value) -> u32 {
    let entry = BlockRegistry::vanilla()
        .get_by_name(block["name"].as_str().unwrap())
        .unwrap();
    match block["states"]["facing_direction"].as_i64() {
        Some(facing) => entry
            .with_state_value(
                entry.default_state_id,
                "facing_direction",
                StateValue::Int(facing as i32),
            )
            .unwrap(),
        None => entry.default_state_id,
    }
}

/// The keys of each input of `scene`, and of [`LONGER`] more.
fn keys(scene: &Value) -> Vec<Controls> {
    let yaw = scene["start"]["yaw"].as_f64().unwrap_or(0.0) as f32;
    let mut keys = Vec::new();
    for part in scene["inputs"].as_array().unwrap() {
        let controls = Controls {
            forward: part["forward"].as_f64().unwrap_or(0.0) as f32,
            yaw,
            ..Controls::default()
        };
        keys.extend(vec![controls; part["ticks"].as_u64().unwrap() as usize]);
    }
    keys.extend(vec![Controls::default(); LONGER as usize]);
    keys
}

impl Harness {
    /// One input of `controls`, where a vanilla client that saw everything predicts it,
    /// then a tick.
    fn press(&mut self, controls: &Controls) {
        let player = self.player;
        let mut body = self.world().get::<PlayerMotion>(player).unwrap().body;
        let input = self.predict(&mut body, controls, 0);
        self.route(input);
        self.tick();
    }
}

/// Where BDS's way is not ours: every place BDS's player was at, axis by axis, has to come
/// in ours too, in that order. Ours may have `more` places than BDS's: BDS came to some of
/// its own ticks between two inputs, where nobody saw the player.
fn apart(ours: &[DVec3], theirs: &[DVec3], more: usize) -> Option<String> {
    let places = |way: &[DVec3], axis: usize| {
        let mut places: Vec<f64> = Vec::new();
        for feet in way {
            if places
                .last()
                .is_none_or(|last| (last - feet[axis]).abs() > 2.0e-4)
            {
                places.push(feet[axis]);
            }
        }
        places
    };
    (0..3).find_map(|axis| {
        let (ours, theirs) = (places(ours, axis), places(theirs, axis));
        let mut left = ours.iter();
        let lost = theirs
            .iter()
            .find(|place| !left.any(|own| (own - *place).abs() < 1.0e-3));
        (lost.is_some() || ours.len() > theirs.len() + more)
            .then(|| format!("axis {axis}, {lost:?}: {ours:.4?}, BDS {theirs:.4?}"))
    })
}

/// A piston pushes its head, stone, slime or honey at a player, up under one, or takes one
/// along: the server's copy is where BDS's was, until long after the piston went back, and
/// a client that sees it all is not corrected.
#[test]
fn a_piston_moves_a_player_like_bds() {
    let mut played = 0;
    let mut failures = Vec::new();
    for scene in &corpus() {
        let name = scene["name"].as_str().unwrap();
        let fills = scene["world"].as_array().unwrap();
        let is_piston = |fill: &&Value| {
            let block = fill["block"]["name"].as_str().unwrap();
            block.ends_with("piston")
        };
        let Some(piston) = fills.iter().find(is_piston) else {
            continue;
        };
        if LEFT_OUT.iter().any(|(left_out, _)| *left_out == name) {
            continue;
        }
        let mut h = harness(Difficulty::Peaceful);
        // The floor beyond is the platform's. Under a scene's floor there is nothing.
        let (low, high) = (IVec3::new(-2, 84, -2), IVec3::new(2, 104, 9));
        let nothing = serde_json::json!({
            "from": [-2, 84, -2], "to": [2, 98, 9], "block": { "name": "minecraft:air" },
        });
        for fill in [&nothing].into_iter().chain(fills) {
            let block = state(&fill["block"]);
            let (from, to) = (pos(&fill["from"]).max(low), pos(&fill["to"]).min(high));
            for x in from.x..=to.x {
                for y in from.y..=to.y {
                    for z in from.z..=to.z {
                        h.set_block(IVec3::new(x, y, z) + OFFSET, block);
                    }
                }
            }
        }
        // The circuit hears of the piston.
        let at = pos(&piston["from"]) + OFFSET;
        h.set_block(at, *blocks::AIR);
        set_block(h.world(), at, state(&piston["block"]), false);
        h.put(vec3(&scene["start"]["feet"]) + OFFSET.as_dvec3());
        for _ in 0..5 {
            h.press(&Controls::default());
        }
        h.drain();
        let mut ours = Vec::new();
        for (input, controls) in (1u64..).zip(keys(scene)) {
            h.press(&controls);
            ours.push(h.feet());
            for event in scene["events"].as_array().unwrap() {
                if event["after"].as_u64() != Some(input) {
                    continue;
                }
                let mut words = event["command"].as_str().unwrap().split(' ').skip(1);
                let mut next = || words.next().unwrap();
                let at = [next(), next(), next()].map(|part| part.parse::<i32>().unwrap());
                let block = serde_json::json!({ "name": format!("minecraft:{}", next()) });
                let at = IVec3::from_array(at) + OFFSET;
                set_block(h.world(), at, state(&block), false);
            }
        }
        if let Some(apart) = apart(&ours, &recorded(name), 10) {
            failures.push(format!("{name}: {apart}"));
        }
        let corrected = corrections(h.drain()).len();
        if corrected > 0 {
            failures.push(format!("{name}: corrected {corrected} times"));
        }
        played += 1;
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert_eq!(played, 30, "pushes, throws and carries, by both pistons");
}

/// A head at rest is a wall to a player another piston pushes (as it is to one that walks),
/// and so is a boat: it does not come out behind it.
#[test]
fn a_push_ends_at_a_piston_head_and_at_a_boat() {
    use crate::entity::mob::{SpawnCause, spawn_mob};
    use crate::entity::player_life::authority::move_player;
    let registry = BlockRegistry::vanilla();
    let arm = registry
        .get_by_name("minecraft:piston_arm_collision")
        .unwrap();
    // Its plate is at the far side of its block, seen from the piston at z + 1.
    let arm = arm
        .with_state_value(arm.default_state_id, "facing_direction", StateValue::Int(3))
        .unwrap();
    for wall in ["head", "boat"] {
        let mut h = harness(Difficulty::Peaceful);
        let player = h.player;
        let start = h.feet();
        let ahead = (start + DVec3::Z * 2.0).floor();
        let face = if wall == "head" {
            h.set_block(ahead.as_ivec3(), arm);
            ahead.z
        } else {
            let middle = DVec3::new(start.x, start.y, ahead.z + 0.5);
            spawn_mob(
                h.world(),
                "minecraft:boat",
                middle,
                0.0,
                SpawnCause::Spawned,
            )
            .unwrap();
            // 1.4 wide.
            middle.z - 0.7
        };
        h.idle();
        move_player(h.world(), player, DVec3::Z * 4.0, None);
        let side = h.feet().z + 0.3;
        assert!((side - face).abs() < 0.02, "{wall} at {face}: {side}");
    }
}

/// The lid of a shulker box lifts who stands on it by BDS's steps, holds it up while it is
/// open, and lets it down again.
#[test]
fn a_shulker_box_lifts_a_player_like_bds() {
    use jolyne::valentine::ContainerClosePacket;
    let mut h = harness(Difficulty::Peaceful);
    let player = h.player;
    let shulker_box = IVec3::new(0, 100, 3) + OFFSET;
    let block = serde_json::json!({ "name": "minecraft:undyed_shulker_box" });
    set_block(h.world(), shulker_box, state(&block), false);
    h.put(DVec3::new(0.5, 101.0, 3.5) + OFFSET.as_dvec3());
    h.idle();
    h.drain();
    // It was opened after input 30 and shut after 60; from 76 on BDS came to two ticks of
    // the lid at once.
    let theirs = &recorded("shulker_box_up")[29..76];
    assert!(crate::server::game::containers::open(
        h.world(),
        player,
        shulker_box
    ));
    let mut ours = vec![h.feet()];
    let mut packets = Vec::new();
    for input in 31..85 {
        h.idle();
        ours.push(h.feet());
        packets.extend(h.drain());
        if input == 60 {
            let container_id = packets
                .iter()
                .find_map(|packet| match packet {
                    McpePacketData::ContainerOpenPacket(open) => Some(open.container_id),
                    _ => None,
                })
                .expect("the box opens a window");
            h.route(ContainerClosePacket {
                container_id,
                container_type: 0,
                server_initiated_close: false,
            });
        }
    }
    let apart = apart(&ours, theirs, 20);
    assert!(apart.is_none(), "{apart:?}");
    let ends = h.feet().y - GROUND;
    assert!((ends - 1.0).abs() < 1.0e-3, "it stands {ends} high again");
    assert!(corrections(packets).is_empty());
}
