//! WIT Component Model example. Build with:
//! `cargo build -p example_plugin --target wasm32-wasip2`.
//! Install the target first with `rustup target add wasm32-wasip2`.
//!
//! The registration attribute exports the WIT-generated `Guest` bridge;
//! implement only the typed `Plugin` callbacks needed by this component.

use std::collections::BTreeMap;
use std::sync::Mutex;

use unastar_api::{BlockPos, FormAnswer, LogLevel, Player, Plugin, Vec3, host};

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

    fn on_block_break(player: &Player, pos: BlockPos, _block_id: u32) -> bool {
        if pos.x == 0 && pos.z == 0 && pos.y < 20 {
            player.send_message("Cannot break blocks at spawn!");
            return false;
        }
        true
    }
}
