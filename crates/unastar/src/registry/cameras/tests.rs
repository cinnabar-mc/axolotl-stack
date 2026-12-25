//! BDS's own documents make the packets BDS sends, and a pack's lie over them.

use serde_json::json;

use super::*;

/// The documents under `cameras` and `aim_assist` of BDS 1.26.51's vanilla pack.
fn of_bds() -> Vec<(&'static str, &'static str, Value)> {
    let preset = |version: &str, body: Value| json!({"format_version": version, "minecraft:camera_preset": body});
    let logs = [
        "oak", "birch", "spruce", "jungle", "acacia", "dark_oak", "mangrove", "cherry",
    ];
    let logs: Map<String, Value> = logs
        .map(|wood| (format!("minecraft:{wood}_log"), json!(60)))
        .into_iter()
        .collect();
    let boats = ["boat", "chest_boat"].map(|boat| {
        let woods = [
            "oak", "birch", "spruce", "jungle", "acacia", "dark_oak", "mangrove", "cherry",
        ];
        let boats = woods.map(|wood| format!("minecraft:{wood}_{boat}"));
        let raft = boat.replace("boat", "raft");
        boats
            .into_iter()
            .chain([format!("minecraft:bamboo_{raft}")])
            .collect::<Vec<_>>()
    });
    let liquids: Vec<String> = ["minecraft:bucket".to_owned()]
        .into_iter()
        .chain(boats.concat())
        .collect();
    vec![
        (
            "cameras",
            "presets/first_person.json",
            preset(
                "1.19.50",
                json!({
            "identifier": "minecraft:first_person"}),
            ),
        ),
        (
            "cameras",
            "presets/fixed_boom.json",
            preset(
                "1.21.0",
                json!({
            "identifier": "minecraft:fixed_boom", "view_offset": [0.0, 0.0],
            "entity_offset": [0.0, 0.0, 0.0]}),
            ),
        ),
        (
            "cameras",
            "presets/follow_orbit.json",
            preset(
                "1.21.90",
                json!({
            "identifier": "minecraft:follow_orbit", "view_offset": [0.0, 0.0],
            "entity_offset": [0.0, 0.0, 0.0], "radius": 10}),
            ),
        ),
        (
            "cameras",
            "presets/free.json",
            preset(
                "1.19.50",
                json!({
            "identifier": "minecraft:free", "pos_x": 0, "pos_y": 0, "pos_z": 0,
            "rot_x": 0, "rot_y": 0}),
            ),
        ),
        (
            "cameras",
            "presets/third_person.json",
            preset(
                "1.19.50",
                json!({
            "identifier": "minecraft:third_person"}),
            ),
        ),
        (
            "cameras",
            "presets/third_person_front.json",
            preset(
                "1.19.50",
                json!({
            "identifier": "minecraft:third_person_front"}),
            ),
        ),
        (
            "aim_assist",
            "categories/categories.json",
            json!({
            "format_version": "1.21.50", "minecraft:aim_assist_categories": {"categories": [
                {"name": "minecraft:bucket", "priorities": {
                    "entity_default": 30, "block_default": 30,
                    "blocks": {"minecraft:cauldron": 60, "minecraft:water": 60,
                        "minecraft:lava": 60}}},
                {"name": "minecraft:empty_hand", "priorities": {
                    "entity_default": 30, "block_default": 30, "blocks": logs}},
                {"name": "minecraft:default", "priorities": {
                    "blocks": {"minecraft:lever": 60, "minecraft:oak_button": 60,
                        "minecraft:birch_button": 60, "minecraft:spruce_button": 60,
                        "minecraft:dark_oak_button": 60}}}]}}),
        ),
        (
            "aim_assist",
            "presets/aim_assist_preset.json",
            json!({
            "format_version": "1.21.120", "minecraft:aim_assist_preset": {
                "identifier": "minecraft:aim_assist_default",
                "item_settings": {"minecraft:bucket": "minecraft:bucket"},
                "default_item_settings": "minecraft:default",
                "hand_settings": "minecraft:empty_hand",
                "exclusion_settings": {"blocks": ["minecraft:bedrock"],
                    "entities": ["minecraft:arrow"]},
                "liquid_targeting_list": liquids}}),
        ),
    ]
}

