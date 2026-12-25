//! What plugins show one player and nobody else: toasts, screens of a resource
//! pack and their data, shapes, volumes, sounds, rendering settings.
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
    BedrockDduiDataStoreChange, BedrockDduiDataStoreRemoval, BedrockDduiDataStoreUpdate,
    BedrockDduiDataStoreUpdateData, CerealDynamicValue, ClientboundDataStorePacketUpdatesItem,
    DimensionType,
};
use jolyne::valentine::{
    AddVolumeEntityPacket, ClientboundDataDrivenUiShowScreenPacket, ClientboundDataStorePacket,
    McpePacket, PartyDestinationCookieResponsePacket, RemoveVolumeEntityPacket,
    ScriptMessagePacket, SendPartyDestinationCookiePacket, ServerboundDataStorePacket,
};

use super::client_packets::limits;
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::components::PlayerSession;
use crate::plugin::manifest::PluginId;

/// The most a player is shown at once of each kind that is remembered. More is
/// refused: the names are a plugin's and could go on forever.
const MOST_STORES: usize = 64;
const MOST_PROPERTIES: usize = 256;
const MOST_PATHS: usize = 256;
const MOST_VOLUMES: usize = 256;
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
    AddVolume(Box<AddVolumeEntityPacket>),
    RemoveVolume(u32),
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
    #[error("the player has no volume {0}")]
    NoVolume(u32),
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
    Property {
        store: String,
        property: String,
        value: CerealDynamicValue,
    },
    Path {
        store: String,
        property: String,
        path: String,
        value: BedrockDduiDataStoreUpdateData,
    },
    Removed {
        store: String,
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
        store: String,
        property: String,
        path: String,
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

/// The data of one name and the plugin that gave it first.
#[derive(Debug, Default)]
struct Store {
    owner: Option<PluginId>,
    properties: HashMap<String, Updates>,
}

/// How often a property was sent. By Mojang's protocol notes the count of the
/// property goes up only when all of it changes, and starts those of its paths
/// again.
#[derive(Debug, Default)]
struct Updates {
    whole: u32,
    paths: HashMap<String, u32>,
}

/// What a player was shown that later packets depend on.
#[derive(Component, Debug, Default)]
pub struct Shown {
    stores: HashMap<String, Store>,
    /// The open screens and the unanswered cookies, oldest first, and whose
    /// they are.
    screens: Vec<(u32, PluginId)>,
    cookies: Vec<(String, PluginId)>,
    /// The dimension each volume is in, by its id.
    volumes: HashMap<u32, i32>,
}

/// The entry `key` of `map`, a new one only while there are fewer than `most`.
fn entry<'a, V: Default>(
    map: &'a mut HashMap<String, V>,
    key: &str,
    most: usize,
) -> Option<&'a mut V> {
    if !map.contains_key(key) && map.len() >= most {
        return None;
    }
    Some(map.entry(key.to_owned()).or_default())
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
        let mut stores: HashSet<&str> = self.stores.keys().map(String::as_str).collect();
        let mut properties: HashMap<&str, HashSet<&str>> = HashMap::new();
        let mut paths: HashMap<(&str, &str), HashSet<&str>> = HashMap::new();
        for change in changes {
            let (store, property, path) = match change {
                DataChange::Property {
                    store, property, ..
                } => (store.as_str(), property.as_str(), None),
                DataChange::Path {
                    store,
                    property,
                    path,
                    ..
                } => (store.as_str(), property.as_str(), Some(path.as_str())),
                DataChange::Removed { .. } => continue,
            };
            let known = self.stores.get(store);
            stores.insert(store);
            let of_store = properties.entry(store).or_insert_with(|| {
                known
                    .into_iter()
                    .flat_map(|store| store.properties.keys())
                    .map(String::as_str)
                    .collect()
            });
            of_store.insert(property);
            if of_store.len() > MOST_PROPERTIES {
                return Err(Refused::Full(MOST_PROPERTIES, "properties in a store"));
            }
            let Some(path) = path else {
                continue;
            };
            let of_property = paths.entry((store, property)).or_insert_with(|| {
                known
                    .and_then(|store| store.properties.get(property))
                    .into_iter()
                    .flat_map(|updates| updates.paths.keys())
                    .map(String::as_str)
                    .collect()
            });
            of_property.insert(path);
            if of_property.len() > MOST_PATHS {
                return Err(Refused::Full(MOST_PATHS, "paths in a property"));
            }
        }
        if stores.len() > MOST_STORES {
            return Err(Refused::Full(MOST_STORES, "data stores"));
        }
        Ok(())
    }

    fn updates(&mut self, plugin: &PluginId, store: String, property: String) -> &mut Updates {
        let store = self.stores.entry(store).or_default();
        store.owner.get_or_insert_with(|| plugin.clone());
        store.properties.entry(property).or_default()
    }

    /// `change` as the client is told it.
    fn data(
        &mut self,
        plugin: &PluginId,
        change: DataChange,
    ) -> ClientboundDataStorePacketUpdatesItem {
        use ClientboundDataStorePacketUpdatesItem as Item;
        match change {
            DataChange::Property {
                store,
                property,
                value,
            } => {
                let updates = self.updates(plugin, store.clone(), property.clone());
                updates.whole = updates.whole.wrapping_add(1);
                updates.paths.clear();
                Item::DataStoreChange(Box::new(BedrockDduiDataStoreChange {
                    data_store_name: store.as_str().into(),
                    property: property.as_str().into(),
                    update_count: updates.whole,
                    the_new_property_value: value,
                }))
            }
            DataChange::Path {
                store,
                property,
                path,
                value,
            } => {
                let updates = self.updates(plugin, store.clone(), property.clone());
                let whole = updates.whole;
                let count = updates.paths.entry(path.clone()).or_default();
                *count = count.wrapping_add(1);
                Item::DataStoreUpdate(Box::new(BedrockDduiDataStoreUpdate {
                    data_store_name: store.as_str().into(),
                    property: property.as_str().into(),
                    path: path.as_str().into(),
                    data: value,
                    property_update_count: whole,
                    path_update_count: *count,
                }))
            }
            DataChange::Removed { store } => {
                self.stores.remove(&store);
                Item::DataStoreRemoval(BedrockDduiDataStoreRemoval {
                    data_store_name: store.as_str().into(),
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
            Show::AddVolume(volume) => {
                if self.volumes.len() >= MOST_VOLUMES {
                    return Err(Refused::Full(MOST_VOLUMES, "volumes"));
                }
                self.volumes
                    .insert(volume.entity_network_id.raw_id, volume.dimension_type.value);
                (*volume).into()
            }
            Show::RemoveVolume(id) => {
                let dimension = self.volumes.remove(&id).ok_or(Refused::NoVolume(id))?;
                RemoveVolumeEntityPacket {
                    entity_network_id: jolyne::valentine::types::EntityNetId { raw_id: id },
                    dimension_type: DimensionType { value: dimension },
                }
                .into()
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

/// The player changed something on a screen: counts when the property is one it
/// was given, as it was last given. A later change of ours goes on from the
/// client's count.
pub(super) fn data_changed(world: &mut World, player: Entity, packet: &ServerboundDataStorePacket) {
    let update = &packet.update;
    let names = [&update.data_store_name, &update.property, &update.path];
    let (long, right) = match &update.data {
        BedrockDduiDataStoreUpdateData::Double(number) => (0, number.is_finite()),
        BedrockDduiDataStoreUpdateData::Bool(_) => (0, true),
        BedrockDduiDataStoreUpdateData::String(text) => (text.len(), text.len() <= LONGEST_TEXT),
    };
    if !right || names.iter().any(|name| name.len() > LONGEST_NAME) {
        return;
    }
    if !limits::take(world, player, long) {
        return;
    }
    let Some(mut shown) = world.get_mut::<Shown>(player) else {
        return;
    };
    let Some(store) = shown.stores.get_mut(&*update.data_store_name) else {
        return;
    };
    let owner = store.owner.clone();
    let Some(updates) = store
        .properties
        .get_mut(&*update.property)
        .filter(|updates| updates.whole == update.property_update_count)
    else {
        return;
    };
    let Some(count) = entry(&mut updates.paths, &update.path, MOST_PATHS) else {
        return;
    };
    *count = update.path_update_count;
    let changed = ClientMessage::DataChanged {
        store: update.data_store_name.to_string(),
        property: update.property.to_string(),
        path: update.path.to_string(),
        value: update.data.clone(),
    };
    tell(world, player, owner, changed);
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
