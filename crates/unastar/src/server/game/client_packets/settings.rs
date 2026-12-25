//! The settings screen of a client in the world: the difficulty, the
//! player's own game mode and the world's default one.
//!
//! They do what `/difficulty` and `/gamemode` do, for the players who may
//! run those commands and while cheats are allowed; the default is operators' too, and has no command. Anyone else, and a value that does not exist, gets
//! the value that stays, so its screen shows it again. The answers BDS
//! 1.26.51 gives to these packets are not measured.

use bevy_ecs::prelude::{Entity, World};
use jolyne::valentine::types::{
    ActorUniqueId, EnumsGameType, EnumsSimpleEventPacketPayloadSubtype as SimpleEvent,
    SetDefaultGameTypePacketDefaultGameType as DefaultGameType,
};
use jolyne::valentine::{
    McpePacket, SetCommandsEnabledPacket, SetDefaultGameTypePacket, SetDifficultyPacket,
    SetPlayerGameTypePacket, SimpleEventPacket, UpdatePlayerGameTypePacket,
};

use super::limits;
use super::permissions::{Ability, may};
use crate::command::exec::{
    Kicked, default_game_mode, follow_default_game_mode, set_default_game_mode, set_difficulty,
    set_game_mode,
};
use crate::entity::components::{GameMode, PlayerSession, RuntimeEntityId, input_tick_of};
use crate::entity::player_life::actor_data::ExplicitGameMode;
use crate::server::broadcast::add_player_game_type;
use crate::server::house_rules::cheats_allowed;
use crate::world::rules::Difficulty;

/// Whether `player` may change such a setting: who may run operator commands, while the
/// owner allows cheats, as for `/difficulty` and `/gamemode`.
fn may_set(world: &World, player: Entity) -> bool {
    may(world, player, Ability::OperatorCommands) && cheats_allowed(world)
}