fn read(documents: &[(&str, &str, Value)]) -> (CameraDocuments, Vec<Result<Vec<String>, String>>) {
    let mut all = CameraDocuments::default();
    let said = documents
        .iter()
        .map(|(folder, file, document)| {
            let origin = format!("p/{folder}/{file}");
            all.add(&origin, folder, file, document, |_| Ok(()))
        })
        .collect();
    (all, said)
}

fn compiled(documents: &[(&str, &str, Value)]) -> (Cameras, Vec<String>) {
    let (all, said) = read(documents);
    for said in said {
        assert_eq!(said, Ok(Vec::new()));
    }
    let mut problems = Vec::new();
    let cameras = all.compile(&mut problems).unwrap();
    (cameras, problems)
}

/// Each document of BDS makes what BDS 1.26.51 sends of it in the join. The order
/// inside a table is a hash's there.
#[test]
fn bds_documents_make_the_packets_bds_sends() {
    let documents = of_bds();
    let (mut all, said) = read(&documents);
    assert!(said.iter().all(|said| *said == Ok(Vec::new())), "{said:?}");
    let presets = join_data::camera_presets().camera_presets.presets;
    assert_eq!(all.presets.len(), presets.len());
    for preset in presets {
        assert_eq!(all.presets[&*preset.name].1, preset);
    }
    let sent = join_data::camera_aim_assist_presets();
    assert_eq!(all.categories.len(), sent.camera_aim_assist_presets.len());
    for mut category in sent.camera_aim_assist_presets {
        let ours = all.categories.get_mut(&*category.name).unwrap();
        for table in [&mut category.priorities, &mut ours.priorities] {
            table.blocks.sort_by_key(|block| block.key.to_string());
        }
        assert_eq!(*ours, category);
    }
    assert_eq!(all.aim_presets.len(), 1);
    for mut preset in sent.camera_aim_assist_categories {
        let ours = all.aim_presets.get_mut(&*preset.identifier).unwrap();
        preset
            .liquid_targeting_list
            .sort_by_key(|item| item.to_string());
        ours.liquid_targeting_list
            .sort_by_key(|item| item.to_string());
        assert_eq!(*ours, preset);
    }
}

fn orbit(identifier: &str, inherit_from: &str, aim: Value) -> Value {
    let mut body = json!({"identifier": identifier, "inherit_from": inherit_from});
    if !aim.is_null() {
        body["aim_assist"] = aim;
    }
    json!({"format_version": "1.21.90", "minecraft:camera_preset": body})
}

#[test]
fn a_packs_cameras_come_after_those_of_the_game() {
    let aim = json!({"preset": "minecraft:aim_assist_default", "target_mode": "distance",
        "angle": [20, 25], "distance": 8});
    let (cameras, problems) = compiled(&[
        (
            "cameras",
            "presets/b.json",
            orbit("ours:b", "ours:a", Value::Null),
        ),
        (
            "cameras",
            "presets/a.json",
            orbit("ours:a", "minecraft:follow_orbit", aim),
        ),
        (
            "cameras",
            "presets/c.json",
            orbit("ours:c", "minecraft:free", json!({})),
        ),
        (
            "cameras",
            "presets/d.json",
            orbit("ours:d", "ours:e", Value::Null),
        ),
        (
            "cameras",
            "presets/e.json",
            orbit("ours:e", "ours:d", Value::Null),
        ),
        (
            "cameras",
            "presets/f.json",
            orbit("ours:f", "minecraft:free", json!({"preset": "no:one"})),
        ),
    ]);
    // A ring comes from no camera of the game.
    assert_eq!(problems.len(), 3, "{problems:?}");
    assert!(problems[0].contains("p/cameras/presets/d.json"));
    assert!(problems[1].contains("p/cameras/presets/e.json"));
    assert!(problems[2].contains("ours:f names an unknown aim assist"));
    let place = |name: &str| cameras.preset(name);
    assert_eq!(place("minecraft:free"), Some(FREE));
    assert_eq!(
        [place("ours:a"), place("ours:b"), place("ours:c")],
        [Some(6), Some(7), Some(8)]
    );
    assert_eq!(place("ours:d"), None);
    assert_eq!(
        (cameras.root(6), cameras.root(7)),
        (Some(FOLLOW_ORBIT), Some(FOLLOW_ORBIT))
    );
    let own = AimSettings {
        angle: [20.0, 25.0],
        distance: 8.0,
        by_distance: true,
        ..AimSettings::default()
    };
    assert_eq!((cameras.aim(6), cameras.aim(7)), (Some(&own), Some(&own)));
    assert_eq!(cameras.aim(8), Some(&AimSettings::default()));
    assert_eq!((cameras.aim(FREE), cameras.aim(9)), (None, None));
}

