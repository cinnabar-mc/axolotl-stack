//! What plugins show one player and nobody else: toasts, screens of a resource
//! pack and their data, shapes, volumes, sounds, rendering settings.
//!
//! BDS 1.26.51 sends these packets for behaviour-pack scripts only; here
//! plugins ask for them (`plugin/manager/shown.rs` checks what they give).
//! Nothing of it is a state of the server: a player that joins again starts
//! without. What a later packet depends on is kept in [`Shown`].

use std::collections::HashMap;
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
/// left out: the names are a plugin's and could go on forever.
const MOST_STORES: usize = 64;
const MOST_PROPERTIES: usize = 256;
const MOST_PATHS: usize = 256;
const MOST_VOLUMES: usize = 256;

/// One thing a plugin wants a player to see, checked.
#[derive(Clone)]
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

/// Names only: the content is as long as a plugin likes.
impl fmt::Debug for Show {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Packet(packet) => write!(f, "{:?}", packet.data.packet_id()),
            Self::Data(changes) => write!(f, "Data({} changes)", changes.len()),
            Self::AddVolume(volume) => write!(f, "AddVolume({})", volume.entity_network_id.raw_id),
            Self::RemoveVolume(id) => write!(f, "RemoveVolume({id})"),
        }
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

impl Shown {
    fn updates(&mut self, store: &str, property: &str) -> Option<&mut Updates> {
        let store = entry(&mut self.stores, store, MOST_STORES)?;
        entry(store, property, MOST_PROPERTIES)
    }

    /// `change` as the client is told it; `None` when the player has too many
    /// of its kind.
    fn data(&mut self, change: DataChange) -> Option<ClientboundDataStorePacketUpdatesItem> {
        use ClientboundDataStorePacketUpdatesItem as Item;
        Some(match change {
            DataChange::Property {
                store,
                property,
                value,
            } => {
                let updates = self.updates(&store, &property)?;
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
                let updates = self.updates(&store, &property)?;
                let whole = updates.whole;
                let count = entry(&mut updates.paths, &path, MOST_PATHS)?;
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
        })
    }

    fn packet(&mut self, show: Show) -> Option<McpePacket> {
        match show {
            Show::Packet(packet) => Some(*packet),
            Show::Data(changes) => {
                let updates: Vec<_> = changes
                    .into_iter()
                    .filter_map(|change| self.data(change))
                    .collect();
                (!updates.is_empty()).then(|| ClientboundDataStorePacket { updates }.into())
            }
            Show::AddVolume(volume) => {
                if self.volumes.len() >= MOST_VOLUMES {
                    return None;
                }
                self.volumes
                    .insert(volume.entity_network_id.raw_id, volume.dimension_type.value);
                Some((*volume).into())
            }
            Show::RemoveVolume(id) => {
                let dimension = self.volumes.remove(&id)?;
                Some(
                    RemoveVolumeEntityPacket {
                        entity_network_id: jolyne::valentine::types::EntityNetId { raw_id: id },
                        dimension_type: DimensionType { value: dimension },
                    }
                    .into(),
                )
            }
        }
    }
}

/// Shows `player` what a plugin asked for.
pub(crate) fn show(world: &mut World, player: Entity, show: Show) {
    if world.get::<PlayerSession>(player).is_none() {
        return;
    }
    let said = format!("{show:?}");
    let packet = {
        let mut target = world.entity_mut(player);
        let mut shown = target.entry::<Shown>().or_default();
        shown.get_mut().packet(show)
    };
    let Some(packet) = packet else {
        tracing::warn!(?player, show = said, "a plugin's request was left out");
        return;
    };
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(packet);
    }
}
