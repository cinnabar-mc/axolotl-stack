//! The pack `tools/bds-sweep/packs/things` against what BDS 1.26.51 made of it
//! (`unastar-data/data/measured/packs.json`, made by
//! `tools/bds-sweep/pack_tables.py`): the numbers, places and definitions
//! clients are told, and how a block of it is placed.

use std::path::Path;

use unastar_data::blocks::StateValue;

use super::*;
use crate::entity::mob::MobKind;
use crate::server::game::placement::{PlacementInput, turned_by_traits};

/// What BDS answered under `part`.
fn part(part: &str) -> Value {
    let text = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/packs.json"
    ));
    let table: Value = serde_json::from_str(text).expect("a table");
    table[part].clone()
}

fn table() -> Value {
    part("new")
}

/// The pack's documents in the order of their files, as the server reads them.
fn things() -> Pack {
    fn walk(root: &Path, folder: &Path, documents: &mut Vec<PackDocument>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, documents);
            } else if folder != root {
                let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                documents.push((name.replace('\\', "/"), std::fs::read(&path).unwrap()));
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/bds-sweep/packs/things");
    let mut documents = Vec::new();
    walk(&root, &root, &mut documents);
    documents.sort();
    Pack {
        path: "things".into(),
        documents,
    }
}

fn names(list: &Value) -> Vec<String> {
    let list = list.as_array().unwrap().iter();
    list.map(|name| name.as_str().unwrap().to_owned()).collect()
}

fn is(value: Option<StateValue>, expected: &Value) -> bool {
    match value {
        Some(StateValue::Byte(byte)) => expected.as_bool() == Some(byte != 0),
        Some(StateValue::Int(int)) => expected.as_i64() == Some(int.into()),
        Some(StateValue::Str(text)) => expected.as_str() == Some(text),
        None => false,
    }
}

#[test]
fn new_items_and_blocks_are_numbered_and_told_as_bds_does() {
    let bds = table();
    let server = server(Addons::read(vec![things()]));
    let world = server.ecs.world();
    let items = Arc::clone(&world.resource::<ItemRegistryResource>().0);
    let mut ours: Vec<(i32, String)> = items
        .iter()
        .filter(|item| item.identifier().starts_with("things:") && item.network_id() > 0)
        .map(|item| (item.network_id(), item.identifier().to_owned()))
        .collect();
    ours.sort();
    let ours: Vec<String> = ours.into_iter().map(|(_, name)| name).collect();
    // BDS gives them the numbers before its own data-driven items, which move
    // up; ours come after those.
    assert_eq!(ours, [names(&bds["items"]), names(&bds["eggs"])].concat());

    let blocks = blocks_of(&server);
    let told = blocks.to_block_properties();
    for (name, block) in bds["blocks"].as_object().unwrap() {
        let number = items.get_by_name(name).unwrap().network_id();
        assert_eq!(Some(i64::from(number)), block["item"].as_i64(), "{name}");
        let ours = told.iter().find(|told| *told.block_name == **name).unwrap();
        let hex: String = ours
            .block_definition
            .0
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(Some(hex.as_str()), block["definition"].as_str(), "{name}");
    }

    for row in bds["states"].as_array().unwrap() {
        let block = blocks.get_by_name(row[0].as_str().unwrap()).unwrap();
        let states = row[1].as_object().unwrap();
        let state = (block.min_state_id..=block.max_state_id)
            .find(|&state| {
                let mut states = states.iter();
                states.all(|(name, value)| is(block.state_value(state, name), value))
            })
            .unwrap_or_else(|| panic!("{row}"));
        let hash = blocks.network_hash(state).unwrap();
        assert_eq!(Some(u64::from(hash)), row[2].as_u64(), "{row}");
    }
    // What `/setblock` without states placed.
    for (name, first) in [
        ("things:plain", 4_089_821_215),
        ("things:marble", 512_895_076),
        ("things:arrow", 1_158_681_274),
    ] {
        let state = blocks.default_state_id_by_name(name).unwrap();
        assert_eq!(blocks.network_hash(state), Some(first), "{name}");
    }

    for row in bds["placed"].as_array().unwrap() {
        let block = blocks.get_by_name(row[1].as_str().unwrap()).unwrap();
        let input = PlacementInput {
            clicked: glam::IVec3::ZERO,
            face: 1,
            click: glam::DVec3::new(0.5, 1.0, 0.5),
            yaw: row[0].as_f64().unwrap() as f32,
            pitch: 0.0,
            eye: glam::DVec3::new(0.5, 2.62, 0.5),
            sneaking: false,
        };
        let first = block.default_state_id;
        let traits = unastar_data::added::of(first).unwrap().placement;
        let state = turned_by_traits(block, first, &input, traits);
        for (name, value) in row[2].as_object().unwrap() {
            assert!(is(block.state_value(state, name), value), "{row}: {name}");
        }
    }
}

