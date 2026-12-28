//! The hidden commands against `testdata/bds-hidden-commands.json`: what BDS 1.26.71
//! answered in two runs of `tools/bds-sweep/hidden_commands.py`.

use super::MAX_TARGETS;
use crate::command::exec::evidence::console_records;
use crate::command::exec::test_support::Harness;
use crate::command::hidden::HIDDEN;
use crate::command::{CommandOutput, CommandSource, execute};
use crate::entity::components::PlayerUuid;
use crate::entity::components::transform::{Position, Rotation};
use crate::protection::{Protection, Tier};
use crate::server::game::ServerConfigResource;
use crate::server::game::blocks::block_at;
use crate::server::game::commands::run_player_request;
use crate::world::chunk::blocks::AIR;
use bevy_ecs::prelude::{Entity, With};
use glam::{DVec3, IVec3};
use jolyne::valentine::types::CommandOriginData;
use jolyne::valentine::{CommandRequestPacket, McpePacketData};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Recording {
    unknown: Vec<String>,
    cases: Vec<Case>,
}

/// One line somebody typed, and BDS's answer.
#[derive(Deserialize)]
struct Case {
    state: String,
    who: String,
    line: String,
    /// The block of a `top` case.
    #[serde(default)]
    block: String,
    /// What a player was sent, if anything.
    #[serde(default)]
    answer: Option<Answer>,
    /// What the request said about itself, where that was not a player's ordinary one: its
    /// origin, and whether it had an id (`given`, `empty`) and was internal.
    #[serde(default = "player", rename = "type")]
    origin: String,
    #[serde(default)]
    request: String,
    #[serde(default)]
    internal: bool,
    /// The records on the console: `I` or `E`, and the text.
    #[serde(default)]
    console: Vec<String>,
}

fn player() -> String {
    "player".into()
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Answer {
    #[serde(rename = "type")]
    kind: String,
    count: u32,
    messages: Vec<Message>,
    data: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Message {
    key: String,
    success: bool,
    params: Vec<String>,
}

fn recording() -> &'static Recording {
    static RECORDING: LazyLock<Recording> = LazyLock::new(|| {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/command/exec/testdata/bds-hidden-commands.json"
        );
        serde_json::from_str(&std::fs::read_to_string(path).expect("the recording"))
            .expect("the recording's JSON")
    });
    &RECORDING
}

/// The players of the recording: name, feet, yaw, whether it is an operator.
const PLAYERS: [(&str, [f64; 3], f32, bool); 7] = [
    ("HcOp", [2.5, -60.0, 2.5], 0.0, true),
    ("HcMember", [3.5, -60.0, 3.5], 90.0, false),
    ("HcVisitor", [4.5, -60.0, 4.5], 0.0, false),
    ("HcKit", [5.5, -60.0, 5.5], -45.0, false),
    ("HcAsker", [6.5, -60.0, 6.5], 0.0, false),
    ("HcAskingOp", [7.5, -60.0, 7.5], 0.0, true),
    ("HcAskingVisitor", [8.5, -60.0, 8.5], 0.0, false),
];

struct Scene {
    h: Harness,
    players: HashMap<&'static str, Entity>,
}

impl Scene {
    fn new() -> Self {
        let mut h = Harness::new();
        let mut players = HashMap::new();
        for (n, (name, feet, yaw, operator)) in PLAYERS.into_iter().enumerate() {
            let player = h.player_at(name, operator, DVec3::from(feet));
            let uuid = format!("7c0ffee0-5eed-4a11-9d00-{n:012x}");
            h.world().entity_mut(player).insert((
                PlayerUuid(uuid.parse().expect("a UUID")),
                Rotation {
                    yaw,
                    ..Default::default()
                },
            ));
            players.insert(name, player);
        }
        Self { h, players }
    }

    fn console(&mut self, line: &str) -> CommandOutput {
        execute(self.h.world(), CommandSource::server(), line)
    }

    /// The whole answer `who` is sent for an ordinary request.
    fn typed(&mut self, who: &str, line: &str) -> Option<Answer> {
        self.request(who, line, "player", "req-1", false)
    }