fn path(name: &str) -> Value {
    json!({"format_version": "1.26.0", "minecraft:camera_custom_splines": {"splines": [{
        "name": name, "total_time": 6, "spline_type": "linear",
        "control_points": [{"position": [0, 70, 0]}, {"position": [10, 75, 0]},
            {"position": [20, 70, 5.5]}],
        "progress_key_frames": [{"progress": 0, "time": 0},
            {"progress": 1, "time": 6, "easing": "in_out_sine"}],
        "rotation_key_frames": [{"rotation": [10, 90, 0], "time": 0}]}]}})
}

#[test]
fn a_spline_is_sent_as_its_document_says() {
    let (cameras, problems) = compiled(&[("cameras", "splines/a.json", path("ours:path"))]);
    assert_eq!(problems, Vec::<String>::new());
    let spline = cameras.spline("ours:path").unwrap();
    assert_eq!((spline.total_time, &*spline.spline_type), (6.0, "linear"));
    assert_eq!(spline.control_points[2].position, vec3([20.0, 70.0, 5.5]));
    assert_eq!(
        spline.progress_key_frames[1].easing.as_deref(),
        Some("in_out_sine")
    );
    assert_eq!(
        spline.rotation_key_frames[0].rotation,
        vec3([10.0, 90.0, 0.0])
    );
    let (_, _, sent) = cameras.join_packets();
    assert_eq!(sent.camera_data_splines, std::slice::from_ref(spline));
    let vanilla = Cameras::vanilla();
    assert!(vanilla.join_packets().2.camera_data_splines.is_empty());
}

#[test]
fn documents_a_client_could_not_use_are_refused() {
    let with = |field: &str, value: Value| {
        let mut spline = path("ours:path");
        spline["minecraft:camera_custom_splines"]["splines"][0][field] = value;
        ("cameras", "splines/a.json", spline)
    };
    let aim = |aim: Value| {
        let preset = orbit("ours:a", "minecraft:free", aim);
        ("cameras", "presets/a.json", preset)
    };
    let many: Vec<Value> = (0..=MAX_POINTS)
        .map(|_| json!({"position": [0, 0, 0]}))
        .collect();
    for wrong in [
        with("total_time", json!(1e30)),
        with("total_time", json!(-1)),
        with("spline_type", json!("round")),
        with("control_points", json!([{"position": [0, 0, 0]}])),
        with("control_points", json!([[0, 0, 0], [1, 1, 1]])),
        with("control_points", json!(many)),
        with(
            "control_points",
            json!([{"position": [0, 0]}, {"position": [1, 1]}]),
        ),
        with("progress_key_frames", json!([{"progress": 2, "time": 0}])),
        with(
            "progress_key_frames",
            json!([{"progress": 1, "time": 0, "easing": "none"}]),
        ),
        with("rotation_key_frames", json!([{"time": 0}])),
        with("rotation_key_frames", Value::Null),
        aim(json!({"distance": 17})),
        aim(json!({"angle": [5, 30]})),
        aim(json!({"target_mode": "luck"})),
        (
            "cameras",
            "presets/a.json",
            json!({"minecraft:camera_preset": {}}),
        ),
        (
            "aim_assist",
            "presets/a.json",
            json!({"minecraft:aim_assist_preset": 3}),
        ),
        (
            "aim_assist",
            "categories/a.json",
            json!({"minecraft:aim_assist_categories": {
            "categories": [{"name": "a:b", "priorities": {"blocks": {"c:d": "high"}}}]}}),
        ),
    ] {
        let (all, said) = read(std::slice::from_ref(&wrong));
        assert!(said[0].is_err() && all.is_empty(), "{}", wrong.2);
    }
    // What nobody knows is named, and does not matter.
    let mut odd = path("ours:path");
    odd["minecraft:camera_custom_splines"]["splines"][0]["speed"] = json!(3);
    let (_, said) = read(&[("cameras", "splines/a.json", odd)]);
    assert_eq!(said, [Ok(vec!["speed".to_owned()])]);
}

