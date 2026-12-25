//! `/gamemode <mode> [player]`.
//!
//! Measured on BDS 1.26.51: a `gameMode.changed` message to each target, then
//! its `UpdatePlayerGameType` to everyone; the source gets
//! `commands.gamemode.success.self` (or `.other`). `default` makes the player
//! follow the world default again and is sent as the game type `default`, also
//! when it follows it already or plays that mode by name. A named mode the
//! player plays already (`survival` right after `default` in a survival world)
//! answers and messages as usual but sends no `UpdatePlayerGameType`
//! (`testdata/bds-equip-sounds.json`, `modes`).

use crate::command::prelude::*;
use crate::entity::components::{GameMode, Player, PlayerSession, RuntimeEntityId};
use crate::entity::player_life::actor_data::{self, ExplicitGameMode};
use crate::server::broadcast::add_player_game_type;
use crate::server::game::ServerConfigResource;
use jolyne::valentine::UpdatePlayerGameTypePacket;
use jolyne::valentine::types::ActorUniqueId;

arg_enum! {
    /// The captured `GameMode` enum.
    pub enum GameModeName in "GameMode" {
        Survival = "survival" | "s",
        Creative = "creative" | "c",
        Adventure = "adventure" | "a",
        Spectator = "spectator",
        Default = "default" | "d",
    }
}

overloads! {
    pub enum GameModeArgs for "gamemode" {
        0 => Named { mode: GameModeName = "gameMode", player: Option<Target> },
        1 => Numbered { mode: i32 = "gameMode", player: Option<Target> },
    }
}

pub fn run(ctx: &mut CommandContext<'_>, args: GameModeArgs) -> CommandResult {
    let (name, player) = match args {
        GameModeArgs::Named { mode, player } => (mode, player),
        GameModeArgs::Numbered { mode, player } => {
            let name = match mode {
                0 => GameModeName::Survival,
                1 => GameModeName::Creative,
                2 => GameModeName::Adventure,
                5 => GameModeName::Default,
                6 => GameModeName::Spectator,
                _ => return failure!("commands.gamemode.fail.invalid", mode),
            };
            (name, player)
        }
    };
    let mode = match name {
        GameModeName::Survival => Some(GameMode::Survival),
        GameModeName::Creative => Some(GameMode::Creative),
        GameModeName::Adventure => Some(GameMode::Adventure),
        GameModeName::Spectator => Some(GameMode::Spectator),
        GameModeName::Default => None,
    };
    // Measured: `default` is named as the server default, not the mode it is.
    let mode_name = format!(
        "%createWorldScreen.gameMode.{}",
        mode.map_or("serverDefault", mode_key)
    );

    let players = ctx.players(player.as_ref())?;
    let mut output = CommandOutput::default();
    for &player in &players {
        ctx.notify(player, "gameMode.changed", vec![mode_name.clone()]);
        match mode {
            Some(mode) => set_game_mode(ctx.world, player, mode),
            None => follow_default_game_mode(ctx.world, player),
        }
        if Some(player) == ctx.source.entity() {
            output.add_success("commands.gamemode.success.self", vec![mode_name.clone()]);
        } else {
            output.add_success(
                "commands.gamemode.success.other",
                vec![mode_name.clone(), ctx.name(player)],
            );
        }
    }
    Ok(output)
}

fn mode_key(mode: GameMode) -> &'static str {
    match mode {
        GameMode::Survival => "survival",
        GameMode::Creative => "creative",
        GameMode::Adventure => "adventure",
        GameMode::Spectator => "spectator",
    }
}

/// Gives a player a game mode of its own ([`change_game_mode`]).
pub fn set_game_mode(world: &mut World, player: Entity, mode: GameMode) {
    change_game_mode(world, player, mode, true);
}