    /// The whole answer `who` is sent for a request of this origin and id.
    fn request(
        &mut self,
        who: &str,
        line: &str,
        origin: &str,
        id: &str,
        internal: bool,
    ) -> Option<Answer> {
        let player = self.players[who];
        self.h.sent(player);
        let request = CommandRequestPacket {
            command: format!("/{line}").into(),
            origin: CommandOriginData {
                type_: origin.into(),
                request_id: id.into(),
                ..Default::default()
            },
            is_internal: internal,
            version: "latest".into(),
        };
        run_player_request(self.h.world(), player, request);
        self.h.sent(player).into_iter().find_map(|packet| {
            let McpePacketData::CommandOutputPacket(packet) = packet else {
                return None;
            };
            assert_eq!(*packet.origin_data.type_, origin.to_ascii_lowercase());
            // A player's request id is not repeated.
            let repeated = if origin == "player" { "" } else { id };
            assert_eq!(&*packet.origin_data.request_id, repeated);
            Some(Answer {
                kind: packet.output.output_type.to_string(),
                count: packet.output.success_count,
                messages: packet
                    .output
                    .output_messages
                    .iter()
                    .map(|message| Message {
                        key: message.message_id.to_string(),
                        success: message.successful,
                        params: message.parameters.iter().map(|p| p.to_string()).collect(),
                    })
                    .collect(),
                data: packet.output.data_set.as_ref().map(|data| data.to_string()),
            })
        })
    }
}

/// Every request a player made of a hidden command, whatever the server's settings and the
/// origin it claimed: the whole packet.
#[test]
fn players_are_answered_like_bds() {
    let mut scene = Scene::new();
    let mut compared = HashMap::<&str, usize>::new();
    let mut wrong = Vec::new();
    for (state, lines) in [
        ("cheats", &[][..]),
        ("origins", &[]),
        ("selectors", &[]),
        (
            "feedback off",
            &[
                "gamerule sendcommandfeedback false",
                "gamerule commandblockoutput false",
            ],
        ),
        (
            "no cheats",
            &[
                "gamerule sendcommandfeedback true",
                "changesetting allow-cheats false",
            ],
        ),
        ("origins, no cheats", &[]),
    ] {
        for line in lines {
            assert!(scene.console(line).is_success(), "{line}");
        }
        let cases = recording().cases.iter().filter(|case| {
            case.who != "console"
                && case.state == state
                && !(case.origin == AUTOMATION && case.request == "given")
                // Tested with `/list` itself, but for feedback that is off:
                // docs/research/differences-found.md.
                && case.line != "list"
                // The recording has a sixth player near, and names them in no fixed order.
                && !(case.who == "HcOp" && case.state == "selectors" && case.line.contains("@a"))
        });
        for case in cases {
            let id = if case.request == "empty" { "" } else { "req-1" };
            let ours = scene.request(&case.who, &case.line, &case.origin, id, case.internal);
            let theirs = &case.answer;
            if &ours != theirs {
                wrong.push(format!(
                    "[{}] {} sent {}, internal {}: {ours:?}, BDS {theirs:?}",
                    case.state, case.who, case.line, case.internal
                ));
            }
            *compared.entry(state).or_default() += 1;
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    for state in [
        "cheats",
        "origins",
        "selectors",
        "feedback off",
        "no cheats",
        "origins, no cheats",
    ] {
        assert!(compared[state] >= 12, "{state}: {}", compared[state]);
    }
}

/// `console` lines of the main session that begin with one of `starts`.
fn console_cases(starts: &[&str]) -> Vec<&'static Case> {
    let found: Vec<_> = recording()
        .cases
        .iter()
        .filter(|case| case.who == "console" && case.state == "cheats")
        .filter(|case| {
            let line = case.line.rsplit("at @s run ").next().expect("a line");
            starts
                .iter()
                .any(|start| line.to_ascii_lowercase().starts_with(start))
        })
        .collect();
    assert!(!found.is_empty());
    found
}

fn printed(output: &CommandOutput) -> Vec<String> {
    console_records(output)
        .into_iter()
        .map(|record| format!("{} {}", &record.level[..1], record.text))
        .collect()
}

/// An armour stand and a cart where BDS had them, and nothing else that has no name.
fn actors(scene: &mut Scene) {
    for line in [
        "summon armor_stand Stand 6 -60 9",
        "summon chest_minecart Cart 10 -60 10",
    ] {
        assert!(scene.console(line).is_success(), "{line}");
    }
}

#[test]
fn the_console_is_answered_like_bds() {
    let mut scene = Scene::new();
    actors(&mut scene);
    let mut compared = 0;
    for case in console_cases(&[
        "codebuilder_actorinfo",
        "clearrealmevents",
        "listd ",
        "agent",
    ]) {
        let (line, theirs) = (&case.line, &case.console);
        // In another dimension, which the harness has not.
        if line.contains("HcFar") {
            continue;
        }
        let ours = scene.console(line);
        // What an agent does for a player is not built.
        if line.contains("agent") && line.contains("as Hc") && !theirs[0].contains("Syntax") {
            assert_eq!(
                ours.messages[0],
                CommandOutput::not_implemented("agent").messages[0]
            );
            continue;
        }
        assert_eq!(&printed(&ours), theirs, "{line}");
        compared += 1;
    }
    assert!(compared > 40, "{compared}");
}

/// `text` with the ids a world draws as the recording has them.
fn settled(text: &str) -> String {
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let (key, value) = line.split_once(" : ").unwrap_or((line, ""));
        let value = match key.trim() {
            "\"id\"" => "<id>,\n",
            "\"uniqueId\"" if !value.contains("7c0ffee0") => "\"<id>\",\n",
            _ => value,
        };
        out.push_str(key);
        if !value.is_empty() {
            out.push_str(" : ");
        }
        out.push_str(value);
    }
    out
}

