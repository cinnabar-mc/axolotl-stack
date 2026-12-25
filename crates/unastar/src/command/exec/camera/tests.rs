//! What a client says of its camera, and cameras of packs. No recording has
//! either: the scripted client never reported a camera, and vanilla has no spline.

use jolyne::valentine::McpePacketData;
use serde_json::{Value, json};

use super::*;
use crate::command::exec::evidence::Replay;
use crate::registry::cameras::CameraDocuments;

/// A server with a follow orbit camera that has aim assist of its own, one that
/// has none, and a spline.
fn replay() -> Replay {
    let preset = |identifier: &str, inherit_from: &str| {
        json!({"minecraft:camera_preset": {
            "identifier": identifier, "inherit_from": inherit_from}})
    };
    let mut aiming = preset("ours:aiming", "minecraft:follow_orbit");
    aiming["minecraft:camera_preset"]["aim_assist"] =
        json!({"preset": "aim:own", "angle": [15, 20], "distance": 4, "target_mode": "distance"});
    let documents: [(&str, &str, Value); 4] = [
        ("cameras", "presets/a.json", aiming),
        (
            "cameras",
            "presets/b.json",
            preset("ours:drone", "minecraft:free"),
        ),
        (
            "aim_assist",
            "presets/a.json",
            json!({"minecraft:aim_assist_preset": {"identifier": "aim:own"}}),
        ),
        (
            "cameras",
            "splines/a.json",
            json!({"minecraft:camera_custom_splines": {"splines": [{"name": "ours:path",
        "total_time": 3, "control_points": [{"position": [0, 70, 0]}, {"position": [5, 71, 0]}],
        "progress_key_frames": [{"progress": 1, "time": 3}],
        "rotation_key_frames": [{"rotation": [0, 90, 0], "time": 0}]}]}}),
        ),
    ];
    let mut all = CameraDocuments::default();
    for (folder, file, document) in &documents {
        all.add("p", folder, file, document, |_| Ok(())).unwrap();
    }
    let mut problems = Vec::new();
    let cameras = all.compile(&mut problems).unwrap();
    assert_eq!(problems, Vec::<String>::new());
    let mut replay = Replay::new();
    replay.h.world().insert_resource(cameras);
    replay
}

/// The client reports `preset`; what it is told of aim assist.
fn reports(
    replay: &mut Replay,
    preset: &str,
    set: bool,
    allow: bool,
) -> Vec<CameraAimAssistPacket> {
    use EnumsClientCameraAimAssistPacketAction as Action;
    let report = ClientCameraAimAssistPacket {
        camera_preset_id: preset.into(),
        action: if set {
            Action::Setfromcamerapreset
        } else {
            Action::Clear
        },
        allowaimassist: allow,
    };
    let player = replay.player;
    replay.h.sent(player);
    camera_reported(replay.h.world(), player, &report);
    aims(replay.h.sent(player))
}

fn aims(sent: Vec<McpePacketData>) -> Vec<CameraAimAssistPacket> {
    sent.into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::CameraAimAssistPacket(packet) => Some(packet),
            _ => None,
        })
        .collect()
}

fn own() -> CameraAimAssistPacket {
    aim_packet(&AimSettings {
        preset: "aim:own".into(),
        angle: [15.0, 20.0],
        distance: 4.0,
        by_distance: true,
    })
}

