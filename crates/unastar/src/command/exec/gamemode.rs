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
use crate::entity::components::{GameMode, Player, PlayerState, RuntimeEntityId};
use crate::entity::player_life::actor_data::{self, ExplicitGameMode};
use crate::server::broadcast::add_player_game_type;
use crate::server::game::ServerConfigResource;
use crate::world::rules::StartGameWorldState;
use bevy_ecs::prelude::{With, Without};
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
        ctx.at(player, |world, player| match mode {
            Some(mode) => set_game_mode(world, player, mode),
            None => follow_default_game_mode(world, player),
        });
        if Some(player) == ctx.source.actor() {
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

/// The world's default game mode.
pub(crate) fn default_game_mode(world: &World) -> GameMode {
    world
        .get_resource::<ServerConfigResource>()
        .map_or(GameMode::Survival, |config| config.0.default_gamemode)
}

/// Makes a player follow the world's default game mode (`/gamemode default`,
/// [`change_game_mode`]).
pub(crate) fn follow_default_game_mode(world: &mut World, player: Entity) {
    let mode = default_game_mode(world);
    change_game_mode(world, player, mode, false);
}

/// Changes the world's default game mode until the server stops (the
/// configuration decides at every start, as for the difficulty), for the
/// players who follow it, in every dimension, and those who join.
pub(crate) fn set_default_game_mode(world: &mut World, mode: GameMode) {
    if let Some(mut config) = world.get_resource_mut::<ServerConfigResource>() {
        config.0.default_gamemode = mode;
    }
    if let Some(state) = world.get_resource::<StartGameWorldState>() {
        state.set_default_game_mode(mode);
    }
    for dimension in crate::dimension::opened(world) {
        crate::dimension::within(world, dimension, |world| {
            let followers: Vec<Entity> = world
                .query_filtered::<Entity, (With<Player>, Without<ExplicitGameMode>)>()
                .iter(world)
                .collect();
            for player in followers {
                change_game_mode(world, player, mode, false);
            }
        });
    }
}

/// Changes a player's game mode, its own (`explicit`) or the world default:
/// `UpdatePlayerGameType` to every player when the mode it plays changes or it
/// is told to follow the default, and no abilities update, as BDS does. BDS's abilities depend on the game mode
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
    if !mode.allows_flight()
        && let Some(mut state) = entity.get_mut::<PlayerState>()
    {
        state.flying = false;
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
    crate::dimension::broadcast(world, &game_type.into());
    if mode == GameMode::Spectator {
        end_what_spectators_may_not(world, player);
    }
    actor_data::send_changes(world, player, actor_data::Keys::All);
}

/// A spectator starts nothing with blocks or items; what `player` was doing with
/// them ends when it becomes one: the window of a block closes, a break stops and
/// an item in use is let go of without effect. (Ours: not measured on BDS.)
fn end_what_spectators_may_not(world: &mut World, player: Entity) {
    crate::server::game::close_block_window(world, player);
    crate::server::game::blocks::abandon_break(world, player);
    crate::server::game::item_use::stop_using(world, player);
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

    /// What every player is sent for each mode after each other one, in a
    /// world whose default is creative (`testdata/bds-equip-sounds.json`,
    /// `modes`).
    #[test]
    fn every_change_of_mode_sends_what_bds_sends() {
        #[derive(serde::Deserialize)]
        struct Change {
            from: String,
            to: String,
            sent: Option<String>,
        }
        #[derive(serde::Deserialize)]
        struct Capture {
            modes: Vec<Change>,
        }
        let capture: Capture = serde_json::from_str(include_str!("testdata/bds-equip-sounds.json"))
            .expect("the committed capture");
        assert_eq!(capture.modes.len(), 25);
        let mut replay = Replay::new();
        let world = replay.h.world();
        world
            .resource_mut::<ServerConfigResource>()
            .0
            .default_gamemode = GameMode::Creative;
        for Change { from, to, sent } in capture.modes {
            replay.run(&format!("/gamemode {from}"));
            let (_, packets) = replay.run(&format!("/gamemode {to}"));
            let ours: Vec<String> = packets
                .iter()
                .filter_map(|packet| match packet {
                    McpePacketData::UpdatePlayerGameTypePacket(update) => {
                        Some(format!("{:?}", update.player_game_type))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(ours, Vec::from_iter(sent), "{from} to {to}");
        }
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
