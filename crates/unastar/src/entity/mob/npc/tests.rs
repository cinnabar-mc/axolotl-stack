//! Dialogue files, the actions' JSON and an NPC's saved record. What a client
//! may do is in `server::game::privilege_tests::npc`, the actor itself in
//! `entity::mob::tests::npc`.

use std::path::Path;

use super::actions::{ActionsError, MAX_ACTIONS_BYTES, Trigger};
use super::scenes::{DialogueScenes, SceneError};
use super::*;

const ONE_BUTTON: &str = r#"[{"button_name":"Go","data":[{"cmd_line":"say hi","cmd_ver":3},{"cmd_line":"say ho","cmd_ver":3}],"mode":0,"text":"say hi\nsay ho","type":1}]"#;

fn scene_file(tag: &str, text: &str) -> String {
    format!(
        r#"{{"format_version": "1.17", "minecraft:npc_dialogue": {{"scenes": [
            {{"scene_tag": "{tag}", "text": "{text}"}}]}}}}"#
    )
}

fn write(root: &Path, file: &str, text: &str) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Every `dialogue` directory with its subdirectories, comments and byte order
/// marks included. Of two scenes with one tag the later pack's counts, and a
/// broken file costs only itself.
#[test]
fn scenes_are_read_from_every_pack() {
    let packs = tempfile::tempdir().unwrap();
    let root = packs.path();
    write(root, "a/dialogue/one.json", &scene_file("one", "first"));
    write(root, "a/dialogue/shared.json", &scene_file("shared", "a"));
    let marked = format!("\u{feff}// lead\n{}/* end */", scene_file("deep", "marked"));
    write(root, "a/dialogue/shop/deep.json", &marked);
    write(root, "a/dialogue/broken.json", "{");
    write(root, "a/dialogue/notes.txt", &scene_file("text", ""));
    write(root, "a/functions/f.json", &scene_file("elsewhere", ""));
    write(root, "b/dialogue/shared.json", &scene_file("shared", "b"));
    let scenes = DialogueScenes::load(root);
    let text = |tag: &str| scenes.get(tag).map(|scene| scene.text.clone());
    assert_eq!(text("one").as_deref(), Some("first"));
    assert_eq!(text("deep").as_deref(), Some("marked"));
    assert_eq!(text("shared").as_deref(), Some("b"));
    assert_eq!(text("text"), None);
    assert_eq!(text("elsewhere"), None);
    assert!(
        DialogueScenes::load(&root.join("none"))
            .get("one")
            .is_none()
    );
}

/// Buttons come before what runs on closing and opening, so that both ways of
/// counting them agree. A file with a scene of seven buttons is refused whole.
#[test]
fn a_scene_lists_its_buttons_first() {
    let file = |buttons: usize| {
        let buttons = vec![r#"{"name": "b", "commands": ["/say b"]}"#; buttons].join(",");
        format!(
            r#"{{"minecraft:npc_dialogue": {{"scenes": [{{"scene_tag": "ok"}}, {{
                "scene_tag": "many", "on_open_commands": ["/say in"],
                "on_close_commands": ["/say out"], "buttons": [{buttons}]}}]}}}}"#
        )
    };
    let mut scenes = DialogueScenes::default();
    let refused = scenes.add("seven", file(7).as_bytes());
    assert!(matches!(
        refused,
        Err(SceneError::Actions { tag, error: ActionsError::TooMany }) if tag == "many"
    ));
    assert!(scenes.get("ok").is_none());
    scenes.add("six", file(6).as_bytes()).unwrap();
    let actions = &scenes.get("many").unwrap().actions;
    assert!((0..6).all(|index| actions.button(index).is_some()));
    assert!((6..=u8::MAX).all(|index| actions.button(index).is_none()));
    let on = |trigger| {
        let lines = actions.on(trigger).map(|command| command.line.as_str());
        lines.collect::<Vec<_>>()
    };
    assert_eq!(on(Trigger::Opening), ["/say in"]);
    assert_eq!(on(Trigger::Closing), ["/say out"]);
}

#[test]
fn actions_are_written_as_they_were_read() {
    let actions: NpcActions = ONE_BUTTON.parse().unwrap();
    assert_eq!(actions.to_string(), ONE_BUTTON);
    assert_eq!(actions.button(0).unwrap().len(), 2);
    assert_eq!("".parse::<NpcActions>().unwrap().to_string(), "");
}