/// An operator's client asks for commands to be switched on or off. BDS 1.26.51 does it,
/// for everybody and at once, and says nothing when they are so already (`open-rows`).
/// Here nothing changes, as that is the owner's setting (decision 0111), and the client
/// is told so.
pub fn commands_asked(world: &mut World, player: Entity, request: &SimpleEventPacket) {
    let asks = match request.type_ {
        SimpleEvent::Enablecommands => true,
        SimpleEvent::Disablecommands => false,
        _ => return,
    };
    let commands_enabled = cheats_allowed(world);
    if asks == commands_enabled
        || !may(world, player, Ability::OperatorCommands)
        || !limits::take(world, player, 0)
    {
        return;
    }
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(McpePacket::from(SetCommandsEnabledPacket {
            commands_enabled,
        }));
    }
}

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
        Some(difficulty) if may_set(world, player) => {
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
    if may_set(world, player) {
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

/// An operator picks the world's default game mode: everyone hears of it, and
/// the players who follow it change. Anyone else, and a mode that does not
/// exist, gets the one that stays.
pub fn default_game_type_requested(
    world: &mut World,
    player: Entity,
    request: &SetDefaultGameTypePacket,
) {
    if !limits::take(world, player, 0) {
        return;
    }
    let mode = match request.default_game_type {
        DefaultGameType::Survival => Some(GameMode::Survival),
        DefaultGameType::Creative => Some(GameMode::Creative),
        DefaultGameType::Adventure => Some(GameMode::Adventure),
        DefaultGameType::Spectator => Some(GameMode::Spectator),
        DefaultGameType::Default | DefaultGameType::Unknown(_) => None,
    };
    let allowed = may_set(world, player) && world.get::<Kicked>(player).is_none();
    let changed = mode.filter(|_| allowed);
    if let Some(mode) = changed {
        set_default_game_mode(world, mode);
    }
    let packet = McpePacket::from(SetDefaultGameTypePacket {
        default_game_type: match default_game_mode(world) {
            GameMode::Survival => DefaultGameType::Survival,
            GameMode::Creative => DefaultGameType::Creative,
            GameMode::Adventure => DefaultGameType::Adventure,
            GameMode::Spectator => DefaultGameType::Spectator,
        },
    });
    if changed.is_some() {
        crate::dimension::broadcast(world, &packet);
    } else if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(packet);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Operator;
    use crate::command::exec::test_support::Harness;
    use crate::server::game::GameServer;
    use crate::world::rules::{GameRule, GameRules, StartGameWorldState};
    use jolyne::valentine::{McpePacketData, SettingsCommandPacket};

    fn send(h: &mut Harness, player: Entity, packet: impl Into<McpePacket>) {
        GameServer::route_owned_packet(h.world(), player, 1, packet.into());
    }

    fn defaults(h: &mut Harness, player: Entity) -> Vec<DefaultGameType> {
        h.sent(player)
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::SetDefaultGameTypePacket(packet) => Some(packet.default_game_type),
                _ => None,
            })
            .collect()
    }

    /// An operator that wants commands otherwise than they are is told how they are, and
    /// nothing changes; nobody else is answered.
    #[test]
    fn who_asks_for_commands_changes_nothing() {
        use crate::command::exec::ServerSettings;
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let member = h.player("Member", false);
        for allowed in [false, true] {
            h.world().insert_resource(ServerSettings {
                allow_cheats: Some(allowed),
                ..Default::default()
            });
            for (type_, answered) in [
                (SimpleEvent::Enablecommands, !allowed),
                (SimpleEvent::Disablecommands, allowed),
                (SimpleEvent::Unlockworldtemplatesettings, false),
                (SimpleEvent::Unknown(9), false),
            ] {
                for player in [op, member] {
                    send(&mut h, player, SimpleEventPacket { type_ });
                }
                let told = h.sent(op);
                assert_eq!(told.len(), usize::from(answered), "{type_:?}");
                for packet in told {
                    let McpePacketData::SetCommandsEnabledPacket(now) = packet else {
                        panic!("{packet:?}");
                    };
                    assert_eq!(now.commands_enabled, allowed);
                }
                assert!(h.sent(member).is_empty());
                assert_eq!(cheats_allowed(h.world()), allowed);
            }
        }
    }

    /// An operator's choice reaches everyone, the players who follow it and
    /// those who join; a member's changes nothing.
    #[test]
    fn only_an_operator_changes_the_default_game_mode() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let member = h.player("Member", false);
        let own = h.player("Own", false);
        set_game_mode(h.world(), own, GameMode::Adventure);
        let ask = |mode| SetDefaultGameTypePacket {
            default_game_type: mode,
        };
        let modes = |h: &mut Harness| {
            [op, member, own].map(|player| *h.world().get::<GameMode>(player).unwrap())
        };
        let before = modes(&mut h);
        for (player, mode) in [
            (member, DefaultGameType::Creative),
            (op, DefaultGameType::Unknown(77)),
            (op, DefaultGameType::Default),
        ] {
            send(&mut h, player, ask(mode));
            assert_eq!(modes(&mut h), before);
            assert_eq!(defaults(&mut h, player), [DefaultGameType::Survival]);
        }
        send(&mut h, op, ask(DefaultGameType::Creative));
        assert_eq!(
            modes(&mut h),
            [GameMode::Creative, GameMode::Creative, GameMode::Adventure]
        );
        assert_eq!(defaults(&mut h, member), [DefaultGameType::Creative]);
        let joins = h
            .world()
            .resource::<StartGameWorldState>()
            .default_game_mode();
        assert_eq!(joins, Some(GameMode::Creative));
    }

    /// A settings command is the player's own: it has the rights of a typed
    /// one, its length, and an answer unless the client wants none.
    #[test]
    fn a_settings_command_has_its_senders_rights() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let member = h.player("Member", false);
        let ask = |command: &str, suppress_output| SettingsCommandPacket {
            command: command.into(),
            suppress_output,
        };
        let answers = |h: &mut Harness, player| {
            let sent = h.sent(player);
            let answer = |p: &&McpePacketData| matches!(p, McpePacketData::CommandOutputPacket(_));
            sent.iter().filter(answer).count()
        };
        let pvp = |h: &mut Harness| h.world().resource::<GameRules>().get(GameRule::Pvp);
        send(&mut h, member, ask("/gamerule pvp false", false));
        send(&mut h, member, ask("/op Member", false));
        assert_eq!(answers(&mut h, member), 2, "both are refused");
        assert!(pvp(&mut h) && h.world().get::<Operator>(member).is_none());
        send(&mut h, op, ask("/op Member", true));
        assert!(h.world().get::<Operator>(member).is_none());
        let long = format!("/gamerule pvp false{}", " ".repeat(600));
        send(&mut h, op, ask(&long, true));
        assert!(pvp(&mut h));
        send(&mut h, op, ask("/gamerule pvp false", true));
        assert!(!pvp(&mut h));
        assert_eq!(answers(&mut h, op), 0);
    }
}