/// Makes a player follow the world's default game mode (`/gamemode default`,
/// [`change_game_mode`]).
pub(crate) fn follow_default_game_mode(world: &mut World, player: Entity) {
    let mode = world
        .get_resource::<ServerConfigResource>()
        .map_or(GameMode::Survival, |config| config.0.default_gamemode);
    change_game_mode(world, player, mode, false);
}

/// Changes a player's game mode, its own (`explicit`) or the world default:
/// `UpdatePlayerGameType` to every player, unless it plays the mode it is given
/// by name already, and no abilities update, as BDS does. BDS's abilities depend on the game mode
/// too (creative adds flight, spectator a layer), but a mode change does not
/// resend them: the client follows the game type, and the next abilities
/// update (`/op`, `/deop`, a join) carries the new mode (2026-11-11
/// `protocol_probe.py abilities`; docs/quirks/bds.md). A flag word the mode
/// changes (a spectator has no `HAS_COLLISION`) goes to the player and its
/// viewers right after, as BDS sends it (`player_life::actor_data`).
fn change_game_mode(world: &mut World, player: Entity, mode: GameMode, explicit: bool) {
    if world.get::<Player>(player).is_none() {
        return;
    }
    let changed = world.get::<GameMode>(player) != Some(&mode);
    let mut entity = world.entity_mut(player);
    entity.insert(mode);
    if explicit {
        entity.insert(ExplicitGameMode);
    } else {
        entity.remove::<ExplicitGameMode>();
    }
    if explicit && !changed {
        return;
    }
    let runtime_id = world.get::<RuntimeEntityId>(player).map_or(0, |id| id.0);
    let game_type = UpdatePlayerGameTypePacket {
        player_game_type: add_player_game_type(mode, explicit),
        // Players use one id as unique and runtime id.
        targetplayer: ActorUniqueId {
            actor_unique_id: runtime_id,
        },
        tick: crate::entity::components::input_tick_of(world, player),
    };
    let mut sessions = world.query::<&PlayerSession>();
    for session in sessions.iter(world) {
        let _ = session.send(game_type.clone().into());
    }
    actor_data::send_changes(world, player, actor_data::Keys::All);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::exec::test_support::Harness;
    use jolyne::valentine::McpePacketData;
    use jolyne::valentine::types::EnumsGameType;

    #[test]
    fn game_mode_enum_covers_the_captured_values() {
        crate::command::args::assert_covers::<GameModeName>();
    }

    #[test]
    fn self_change_matches_the_bds_capture() {
        let mut h = Harness::new();
        let alice = h.player("Alice", true);
        let output = h.run(alice, "/gamemode creative");
        assert_eq!(
            output,
            CommandOutput::success(
                "commands.gamemode.success.self",
                vec!["%createWorldScreen.gameMode.creative".into()]
            )
        );
        assert_eq!(h.world().get::<GameMode>(alice), Some(&GameMode::Creative));
        let sent = h.sent(alice);
        assert!(sent.iter().any(
            |p| matches!(p, McpePacketData::UpdatePlayerGameTypePacket(p)
            if p.player_game_type == EnumsGameType::Creative)
        ));
        assert!(
            sent.iter()
                .any(|p| matches!(p, McpePacketData::TextPacket(t)
            if format!("{t:?}").contains("gameMode.changed")))
        );
    }

    /// Every change BDS 1.26.51 was asked for, in a world whose default mode is
    /// creative: what it announces, if anything.
    #[test]
    fn every_change_is_announced_as_on_bds() {
        #[derive(serde::Deserialize)]
        struct Fixture {
            modes: Vec<Change>,
        }
        #[derive(serde::Deserialize)]
        struct Change {
            from: String,
            to: String,
            sent: Option<String>,
        }
        let fixture: Fixture =
            serde_json::from_str(include_str!("testdata/bds-equip-sounds.json")).unwrap();
        assert_eq!(fixture.modes.len(), 25);
        for change in fixture.modes {
            let mut h = Harness::new();
            let alice = h.player("Alice", true);
            let mut config = h.world().resource_mut::<ServerConfigResource>();
            config.0.default_gamemode = GameMode::Creative;
            h.run(alice, &format!("/gamemode {}", change.from));
            h.sent(alice);
            h.run(alice, &format!("/gamemode {}", change.to));
            let sent: Vec<String> = h
                .sent(alice)
                .iter()
                .filter_map(|packet| match packet {
                    McpePacketData::UpdatePlayerGameTypePacket(update) => {
                        Some(format!("{:?}", update.player_game_type))
                    }
                    _ => None,
                })
                .collect();
            let bds: Vec<String> = change.sent.into_iter().collect();
            assert_eq!(sent, bds, "{} to {}", change.from, change.to);
        }
    }

    #[test]
    fn numeric_modes_other_targets_and_invalid_ids() {
        let mut h = Harness::new();
        let alice = h.player("Alice", true);
        let bob = h.player("Bob", false);
        let output = h.run(alice, "/gamemode 1 Bob");
        assert_eq!(output.success_count, 1);
        assert_eq!(output.messages[0].key, "commands.gamemode.success.other");
        assert_eq!(output.messages[0].params[1], "Bob");
        assert_eq!(h.world().get::<GameMode>(bob), Some(&GameMode::Creative));
        assert_eq!(h.world().get::<GameMode>(alice), Some(&GameMode::Survival));

        let output = h.run(alice, "/gamemode 4");
        assert_eq!(
            output,
            CommandOutput::failure("commands.gamemode.fail.invalid", vec!["4".into()])
        );
        let output = h.run(alice, "/gamemode creative @a[m=spectator]");
        assert_eq!(output, CommandOutput::no_targets());
    }
}