#[test]
fn aim_assist_is_set_for_a_client_whose_camera_allows_it() {
    let mut replay = replay();
    let set = "/aimassist @s set 60 20 12 distance aim:own";
    let key = |output: &CommandOutput| output.messages[0].key.clone();
    let (output, sent) = replay.run(set);
    assert_eq!(key(&output), "commands.aimassist.unsupportedCameraType");
    assert!(aims(sent).is_empty());

    // First person has none, whatever the client says.
    for (preset, allow) in [("minecraft:first_person", true), ("minecraft:free", false)] {
        assert!(reports(&mut replay, preset, true, allow).is_empty());
        let (output, _) = replay.run(set);
        assert_eq!(
            key(&output),
            "commands.aimassist.unsupportedCameraType",
            "{preset}"
        );
    }

    assert!(reports(&mut replay, "minecraft:third_person", true, true).is_empty());
    let (output, sent) = replay.run(set);
    assert_eq!(key(&output), "commands.aimassist.success");
    let settings = AimSettings {
        preset: "aim:own".into(),
        angle: [60.0, 20.0],
        distance: 12.0,
        by_distance: true,
    };
    assert_eq!(aims(sent), [aim_packet(&settings)]);
    // Back in first person it is taken away, and comes back with the camera.
    assert_eq!(reports(&mut replay, "", false, false), [aim_cleared()]);
    assert_eq!(
        reports(&mut replay, "minecraft:free", true, true),
        [aim_packet(&settings)]
    );

    let (_, sent) = replay.run("/aimassist @s clear");
    assert_eq!(aims(sent), [aim_cleared()]);
    assert!(reports(&mut replay, "minecraft:free", true, true).is_empty());
    let (_, sent) = replay.run("/aimassist @s set");
    assert_eq!(aims(sent), [aim_packet(&AimSettings::default())]);
}

#[test]
fn a_cameras_own_aim_assist_counts_while_it_is_used() {
    let mut replay = replay();
    assert_eq!(reports(&mut replay, "ours:aiming", true, true), [own()]);
    // Said again it is no news, and the command waits for its turn.
    assert!(reports(&mut replay, "ours:aiming", true, true).is_empty());
    let (_, sent) = replay.run("/aimassist @s set");
    assert!(aims(sent).is_empty());
    let set = aim_packet(&AimSettings::default());
    assert_eq!(reports(&mut replay, "ours:drone", true, true), [set]);
    assert_eq!(reports(&mut replay, "ours:aiming", true, true), [own()]);
    assert_eq!(reports(&mut replay, "", false, false), [aim_cleared()]);
}

/// A client gets only what a preset of the server has.
#[test]
fn a_camera_nobody_has_gives_no_aim_assist() {
    let mut replay = replay();
    let long = "x".repeat(100_000);
    for preset in ["ours:none", "", &long] {
        assert!(reports(&mut replay, preset, true, true).is_empty());
    }
}

#[test]
fn a_spline_of_a_pack_plays_on_a_free_camera() {
    let mut replay = replay();
    let play = "/camera @s play_spline ours:path";
    let splines = |sent: Vec<McpePacketData>| -> Vec<_> {
        sent.into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::CameraInstructionPacket(packet) => packet.camera_instruction.spline,
                _ => None,
            })
            .collect()
    };
    replay.run("/camera @s set ours:aiming");
    let (output, sent) = replay.run(play);
    assert_eq!(output.messages[0].key, "commands.generic.wrongTargetCamera");
    assert!(splines(sent).is_empty());

    // One that comes from the free camera is one.
    for camera in ["minecraft:free", "ours:drone"] {
        replay.run(&format!("/camera @s set {camera}"));
        let (output, sent) = replay.run(play);
        assert!(output.is_success(), "{camera}: {output:?}");
        let [spline] = &splines(sent)[..] else {
            panic!("{camera}: one spline");
        };
        assert_eq!(&*spline.spline_identifier, "ours:path");
        assert!(spline.load_from_json);
        // Nothing but the name, as on BDS.
        assert_eq!((spline.total_time, spline.curve.len()), (0.0, 0));
    }
    // One nobody has is played all the same, one without a namespace is not.
    let (output, _) = replay.run("/camera @s play_spline ours:other");
    assert_eq!(output.messages[0].key, "commands.camera.success");
    let (output, _) = replay.run("/camera @s play_spline path");
    assert_eq!(output.messages[0].key, "commands.camera.invalid");
}
