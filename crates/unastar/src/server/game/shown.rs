//! What plugins show one player and nobody else: toasts, screens of a resource
//! pack and their data, shapes, volumes, sounds, rendering settings.
//!
//! BDS 1.26.51 sends these packets for behaviour-pack scripts only; here
//! plugins ask for them (`plugin/manager/shown.rs` checks what they give).
//! Nothing of it is a state of the server: a player that joins again starts
//! without. What a later packet depends on is kept in [`Shown`].

use std::collections::{HashMap, HashSet};
use std::fmt;

use bevy_ecs::prelude::{Component, Entity, World};
use jolyne::valentine::types::{
    BedrockDduiDataStoreChange, BedrockDduiDataStoreRemoval, BedrockDduiDataStoreUpdate,
    BedrockDduiDataStoreUpdateData, CerealDynamicValue, ClientboundDataStorePacketUpdatesItem,
    DimensionType,
};
use jolyne::valentine::{
    AddVolumeEntityPacket, ClientboundDataStorePacket, McpePacket, RemoveVolumeEntityPacket,
};

use crate::entity::components::PlayerSession;

/// The most a player is shown at once of each kind that is remembered. More is
/// refused: the names are a plugin's and could go on forever.
const MOST_STORES: usize = 64;
const MOST_PROPERTIES: usize = 256;
const MOST_PATHS: usize = 256;
const MOST_VOLUMES: usize = 256;

/// One thing a plugin wants a player to see, checked.
pub enum Show {
    Packet(Box<McpePacket>),
    Data(Vec<DataChange>),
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
    stores: HashMap<String, HashMap<String, Updates>>,
    /// The dimension each volume is in, by its id.
    volumes: HashMap<u32, i32>,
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
                    .flat_map(HashMap::keys)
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
                    .and_then(|store| store.get(property))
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

    fn updates(&mut self, store: String, property: String) -> &mut Updates {
        let store = self.stores.entry(store).or_default();
        store.entry(property).or_default()
    }

    /// `change` as the client is told it.
    fn data(&mut self, change: DataChange) -> ClientboundDataStorePacketUpdatesItem {
        use ClientboundDataStorePacketUpdatesItem as Item;
        match change {
            DataChange::Property {
                store,
                property,
                value,
            } => {
                let updates = self.updates(store.clone(), property.clone());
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
                let updates = self.updates(store.clone(), property.clone());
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

    fn packet(&mut self, show: Show) -> Result<McpePacket, Refused> {
        Ok(match show {
            Show::Packet(packet) => *packet,
            Show::Data(changes) => {
                self.fits(&changes)?;
                let updates = changes
                    .into_iter()
                    .map(|change| self.data(change))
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
pub(crate) fn prepare(world: &mut World, player: Entity, show: Show) -> Result<ForClient, Refused> {
    let mut target = world
        .get_entity_mut(player)
        .ok()
        .filter(|player| player.contains::<PlayerSession>())
        .ok_or(Refused::Gone)?;
    let mut shown = target.entry::<Shown>().or_default();
    let packet = shown.get_mut().packet(show)?;
    Ok(ForClient(Box::new(packet)))
}

/// Sends `player` what [`prepare`] made.
pub(crate) fn send(world: &World, player: Entity, packet: ForClient) {
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(*packet.0);
    }
}