/// Replays of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use super::*;
    use crate::command::exec::evidence::{Replay, assert_same_packets};
    use jolyne::valentine::McpePacketData;

    /// Every answer, message and `UpdatePlayerGameType`: `default` is sent as
    /// the default game type, and `survival` after it sends none.
    #[test]
    fn gamemode_matches_the_bds_capture() {
        let mut replay = Replay::new();
        let player = replay.player;
        let id = replay
            .h
            .world()
            .get::<RuntimeEntityId>(player)
            .expect("the player's id")
            .0;
        let steps = replay.assert_segment("gamemode", &[]);
        assert_same_packets(&steps, &["TextPacket"], &[]);
        let mut compared = 0;
        for step in &steps {
            // The only target is the player, whose unique id is each server's own.
            let theirs: Vec<McpePacketData> = step
                .captured
                .named("UpdatePlayerGameTypePacket")
                .into_iter()
                .cloned()
                .map(|mut packet| {
                    if let McpePacketData::UpdatePlayerGameTypePacket(update) = &mut packet {
                        update.targetplayer.actor_unique_id = id;
                    }
                    packet
                })
                .collect();
            let ours: Vec<McpePacketData> = step
                .sent_named("UpdatePlayerGameTypePacket")
                .into_iter()
                .cloned()
                .collect();
            assert_eq!(
                ours, theirs,
                "{}: UpdatePlayerGameType",
                step.captured.command
            );
            compared += theirs.len();
        }
        assert_eq!(compared, 8);
    }

    /// `/gamemode default` leaves the player following the world default
    /// (`AddPlayer` names it `default`), a mode of its own does not, even the
    /// default one.
    #[test]
    fn default_follows_the_world_and_survival_does_not() {
        let mut replay = Replay::new();
        let player = replay.player;
        for (command, explicit) in [
            ("/gamemode creative", true),
            ("/gamemode default", false),
            ("/gamemode survival", true),
        ] {
            replay.run(command);
            let world = replay.h.world();
            assert_eq!(
                world.get::<ExplicitGameMode>(player).is_some(),
                explicit,
                "{command}"
            );
        }
        assert_eq!(
            replay.h.world().get::<GameMode>(player),
            Some(&GameMode::Survival)
        );
    }
}