/// Group by group: which of them come in which order, and that they are the last.
#[test]
fn new_items_stand_in_the_creative_menu_as_on_bds() {
    let bds = table();
    let server = server(Addons::read(vec![things()]));
    let world = server.ecs.world();
    let items = Arc::clone(&world.resource::<ItemRegistryResource>().0);
    let creative = &world.resource::<ServerWorldTemplate>().0.creative_content;
    let mut groups: BTreeMap<(String, String), Vec<(String, bool)>> = BTreeMap::new();
    for row in bds["creative"].as_array().unwrap() {
        let text = |place: usize| row[place].as_str().unwrap().to_owned();
        let group = groups.entry((text(1), text(2))).or_default();
        group.push((text(0), row[3].as_bool().unwrap()));
    }
    for ((tab, name), expected) in groups {
        let id = |thing: &str| items.get_by_name(thing).unwrap().network_id();
        let group = creative
            .entries
            .iter()
            .find(|entry| entry.item_instance.id == id(&expected[0].0))
            .expect("in the menu")
            .group_index;
        let told = &creative.groups[group as usize];
        assert_eq!(
            (format!("{:?}", told.creative_category), &*told.name),
            (tab, &*name)
        );
        let members: Vec<i32> = creative
            .entries
            .iter()
            .filter(|entry| entry.group_index == group)
            .map(|entry| entry.item_instance.id)
            .collect();
        let ours: Vec<i32> = expected.iter().map(|(thing, _)| id(thing)).collect();
        assert!(members.ends_with(&ours), "{expected:?}");
        assert!(expected.last().unwrap().1, "the last on BDS too");
    }
}

#[test]
fn new_entities_are_listed_and_equipped_as_on_bds() {
    let bds = table();
    let mut server = server(Addons::read(vec![things()]));
    let world = server.ecs.world_mut();
    let entities = world.resource::<EntityRegistryResource>().0.clone();
    for (name, expected) in bds["actors"].as_object().unwrap() {
        let listed = entities.get_by_name(name).expect("listed");
        assert_eq!(
            Some(i64::from(listed.runtime_id)),
            expected["number"].as_i64(),
            "{name}"
        );
        assert_eq!(
            Some(listed.base_identifier.as_str()),
            expected["bid"].as_str()
        );
        assert_eq!(Some(listed.has_spawn_egg), expected["egg"].as_bool());
        let at = glam::DVec3::new(0.5, 17.0, 0.5);
        let mob = spawn_mob(world, name, at, 0.0, SpawnCause::Spawned).unwrap();
        let kind = &world.get::<MobKind>(mob).unwrap().0;
        let ours: BTreeSet<&str> = kind.attributes.names().iter().map(|name| &**name).collect();
        let theirs = names(&expected["attributes"]);
        let theirs: BTreeSet<String> = theirs
            .iter()
            .map(|name| format!("minecraft:{name}"))
            .collect();
        assert!(ours.iter().copied().eq(theirs.iter()), "{name}: {ours:?}");
    }
}

/// A full block in documents of thirteen format versions: which geometry clients are
/// told, and with which defaults.
#[test]
fn a_blocks_format_version_changes_what_bds_changes() {
    for (version, bds) in part("versions").as_object().unwrap() {
        let block = json!({"format_version": version, "minecraft:block": {
            "description": {"identifier": "ours:block"},
            "components": {
                "minecraft:geometry": "minecraft:geometry.full_block",
                "minecraft:material_instances": {"*": {"texture": "stone"}}}}});
        let addons = Addons::read(vec![pack("p", &[("blocks/a.json", block)])]);
        assert_eq!(addons.problems(), Vec::<String>::new(), "{version}");
        let told = blocks_of(&server(addons)).to_block_properties();
        let told = told.iter().find(|told| *told.block_name == *"ours:block");
        let definition = told.unwrap().block_definition.0.to_vec();
        let after = |key: &[u8]| {
            let at = definition.windows(key.len()).position(|part| part == key);
            definition[at.unwrap() + key.len()]
        };
        let ours = json!([
            after(b"isV1Fullblock") != 0,
            after(b"ignoreGeometryForIsSolid") != 0,
            after(b"packed_bools"),
        ]);
        assert_eq!(&ours, bds, "{version}");
    }
}