#[test]
fn querytarget_describes_targets_like_bds() {
    let mut scene = Scene::new();
    actors(&mut scene);
    // The cart had rolled a little by the time it was asked about.
    let rolled = console_cases(&["querytarget @e[type=chest_minecart]"])[0].console[0].clone();
    let at = |axis: &str| -> f64 {
        let (_, rest) = rolled
            .split_once(&format!("\"{axis}\" : "))
            .expect("an axis");
        rest.split([',', '\n']).next().unwrap().parse().unwrap()
    };
    let world = scene.h.world();
    let mut vehicles =
        world.query_filtered::<&mut Position, With<crate::entity::vehicle::Vehicle>>();
    let mut cart = vehicles.single_mut(world).expect("one cart");
    (cart.0.x, cart.0.z) = (at("x"), at("z"));
    let mut described = 0;
    for case in console_cases(&["querytarget"]) {
        // One player is in the Nether, which the harness has not; `@a` has a test of its own.
        if case.line.contains("HcFar") || case.line.ends_with("@a") {
            continue;
        }
        let ours = printed(&scene.console(&case.line));
        let ours: Vec<_> = ours.iter().map(|text| settled(text)).collect();
        assert_eq!(ours, case.console, "{}", case.line);
        described += usize::from(ours[0].contains("position"));
    }
    assert!(described >= 4, "{described}");
}

/// What `/querytarget` printed about each target, sorted. The frame and
/// what stands between two targets must be BDS's.
fn targets(printed: &str) -> Vec<String> {
    let mut targets: Vec<_> = printed
        .strip_prefix("I Target data: [\n   {\n")
        .and_then(|rest| rest.strip_suffix("\n   }\n]\n"))
        .expect("the frame")
        .split("\n   },\n   {\n")
        .map(str::to_owned)
        .collect();
    targets.sort_unstable();
    targets
}

/// `/querytarget @a`: every player of the recording but the one in the Nether, which the
/// harness has not. BDS names them in no fixed order.
#[test]
fn querytarget_lists_every_player_like_bds() {
    let mut scene = Scene::new();
    // Not in the recording's scene, and one that is there and not in ours.
    for name in ["HcAsker", "HcAskingOp", "HcAskingVisitor"] {
        let player = scene.players[name];
        scene.h.world().despawn(player);
    }
    let books = scene
        .h
        .player_at("HcBooks", false, DVec3::new(1.5, -60.0, 14.5));
    let uuid = "7c0ffee0-5eed-4a11-9d00-000000000005";
    scene
        .h
        .world()
        .entity_mut(books)
        .insert(PlayerUuid(uuid.parse().expect("a UUID")));

    let case = console_cases(&["querytarget @a"])
        .into_iter()
        .find(|case| case.line == "querytarget @a")
        .expect("the case");
    let [theirs] = &case.console[..] else {
        panic!("one record: {:?}", case.console);
    };
    let mut theirs = targets(theirs);
    let all = theirs.len();
    theirs.retain(|target| target.contains("\"dimension\" : 0,"));
    assert_eq!((all, theirs.len()), (6, 5));

    let ours = printed(&scene.console(&case.line));
    assert_eq!(ours.len(), 1);
    assert_eq!(targets(&settled(&ours[0])), theirs);
}

