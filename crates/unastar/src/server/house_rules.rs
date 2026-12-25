//! What an owner forbids or forces in `server.properties` (or `unastar.toml`), as the
//! comments of the file BDS 1.26.51 ships explain each key.
//!
//! Some are only told to the client in `StartGame` (skins, touching other players): BDS
//! says so itself. The others the server keeps to whatever a client sends.

use bevy_ecs::prelude::{Entity, World};
use jolyne::valentine::StartGamePacket;
use jolyne::valentine::types::EnumsChatRestrictionLevel;
use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

use crate::command::Operator;
use crate::command::exec::ServerSettings;
use crate::server::game::join::FOLLOWS_DEFAULT;
use crate::server::game::types::ServerConfigResource;

/// How far chat is restricted (`chat-restriction`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRestriction {
    #[default]
    None,
    /// Nobody's messages reach anybody; who writes is told so.
    Dropped,
    /// Only operators chat; the others do not even see the screen.
    Disabled,
}

/// The settings of one server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HouseRules {
    /// Everybody joins in the server's game mode, whatever its own was
    /// (`force-gamemode`).
    pub force_gamemode: bool,
    /// Commands that cheat work for who may use them (`allow-cheats`).
    pub allow_cheats: bool,
    pub chat_restriction: ChatRestriction,
    /// Clients ignore other players when they touch the world
    /// (`disable-player-interaction`).
    pub disable_player_interaction: bool,
    pub disable_custom_skins: bool,
    pub disable_persona: bool,
    /// Anybody may join at all (`allow-player-joining`).
    pub allow_player_joining: bool,
}

impl Default for HouseRules {
    fn default() -> Self {
        Self {
            force_gamemode: false,
            allow_cheats: true,
            chat_restriction: ChatRestriction::None,
            disable_player_interaction: false,
            disable_custom_skins: false,
            disable_persona: false,
            allow_player_joining: true,
        }
    }
}

impl HouseRules {
    /// Those of the server `world` is of.
    pub fn of(world: &World) -> Self {
        world
            .get_resource::<ServerConfigResource>()
            .map_or_else(Self::default, |config| config.0.house)
    }

    /// The game mode a player joins in that was `stored` in this one.
    pub fn game_mode(&self, stored: u8) -> u8 {
        if self.force_gamemode {
            FOLLOWS_DEFAULT
        } else {
            stored
        }
    }

    /// Tells a joining client.
    pub fn announce(&self, start: &mut StartGamePacket) {
        let settings = &mut start.settings;
        settings.commands_enabled = self.allow_cheats;
        settings.persona_disabled = self.disable_persona;
        settings.custom_skins_disabled = self.disable_custom_skins;
        settings.disable_player_interactions = self.disable_player_interaction;
        settings.chat_restriction_level = match self.chat_restriction {
            ChatRestriction::None => EnumsChatRestrictionLevel::None,
            ChatRestriction::Dropped => EnumsChatRestrictionLevel::Dropped,
            ChatRestriction::Disabled => EnumsChatRestrictionLevel::Disabled,
        };
    }
}

/// Whether commands that cheat work now: `/changesetting` changes it until the server
/// stops.
pub fn cheats_allowed(world: &World) -> bool {
    world
        .get_resource::<ServerSettings>()
        .and_then(|settings| settings.allow_cheats)
        .unwrap_or_else(|| HouseRules::of(world).allow_cheats)
}

/// Whether what `player` writes reaches nobody.
pub fn is_muted(world: &World, player: Entity) -> bool {
    restricts(world, world, player)
}

/// [`is_muted`] for a `player` of the dimension `there`; `world` has the settings.
pub fn restricts(world: &World, there: &World, player: Entity) -> bool {
    match HouseRules::of(world).chat_restriction {
        ChatRestriction::None => false,
        ChatRestriction::Dropped => true,
        ChatRestriction::Disabled => there.get::<Operator>(player).is_none(),
    }
}