/// However much packs have, each packet of the join stays small enough to arrive, and
/// what is not in it is named.
#[test]
fn the_packets_of_the_join_stay_small() {
    let mut documents = Vec::new();
    let points: Vec<Value> = (0..MAX_POINTS)
        .map(|at| json!({"position": [at, 0, 0]}))
        .collect();
    let blocks: Map<String, Value> = (0..200)
        .map(|at| (format!("ours:{at}{}", "x".repeat(60)), json!(1)))
        .collect();
    for at in 0..300 {
        let mut long = path(&format!("ours:s{at}"));
        long["minecraft:camera_custom_splines"]["splines"][0]["control_points"] = json!(points);
        documents.push(("cameras", "splines/a.json", long));
        let parent = match at {
            0 => "minecraft:free".to_owned(),
            _ => format!("ours:c{}", at - 1),
        };
        let camera = orbit(&format!("ours:c{at}"), &parent, Value::Null);
        documents.push(("cameras", "presets/a.json", camera));
        documents.push((
            "aim_assist",
            "categories/a.json",
            json!({
            "minecraft:aim_assist_categories": {"categories": [
                {"name": format!("ours:g{at}"), "priorities": {"blocks": blocks}}]}}),
        ));
        documents.push((
            "aim_assist",
            "presets/a.json",
            json!({
            "minecraft:aim_assist_preset": {"identifier": format!("ours:p{at}")}}),
        ));
    }
    let (cameras, problems) = compiled(&documents);
    let (presets, aim, splines) = cameras.join_packets();
    for size in [
        presets.encoded_size(),
        aim.encoded_size(),
        splines.encoded_size(),
    ] {
        assert!(size <= MAX_BYTES, "{size}");
    }
    assert!(aim.camera_aim_assist_presets.len() <= MAX_AIM);
    assert!(aim.camera_aim_assist_categories.len() <= MAX_AIM);
    assert!(!splines.camera_data_splines.is_empty());
    let presets = &presets.camera_presets.presets;
    assert!(presets.len() > PRESETS.len() && presets.len() <= MAX_PRESETS);
    for preset in &presets[PRESETS.len()..] {
        assert!(
            cameras.preset(&preset.inherit_from).is_some(),
            "{}",
            preset.name
        );
    }
    let count = |what: &str| problems.iter().filter(|line| line.contains(what)).count();
    assert_eq!(
        count("camera spline "),
        300 - splines.camera_data_splines.len()
    );
    assert_eq!(count(": camera "), 300 + PRESETS.len() - presets.len());
    assert!(count("aim assist category ") > 0 && count("aim assist preset ") > 0);
}

#[test]
fn a_document_in_a_folder_nobody_reads_is_named() {
    for (folder, file) in [
        ("cameras", "x.json"),
        ("cameras", "spline/x.json"),
        ("camera", "presets/x.json"),
        ("camera", "splines/x.json"),
        ("aim_assist", "x.json"),
    ] {
        let (_, said) = read(&[(folder, file, path("ours:path"))]);
        let said = said[0].as_ref().unwrap_err();
        assert!(said.contains("cameras/splines"), "{file}");
    }
}
