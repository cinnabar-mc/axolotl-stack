//! The settings screen of a client in the world: the difficulty and the
//! player's own game mode.
//!
//! Both do what `/difficulty` and `/gamemode` do, for the players who may
//! run those commands. Anyone else, and a value that does not exist, gets
//! the value that stays, so its screen shows it again. The answers BDS
//! 1.26.51 gives to these packets are not measured.

use bevy_ecs::prelude::{Entity, World};
use jolyne::valentine::types::{ActorUniqueId, EnumsGameType};
use jolyne::valentine::{
    McpePacket, SetDifficultyPacket, SetPlayerGameTypePacket, UpdatePlayerGameTypePacket,
};

use super::limits;
use super::permissions::{Ability, may};
use crate::command::exec::{follow_default_game_mode, set_difficulty, set_game_mode};
use crate::entity::components::{GameMode, PlayerSession, RuntimeEntityId, input_tick_of};
use crate::entity::player_life::actor_data::ExplicitGameMode;
use crate::server::broadcast::add_player_game_type;
use crate::world::rules::Difficulty;

pub fn difficulty_requested(world: &mut World, player: Entity, request: &SetDifficultyPacket) {
    if !limits::take(world, player, 0) {
        return;
    }
    let difficulty = [
        Difficulty::Peaceful,
        Difficulty::Easy,
        Difficulty::Normal,
        Difficulty::Hard,
    ]
    .into_iter()
    .find(|difficulty| difficulty.wire() == request.difficulty);
    match difficulty {
        Some(difficulty) if may(world, player, Ability::OperatorCommands) => {
            set_difficulty(world, difficulty);
        }
        _ => {
            let stays = SetDifficultyPacket {
                difficulty: world.resource::<Difficulty>().wire(),
            };
            if let Some(session) = world.get::<PlayerSession>(player) {
                let _ = session.send(McpePacket::from(stays));
            }
        }
    }
}

pub fn game_type_requested(world: &mut World, player: Entity, request: &SetPlayerGameTypePacket) {
    if !limits::take(world, player, 0) {
        return;
    }
    if may(world, player, Ability::OperatorCommands) {
        let mode = match request.player_game_type {
            EnumsGameType::Survival => GameMode::Survival,
            EnumsGameType::Creative => GameMode::Creative,
            EnumsGameType::Adventure => GameMode::Adventure,
            EnumsGameType::Spectator => GameMode::Spectator,
            EnumsGameType::Default => return follow_default_game_mode(world, player),
            EnumsGameType::Undefined | EnumsGameType::Unknown(_) => {
                return show_game_type(world, player);
            }
        };
        set_game_mode(world, player, mode);
    } else {
        show_game_type(world, player);
    }
}

/// Tells `player` the game type it has.
fn show_game_type(world: &World, player: Entity) {
    let (Some(session), Some(runtime_id)) = (
        world.get::<PlayerSession>(player),
        world.get::<RuntimeEntityId>(player),
    ) else {
        return;
    };
    let mode = world.get::<GameMode>(player).copied().unwrap_or_default();
    let explicit = world.get::<ExplicitGameMode>(player).is_some();
    let _ = session.send(McpePacket::from(UpdatePlayerGameTypePacket {
        player_game_type: add_player_game_type(mode, explicit),
        targetplayer: ActorUniqueId {
            actor_unique_id: runtime_id.0,
        },
        tick: input_tick_of(world, player),
    }));
}
