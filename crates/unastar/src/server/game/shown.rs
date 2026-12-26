//! What plugins show one player and nobody else: toasts, screens of a resource
//! pack and their data, shapes, sounds, rendering settings.
//!
//! BDS 1.26.51 sends these packets for behaviour-pack scripts only; here
//! plugins ask for them (`plugin/manager/shown.rs` checks what they give).
//! Nothing of it is a state of the server: a player that joins again starts
//! without. What a later packet depends on is kept in [`Shown`].
//!
//! A client answers some of it: a screen is closed, its data changed, a party
//! cookie accepted. That is a claim. It reaches the plugin that asked, and only
//! when it fits something the player was shown; a script message, which nothing
//! asks for, reaches every plugin that listens. All take from the budget of
//! relayed packets.

use std::collections::{HashMap, HashSet};
use std::fmt;

use bevy_ecs::prelude::{Component, Entity, World};
use jolyne::valentine::types::{
    BedrockDduiDataStoreChange, BedrockDduiDataStoreChangeTheNewVariableValue,
    BedrockDduiDataStoreRemoval, BedrockDduiDataStoreUpdateData,
    ClientboundDataStorePacketUpdatesItem,
};
use jolyne::valentine::{
    ClientboundDataDrivenUiShowScreenPacket, ClientboundDataStorePacket, McpePacket,
    PartyDestinationCookieResponsePacket, ScriptMessagePacket, SendPartyDestinationCookiePacket,
    ServerboundDataStorePacket,
};

use super::client_packets::limits;
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::components::PlayerSession;
use crate::plugin::manifest::PluginId;

/// The most variables a player has at once. More is refused: the names are a
/// plugin's and could go on forever.
const MOST_VARIABLES: usize = 1024;
/// The most screens and the most cookies whose answers are waited for. The
/// oldest is forgotten for the next one.
const MOST_AWAITED: usize = 8;
/// The longest names, texts and script messages of a client that are heard, in
/// bytes.
const LONGEST_NAME: usize = 256;
const LONGEST_TEXT: usize = 4096;
const LONGEST_MESSAGE: usize = 32 * 1024;

/// One thing a plugin wants a player to see, checked.
pub enum Show {
    Packet(Box<McpePacket>),
    Data(Vec<DataChange>),
    Screen(ClientboundDataDrivenUiShowScreenPacket),
    Cookie(SendPartyDestinationCookiePacket),
}

impl Show {
    pub fn packet(packet: impl Into<McpePacket>) -> Self {
        Self::Packet(Box::new(packet.into()))
    }
}

/// Why a player is not shown something more.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Refused {
    #[error("the player is not here any more")]
    Gone,
    #[error("the player has {0} {1} already")]
    Full(usize, &'static str),
}

/// A packet for one client.
#[derive(Clone)]
pub struct ForClient(Box<McpePacket>);

/// Its name only: the content is as long as a plugin likes.
impl fmt::Debug for ForClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0.data.packet_id())
    }
}

/// A change of the data that data-driven screens show.
#[derive(Debug, Clone)]
pub enum DataChange {
    Set {
        variable: String,
        value: BedrockDduiDataStoreChangeTheNewVariableValue,
    },
    Removed {
        variable: String,
    },
}

/// What a client says about something it was shown.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientMessage {
    ScreenClosed {
        id: u32,
        reason: &'static str,
    },
    DataChanged {
        variable: String,
        value: BedrockDduiDataStoreUpdateData,
    },
    Script {
        id: String,
        message: String,
    },
    PartyAnswered {
        cookie: String,
        accepted: bool,
    },
}

/// Whose a variable is, which is who gave it first, and how often it changed.
#[derive(Debug)]
struct Variable {
    owner: PluginId,
    count: u32,
}

/// What a player was shown that later packets depend on.
#[derive(Component, Debug, Default)]
pub struct Shown {
    variables: HashMap<String, Variable>,
    /// The open screens and the unanswered cookies, oldest first, and whose
    /// they are.
    screens: Vec<(u32, PluginId)>,
    cookies: Vec<(String, PluginId)>,
}

/// Waits for the answer to `asked`, of `plugin`.
fn wait_for<T>(awaited: &mut Vec<(T, PluginId)>, asked: T, plugin: &PluginId) {
    if awaited.len() >= MOST_AWAITED {
        awaited.remove(0);
    }
    awaited.push((asked, plugin.clone()));
}

/// Whose `asked` was, which is answered now.
fn answered<T: PartialEq<U>, U: ?Sized>(
    awaited: &mut Vec<(T, PluginId)>,
    asked: &U,
) -> Option<PluginId> {
    let place = awaited.iter().position(|(waiting, _)| waiting == asked)?;
    Some(awaited.remove(place).1)
}

impl Shown {
    /// Whether all of `changes` fit, counted as if none took anything away.
    fn fits(&self, changes: &[DataChange]) -> Result<(), Refused> {
        let new: HashSet<&str> = changes
            .iter()
            .filter_map(|change| match change {
                DataChange::Set { variable, .. } => Some(variable.as_str()),
                DataChange::Removed { .. } => None,
            })
            .filter(|variable| !self.variables.contains_key(*variable))
            .collect();
        if self.variables.len() + new.len() > MOST_VARIABLES {
            return Err(Refused::Full(MOST_VARIABLES, "variables"));
        }
        Ok(())
    }