#[test]
fn listd_details_every_player_like_bds() {
    let mut scene = Scene::new();
    let theirs = &console_cases(&["listd"])
        .into_iter()
        .find(|case| case.line == "listd")
        .expect("listd")
        .console[0];
    let ours = printed(&scene.console("listd")).remove(0);
    let parts = |text: &str| -> (String, Value, String) {
        let (head, rest) = text.split_once("###* ").expect("details");
        let (json, tail) = rest.split_once('\n').expect("an end");
        let head = head
            .lines()
            .next()
            .unwrap()
            .split_once(' ')
            .unwrap()
            .0
            .into();
        // Compact and in the order of the alphabet, as BDS writes it.
        let value: Value = serde_json::from_str(json).expect("JSON");
        assert_eq!(value.to_string(), json);
        (head, value, tail.into())
    };
    let ((level, ours, end), (their_level, theirs, their_end)) = (parts(&ours), parts(theirs));
    assert_eq!((level, end), (their_level, their_end));
    assert_eq!(ours["command"], theirs["command"]);
    let players = |value: &Value| value["result"].as_array().expect("players").clone();
    assert_eq!(players(&ours).len(), PLAYERS.len());
    for theirs in players(&theirs) {
        // Of the recording's scene, not of ours.
        if theirs["name"] == "HcFar" || theirs["name"] == "HcBooks" {
            continue;
        }
        let ours = players(&ours)
            .into_iter()
            .find(|ours| ours["name"] == theirs["name"]);
        let ours = ours.expect("the same player");
        let keys = |value: &Value| {
            value
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(&ours), keys(&theirs));
        for key in ["name", "pfid", "split-screen-player", "uuid", "xuid"] {
            assert_eq!(ours[key], theirs[key], "{key}");
        }
    }
}

/// An operator's `/tell` to several is one answer that counts them.
#[test]
fn telling_several_players_answers_once_like_bds() {
    let mut scene = Scene::new();
    // Not in the recording's scene.
    for name in ["HcAsker", "HcAskingOp"] {
        let player = scene.players[name];
        scene.h.world().despawn(player);
    }
    let line = "tell @a[r=5] hi";
    let case = recording()
        .cases
        .iter()
        .find(|case| case.who == "HcOp" && case.line == line)
        .expect("the case");
    let mut ours = scene.typed("HcOp", line).expect("an answer");
    let names = &mut ours.messages[0].params[0];
    let mut sorted: Vec<_> = names.split(", ").collect();
    sorted.sort_unstable();
    *names = sorted.join(", ");
    assert_eq!(Some(ours), case.answer);
}