/// What an NPC can be given fits its record, or saving it would fail: a list
/// is written longer than a client may put it, most of all one of lists.
#[test]
fn nothing_too_long_for_a_record_is_taken() {
    let lines = vec![r#"["",1]"#; 4000].join(",");
    let list = format!(r#"[["",[{lines}],0,"",1]]"#);
    assert!(list.len() <= MAX_ACTIONS_BYTES);
    let refused = list.parse::<NpcActions>();
    assert!(matches!(refused, Err(ActionsError::TooLong(_))));
    let mut scenes = DialogueScenes::default();
    let long = scene_file("long", &"x".repeat(70_000));
    let refused = scenes.add("long", long.as_bytes());
    assert!(matches!(refused, Err(SceneError::TooLong)));
}

/// An NPC that was saved with `actions`, and what it is saved with next.
fn reloaded(actions: &str) -> (World, Entity) {
    let mut world = World::new();
    let npc = world.spawn((Npc::default(), EntityMetadata::new())).id();
    let string = |text: &str| NBTTag::String(tag::String(text.to_owned()));
    let record = HashMap::from([
        (NAME.to_owned(), string("Guide")),
        (ACTIONS.to_owned(), string(actions)),
    ]);
    restore(&mut world, npc, &record).unwrap();
    assert_eq!(world.get::<Npc>(npc).unwrap().name, "Guide");
    (world, npc)
}

fn saved_actions(world: &World, npc: Entity) -> String {
    match save(world, npc)
        .into_iter()
        .find(|(name, _)| *name == ACTIONS)
    {
        Some((_, NBTTag::String(text))) => text.0,
        other => panic!("{other:?}"),
    }
}

/// A list a client may give is written longer than it may give it, and still
/// runs once its NPC was saved and loaded.
#[test]
fn a_list_that_grew_when_it_was_saved_still_runs() {
    let line = "x".repeat(20_000);
    let command = format!(r#"{{"cmd_line":"{line}","cmd_ver":3}}"#);
    let given = format!(r#"[{{"button_name":"Go","data":[{command}],"mode":0,"type":1}}]"#);
    assert!(given.len() <= MAX_ACTIONS_BYTES);
    let written = given.parse::<NpcActions>().unwrap().to_string();
    assert!(written.len() > MAX_ACTIONS_BYTES);
    let (world, npc) = reloaded(&written);
    let commands = &world.get::<Npc>(npc).unwrap().actions;
    assert_eq!(commands.button(0).unwrap()[0].line, line);
}

/// Actions over our limits or of a kind we do not run are saved as they were,
/// also after another edit, until the NPC gets others.
#[test]
fn saved_actions_we_cannot_run_are_kept() {
    let long = ONE_BUTTON.replace("say hi", &"x".repeat(MAX_ACTIONS_BYTES));
    let link =
        r#"[{"button_name":"b","data":null,"mode":0,"text":"https://example.com","type":0}]"#;
    let spaced = ONE_BUTTON.replace(',', ", ");
    for saved in [long.as_str(), link, "{", &spaced, ONE_BUTTON, ""] {
        let (mut world, npc) = reloaded(saved);
        assert_eq!(saved_actions(&world, npc), saved);
        edit(&mut world, npc, |npc| npc.text = "Hello".to_owned());
        assert_eq!(saved_actions(&world, npc), saved);
        edit(&mut world, npc, |npc| {
            npc.set_actions(NpcActions::default())
        });
        assert_eq!(saved_actions(&world, npc), "");
    }
}

/// A record keeps more players' scenes than commands may add.
#[test]
fn saved_player_scenes_are_not_cut() {
    let (mut world, npc) = reloaded("");
    let count = MAX_PLAYER_SCENES as i64 + 5;
    let scenes = (0..count).map(|player| (player, "shop".to_owned()));
    world.get_mut::<Npc>(npc).unwrap().player_scenes = scenes.collect();
    let record: HashMap<_, _> = save(&world, npc)
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect();
    let before = world.get::<Npc>(npc).unwrap().clone();
    restore(&mut world, npc, &record).unwrap();
    assert_eq!(world.get::<Npc>(npc), Some(&before));
}