    /// `change` as the client is told it.
    fn data(
        &mut self,
        plugin: &PluginId,
        change: DataChange,
    ) -> ClientboundDataStorePacketUpdatesItem {
        use ClientboundDataStorePacketUpdatesItem as Item;
        match change {
            DataChange::Set { variable, value } => {
                let name = variable.as_str().into();
                let known = self.variables.entry(variable).or_insert_with(|| Variable {
                    owner: plugin.clone(),
                    count: 0,
                });
                known.count = known.count.wrapping_add(1);
                Item::DataStoreChange(Box::new(BedrockDduiDataStoreChange {
                    variable_name: name,
                    update_count: known.count,
                    the_new_variable_value: value,
                }))
            }
            DataChange::Removed { variable } => {
                self.variables.remove(&variable);
                Item::DataStoreRemoval(BedrockDduiDataStoreRemoval {
                    variable_name: variable.as_str().into(),
                })
            }
        }
    }

    fn packet(&mut self, plugin: &PluginId, show: Show) -> Result<McpePacket, Refused> {
        Ok(match show {
            Show::Packet(packet) => *packet,
            Show::Screen(screen) => {
                wait_for(&mut self.screens, screen.form_id, plugin);
                screen.into()
            }
            Show::Cookie(cookie) => {
                wait_for(&mut self.cookies, cookie.cookie.to_string(), plugin);
                cookie.into()
            }
            Show::Data(changes) => {
                self.fits(&changes)?;
                let updates = changes
                    .into_iter()
                    .map(|change| self.data(plugin, change))
                    .collect();
                ClientboundDataStorePacket { updates }.into()
            }
        })
    }
}

/// What the client of `player` is sent for `show`. It counts as shown from now
/// on: when the plugin's call fails afterwards nothing is sent, and the plugin,
/// which is disabled then, cannot notice.
pub(crate) fn prepare(
    world: &mut World,
    player: Entity,
    plugin: &PluginId,
    show: Show,
) -> Result<ForClient, Refused> {
    let mut target = world
        .get_entity_mut(player)
        .ok()
        .filter(|player| player.contains::<PlayerSession>())
        .ok_or(Refused::Gone)?;
    let mut shown = target.entry::<Shown>().or_default();
    let packet = shown.get_mut().packet(plugin, show)?;
    Ok(ForClient(Box::new(packet)))
}

/// Sends `player` what [`prepare`] made.
pub(crate) fn send(world: &World, player: Entity, packet: ForClient) {
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(*packet.0);
    }
}

/// Tells `plugin`, or every plugin, what the client of `player` said.
fn tell(world: &mut World, player: Entity, plugin: Option<PluginId>, message: ClientMessage) {
    if let Some(mut events) = world.get_resource_mut::<EventBuffer>() {
        events.push(ServerEvent::ClientMessage {
            entity: player,
            plugin_id: plugin,
            message,
        });
    }
}

/// The client closed the data-driven screen `id`.
pub(super) fn screen_closed(world: &mut World, player: Entity, id: u32, reason: &'static str) {
    let owner = world
        .get_mut::<Shown>(player)
        .and_then(|mut shown| answered(&mut shown.screens, &id));
    if owner.is_some() {
        let closed = ClientMessage::ScreenClosed { id, reason };
        tell(world, player, owner, closed);
    }
}

/// The client answered a party cookie.
pub(super) fn party_answered(
    world: &mut World,
    player: Entity,
    answer: &PartyDestinationCookieResponsePacket,
) {
    let owner = world
        .get_mut::<Shown>(player)
        .and_then(|mut shown| answered(&mut shown.cookies, &*answer.cookie));
    if owner.is_some() {
        let accepted = ClientMessage::PartyAnswered {
            cookie: answer.cookie.to_string(),
            accepted: answer.accepted,
        };
        tell(world, player, owner, accepted);
    }
}

/// The player changed something on a screen: counts when the variable is one it
/// was given and the client had seen our last change of it. A later change of
/// ours goes on from the client's count.
pub(super) fn data_changed(world: &mut World, player: Entity, packet: &ServerboundDataStorePacket) {
    let update = &packet.update;
    let (long, right) = match &update.data {
        BedrockDduiDataStoreUpdateData::Double(number) => (0, number.is_finite()),
        BedrockDduiDataStoreUpdateData::Bool(_) => (0, true),
        BedrockDduiDataStoreUpdateData::String(text) => (text.len(), text.len() <= LONGEST_TEXT),
    };
    if !right || update.variable_name.len() > LONGEST_NAME {
        return;
    }
    if !limits::take(world, player, long) {
        return;
    }
    let Some(mut shown) = world.get_mut::<Shown>(player) else {
        return;
    };
    let Some(variable) = shown
        .variables
        .get_mut(&*update.variable_name)
        .filter(|variable| variable.count <= update.update_count)
    else {
        return;
    };
    variable.count = update.update_count;
    let owner = variable.owner.clone();
    let changed = ClientMessage::DataChanged {
        variable: update.variable_name.to_string(),
        value: update.data.clone(),
    };
    tell(world, player, Some(owner), changed);
}

/// A script of the client said something. Ids without a namespace and what is no
/// text are not heard.
pub(super) fn script_said(world: &mut World, player: Entity, packet: &ScriptMessagePacket) {
    let (id, message) = (&packet.message_id, &packet.message_value);
    if id.len() > LONGEST_NAME || !id.contains(':') || message.len() > LONGEST_MESSAGE {
        return;
    }
    let Ok(text) = std::str::from_utf8(message) else {
        return;
    };
    if !limits::take(world, player, message.len()) {
        return;
    }
    let said = ClientMessage::Script {
        id: id.to_string(),
        message: text.to_owned(),
    };
    tell(world, player, None, said);
}
