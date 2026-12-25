//! WIT Component Model example. Build with:
//! `cargo build -p example_plugin --target wasm32-wasip2`.
//! Install the target first with `rustup target add wasm32-wasip2`.
//!
//! The registration attribute exports the WIT-generated `Guest` bridge;
//! implement only the typed `Plugin` callbacks needed by this component.

use std::collections::BTreeMap;
use std::sync::Mutex;

use unastar_api::{
    BlockPos, ClientMessage, Color, FormAnswer, LogLevel, Player, Plugin, PropertyValue, Shape,
    ShapeKind, Sound, Vec3, host,
};

struct ExamplePlugin;

const WARP_FORM: &str =
    r#"{"type":"modal","title":"Warp","content":"Go to spawn?","button1":"Go","button2":"Stay"}"#;
/// How often the warp form is shown again to a client that is busy: the chat it
/// was asked for in is still open when the form arrives.
const WARP_TRIES: u32 = 20;
/// The tries left of each warp form that is open, by its id.
static WARPS: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());

fn show_warp(player: &Player, tries: u32) {
    match player.show_form(WARP_FORM) {
        Ok(form_id) => {
            WARPS.lock().unwrap().insert(form_id, tries);
        }
        Err(error) => host::log(LogLevel::Error, &format!("Form refused: {error}")),
    }
}

/// Draws a frame around the block the player stands in, for ten seconds, with a
/// toast and a note. Only this player sees and hears it.
fn mark(player: &Player) -> Result<(), String> {
    let at = player.get_position();
    let whole = Vec3 {
        x: 1.0,
        y: 1.0,
        z: 1.0,
    };
    player.draw_shape(&Shape {
        kind: ShapeKind::Box(whole),
        position: Vec3 {
            x: at.x.floor(),
            y: at.y.floor(),
            z: at.z.floor(),
        },
        rotation: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        scale: 1.0,
        color: Color {
            red: 255,
            green: 170,
            blue: 0,
            alpha: 255,
        },
        lifetime: Some(10.0),
        render_distance: None,
        attached_to: None,
    })?;
    player.play_sound(&Sound {
        name: "note.harp".to_owned(),
        position: at,
        volume: 1.0,
        pitch: 1.0,
    })?;
    player.send_toast("Marked", "The frame goes in ten seconds.")
}

/// Shows this player the nearest cow in its cold coat, whatever it is.
fn cool_a_cow(player: &Player) -> Result<(), String> {
    let near = player.get_near_actors(16.0);
    let cow = near
        .iter()
        .find(|actor| actor.kind == "minecraft:cow")
        .ok_or("no cow within 16 blocks")?;
    let cold = PropertyValue::Choice("cold".to_owned());
    player.override_property(cow.id, "minecraft:climate_variant", &cold)
}

#[unastar_api_macros::plugin]
impl Plugin for ExamplePlugin {
    fn on_load() {
        host::log(LogLevel::Info, "Example plugin loaded!");
    }

    fn on_tick(tick_id: u64) {
        if tick_id.is_multiple_of(100) {
            let count = host::get_player_count();
            host::log(
                LogLevel::Info,
                &format!("Tick {}: {} players online", tick_id, count),
            );
        }
    }

    fn on_player_join(player: &Player, username: String) {
        host::log(LogLevel::Info, &format!("Player {} joined!", username));
        player.send_message(&format!("Welcome, {}!", username));
    }

    fn on_player_quit(player: &Player) {
        let name = player.get_name();
        host::log(LogLevel::Info, &format!("Player {} quit", name));
    }

    fn on_player_chat(player: &Player, message: String) -> bool {
        if message == "!hello" {
            player.send_message("Hello from Component Model plugin!");
            return true;
        }

        if message == "!up" {
            let pos = player.get_position();
            player.teleport(Vec3 {
                x: pos.x,
                y: pos.y + 5.0,
                z: pos.z,
            });
            player.send_message("Whoosh!");
            return true;
        }

        if message == "!spawn" {
            let spawn = host::get_spawn();
            player.teleport(spawn);
            player.send_message("Teleported to spawn!");
            return true;
        }

        if message == "!warp" {
            show_warp(player, WARP_TRIES);
            return true;
        }

        let shown = match message.as_str() {
            "!mark" => Some(mark(player)),
            "!coldcow" => Some(cool_a_cow(player)),
            _ => None,
        };
        if let Some(shown) = shown {
            if let Err(error) = shown {
                player.send_message(&format!("Not shown: {error}"));
            }
            return true;
        }

        if message == "!players" {
            let players = host::list_players();
            player.send_message(&format!("Online: {}", players.join(", ")));
            return true;
        }

        if message.starts_with("!cancel") {
            return false;
        }

        true
    }

    fn on_form_response(player: &Player, form_id: u32, answer: FormAnswer) {
        let tries = WARPS.lock().unwrap().remove(&form_id).unwrap_or(0);
        match answer {
            FormAnswer::Answered(json) if json == "true" => player.teleport(host::get_spawn()),
            FormAnswer::Busy if tries > 0 => show_warp(player, tries - 1),
            _ => {}
        }
    }

    fn on_client_message(player: &Player, message: ClientMessage) {
        if let ClientMessage::Script(said) = message {
            let name = player.get_name();
            host::log(LogLevel::Info, &format!("{name}'s client: {}", said.id));
        }
    }

    fn on_block_break(player: &Player, pos: BlockPos, _block_id: u32) -> bool {
        if pos.x == 0 && pos.z == 0 && pos.y < 20 {
            player.send_message("Cannot break blocks at spawn!");
            return false;
        }
        true
    }
}