/// Every `gettopsolidblock` of the session `top`: each block standing on the ground with
/// itself as the start, and alone over the void; then two columns of stone.
#[test]
fn gettopsolidblock_finds_what_bds_finds() {
    let mut scene = Scene::new();
    let set = |scene: &mut Scene, line: String| {
        let output = scene.console(&line);
        // Air where air is.
        assert!(
            output.is_success() || line.ends_with("air"),
            "{line}: {output:?}"
        );
    };
    // The flat world's ground in the columns that have it.
    set(&mut scene, "fill 0 -64 0 8 -61 15 stone".into());
    for y in [-60, -59, -58] {
        set(&mut scene, format!("setblock 4 {y} 4 stone"));
    }
    set(&mut scene, "setblock 4 -58 2 stone".into());
    // BDS keeps these where `/setblock` puts them with nothing to hold them; ours fall off
    // at once (docs/research/differences-found.md).
    let unheld = ["ladder", "standing_sign", "lantern"];
    let (mut found, mut wrong) = ([0, 0], Vec::new());
    for case in recording().cases.iter().filter(|case| case.state == "top") {
        // Nothing held BDS's button, which fell off before it was asked about.
        if case.block == "stone_button" {
            continue;
        }
        let place: Vec<i32> = case
            .line
            .rsplit(' ')
            .take(3)
            .map(|n| n.parse().unwrap())
            .collect();
        let (z, y, x) = (place[0], place[1], place[2]);
        let (x, z) = if z < 17 {
            (x % 16, z)
        } else if y == -60 {
            set(&mut scene, format!("setblock 1 -60 1 {}", case.block));
            (1, 1)
        } else {
            set(&mut scene, format!("setblock 12 -62 12 {}", case.block));
            (12, 12)
        };
        let ours = printed(&scene.console(&format!(
            "execute as HcKit at @s run gettopsolidblock {x} {y} {z}"
        )));
        if ours != case.console {
            let put = IVec3::new(x, if y == -60 { -60 } else { -62 }, z);
            let left = block_at(scene.h.world(), (put.x, put.y, put.z));
            if !(unheld.contains(&case.block.as_str()) && left == Some(*AIR)) {
                wrong.push(format!("{} at {x} {y} {z}: {ours:?}", case.block));
            }
            continue;
        }
        found[usize::from(ours.is_empty())] += 1;
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(found[0] > 60 && found[1] > 25, "{found:?}");
}

/// In the main session: from where nothing is, from below and above the world, relative to
/// the actor, and for the console itself.
#[test]
fn gettopsolidblock_wants_an_actor_and_a_loaded_place() {
    let mut scene = Scene::new();
    actors(&mut scene);
    for line in [
        "fill 0 -64 0 15 -61 15 stone",
        "setblock 12 -60 12 stone",
        "setblock 13 -60 12 water",
        "setblock 14 -60 12 oak_fence",
        "setblock 15 -58 12 glass",
        "setblock 12 -60 14 short_grass",
        "setblock 13 -60 14 oak_leaves",
    ] {
        assert!(scene.console(line).is_success(), "{line}");
    }
    let (mut compared, mut wrong) = (0, Vec::new());
    for case in console_cases(&["gettopsolidblock"]) {
        if case.line.contains("HcFar") {
            continue;
        }
        let ours = printed(&scene.console(&case.line));
        if ours != case.console {
            wrong.push(format!("{}: {ours:?}, BDS {:?}", case.line, case.console));
        }
        compared += 1;
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(compared > 30, "{compared}");
}

/// No tier and no level a player can have opens one of them, nor does running it as
/// somebody else. The refusal says nothing about the player asked for.
#[test]
fn no_tier_opens_them_to_a_player() {
    for tier in Tier::ALL {
        let mut scene = Scene::new();
        let world = scene.h.world();
        world.resource_mut::<ServerConfigResource>().0.protection = Protection::of_tier(tier);
        for who in ["HcVisitor", "HcMember", "HcOp"] {
            for (line, name) in [
                (
                    "codebuilder_actorinfo inventory HcKit",
                    "codebuilder_actorinfo",
                ),
                ("querytarget HcKit", "querytarget"),
                ("querytarget Nobody", "querytarget"),
                ("listd", "listd"),
                ("gettopsolidblock 1 64 1", "gettopsolidblock"),
                ("agent create", "agent"),
                ("clearrealmevents", "clearrealmevents"),
            ] {
                let refusal = Message {
                    key: "commands.generic.error.permissions".into(),
                    success: false,
                    params: vec![name.into()],
                };
                let answer = scene.typed(who, line).expect("an answer");
                assert_eq!(
                    answer.messages,
                    std::slice::from_ref(&refusal),
                    "{tier:?}: {who} typed {line}"
                );
                assert_eq!((answer.count, answer.data), (0, None));
                if who == "HcOp" {
                    let line = format!("execute as HcKit at @s run {line}");
                    let answer = scene.typed(who, &line).expect("an answer");
                    assert_eq!(answer.messages[0], refusal, "{tier:?}: {line}");
                    assert_eq!(answer.count, 0);
                }
            }
        }
        assert!(scene.console("querytarget HcKit").is_success());
    }
}

const AUTOMATION: &str = "automationplayer";

/// BDS answers a program with what any player carries, whoever sends the request, cheats or
/// not, if only the request has an id. Nobody gets that here, whatever the server's settings:
/// each such request of the recording is answered like the ones without an id.
#[test]
fn no_setting_lets_a_program_ask() {
    let asked: Vec<&Case> = recording()
        .cases
        .iter()
        .filter(|case| case.origin == AUTOMATION && !case.internal)
        .collect();
    let refusal = asked
        .iter()
        .find(|case| case.request == "empty")
        .and_then(|case| case.answer.clone())
        .expect("BDS's refusal");
    assert_eq!(refusal.messages[0].key, "commands.generic.invalidOrigin");
    let given: Vec<_> = asked
        .into_iter()
        .filter(|case| case.request == "given")
        .collect();
    for (state, who) in [
        ("origins", "HcAsker"),
        ("origins", "HcAskingVisitor"),
        ("origins", "HcAskingOp"),
        ("origins, no cheats", "HcAskingVisitor"),
    ] {
        let leaked = given.iter().any(|case| {
            (case.state.as_str(), case.who.as_str()) == (state, who)
                && case.line == "codebuilder_actorinfo inventory HcKit"
                && case
                    .answer
                    .as_ref()
                    .and_then(|answer| answer.data.as_deref())
                    .is_some_and(|data| data.contains("diamond_sword"))
        });
        assert!(leaked, "BDS tells {who} in {state}");
    }
    let tiers = Tier::ALL.map(Protection::of_tier);
    for protection in tiers.into_iter().chain([Protection::loosest()]) {
        for cheats in [true, false] {
            let mut scene = Scene::new();
            scene
                .h
                .world()
                .resource_mut::<ServerConfigResource>()
                .0
                .protection = protection;
            let setting = format!("changesetting allow-cheats {cheats}");
            assert!(scene.console(&setting).is_success());
            for case in &given {
                if !scene.players.contains_key(case.who.as_str()) {
                    continue;
                }
                for origin in [AUTOMATION, "AutomationPlayer"] {
                    let ours = scene.request(&case.who, &case.line, origin, "req-1", false);
                    assert_eq!(
                        ours.as_ref(),
                        Some(&refusal),
                        "{protection:?}, cheats {cheats}: {} asked {}",
                        case.who,
                        case.line
                    );
                }
            }
        }
    }
}

/// An internal request is answered with nothing whether it ran or not, so only the world
/// tells: an operator's changes no block with a program's origin, and does with a player's.
#[test]
fn an_internal_request_of_a_program_changes_nothing() {
    for tier in Tier::ALL {
        let mut scene = Scene::new();
        scene
            .h
            .world()
            .resource_mut::<ServerConfigResource>()
            .0
            .protection = Protection::of_tier(tier);
        assert!(
            scene
                .console("changesetting allow-cheats true")
                .is_success()
        );
        let line = "setblock 1 -40 1 stone";
        let block = |scene: &mut Scene| block_at(scene.h.world(), (1, -40, 1));
        assert_eq!(block(&mut scene), Some(*AIR));
        for origin in [AUTOMATION, "AutomationPlayer"] {
            for id in ["req-1", ""] {
                let answer = scene.request("HcOp", line, origin, id, true);
                assert_eq!(answer, None, "{tier:?}: {origin}, id {id:?}");
                assert_eq!(
                    block(&mut scene),
                    Some(*AIR),
                    "{tier:?}: {origin}, id {id:?}"
                );
            }
        }
        assert_eq!(scene.request("HcOp", line, "player", "req-1", true), None);
        assert_ne!(block(&mut scene), Some(*AIR), "{tier:?}: a player's own");
    }
}

/// `/querytarget` describes a bounded number of targets.
#[test]
fn a_crowd_is_not_described() {
    let mut scene = Scene::new();
    let summon = |scene: &mut Scene, count: usize| {
        for _ in 0..count {
            assert!(scene.console("summon armor_stand 6 -60 9").is_success());
        }
    };
    summon(&mut scene, MAX_TARGETS);
    let line = "querytarget @e[type=armor_stand]";
    let output = scene.console(line);
    assert!(output.is_success());
    assert!(output.messages[0].params[0].len() < MAX_TARGETS * 300);
    summon(&mut scene, 1);
    let output = scene.console(line);
    assert_eq!(output.messages[0].key, "commands.generic.tooManyTargets");
}

/// The six are all BDS has: it knows none of the other names public lists have.
#[test]
fn no_other_name_is_a_command() {
    let mut scene = Scene::new();
    let mut names: Vec<_> = HIDDEN.iter().map(|command| command.name.as_str()).collect();
    names.sort_unstable();
    let list = unastar_data::commands::vanilla().enum_named("CommandName");
    for name in &names {
        assert!(
            list.expect("the names")
                .values
                .iter()
                .any(|known| known == name)
        );
    }
    assert!(recording().unknown.len() > 90);
    for name in &recording().unknown {
        assert!(!names.contains(&name.as_str()), "{name}");
        let output = scene.console(name);
        assert_eq!(output.messages[0].key, "commands.generic.unknown", "{name}");
    }
}
