//! Type definitions for the game server.
//!
//! Contains resource types, spawn data, and helper functions.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::McpePacket;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;

use crate::config::PlayerLastPosition;
use crate::network::SessionId;

use jolyne::valentine::{
    TextPacket, TextPacketBody, TextPacketPayloadAuthorAndMessage,
    TextPacketPayloadAuthorAndMessageMessageType,
};

/// Wrapper for WorldTemplate to serve as an ECS Resource.
#[derive(Resource)]
pub struct ServerWorldTemplate(pub Arc<jolyne::WorldTemplate>);

/// Wrapper for ItemRegistry to serve as an ECS Resource.
#[derive(Resource)]
pub struct ItemRegistryResource(pub Arc<crate::registry::ItemRegistry>);

/// Frozen, startup-compiled recipe snapshot shared by crafting and furnace loot.
#[derive(Resource)]
pub struct RecipeRegistryResource(pub Arc<unastar_data::recipes::RecipeRegistry>);

/// Frozen advertisement and network-id/source index, built with the recipe snapshot.
#[derive(Resource)]
pub struct CraftingCatalogResource(pub crate::crafting::CraftingCatalog);

/// Mandatory packet-authoritative grid execution index, frozen after the catalog.
#[derive(Resource)]
pub struct CraftingExecutorResource(pub Arc<crate::crafting::execution::CraftingExecutor>);

/// Wrapper for BlockRegistry to serve as an ECS Resource.
#[derive(Resource)]
pub struct BlockRegistryResource(pub Arc<crate::registry::BlockRegistry>);

/// Server configuration as an ECS Resource.
#[derive(Resource, Clone)]
pub struct ServerConfigResource(pub super::ServerConfig);

/// The configured wire numbering of block states (see [`crate::registry::block::BlockNetworkIds`]).
pub(crate) fn block_network_ids(world: &World) -> crate::registry::block::BlockNetworkIds {
    world.resource::<ServerConfigResource>().0.block_network_ids
}

/// Counter for spawning item entities with unique IDs.
#[derive(Resource)]
pub struct ItemEntityIdCounter(pub i64);

/// Player data provider as an ECS Resource (for save/load persistence).
#[derive(Resource)]
pub struct PlayerProviderResource(pub Arc<dyn crate::storage::PlayerProvider>);

/// Last-position store, present only when saving previous positions is enabled.
#[derive(Resource)]
pub struct PlayerDataStoreResource(pub Arc<crate::config::PlayerDataStore>);

/// The stores a player is saved to. Every save of a player, whatever asks for
/// it, writes through [`Self::save`].
#[derive(Clone)]
pub(crate) struct PlayerStores {
    records: Option<Arc<dyn crate::storage::PlayerProvider>>,
    positions: Option<Arc<crate::config::PlayerDataStore>>,
}

impl PlayerStores {
    /// The configured stores; `None` when there is none.
    pub fn of(world: &World) -> Option<Self> {
        let stores = Self {
            records: world
                .get_resource::<PlayerProviderResource>()
                .map(|resource| resource.0.clone()),
            positions: world
                .get_resource::<PlayerDataStoreResource>()
                .map(|resource| resource.0.clone()),
        };
        (stores.records.is_some() || stores.positions.is_some()).then_some(stores)
    }

    /// Writes `data` to every store, also when one of them fails; the error
    /// is the first failure.
    pub async fn save(
        &self,
        uuid: uuid::Uuid,
        data: &crate::storage::PlayerData,
    ) -> Result<(), String> {
        let record = match &self.records {
            Some(records) => records.save(uuid, data).await.map_err(|e| e.to_string()),
            None => Ok(()),
        };
        // Without a position there is none to write: the file keeps its last.
        let position = match (&self.positions, data.place()) {
            (Some(positions), Some(_)) => positions
                .save_last_position(&uuid.to_string(), &PlayerLastPosition::from(data))
                .await
                .map_err(|e| e.to_string()),
            _ => Ok(()),
        };
        record.and(position)
    }
}

/// Mapping from session ID to ECS entity.
#[derive(Resource, Default)]
pub struct SessionEntityMap {
    map: HashMap<SessionId, Entity>,
}

impl SessionEntityMap {
    pub fn insert(&mut self, session_id: SessionId, entity: Entity) {
        self.map.insert(session_id, entity);
    }

    pub fn remove(&mut self, session_id: SessionId) -> Option<Entity> {
        self.map.remove(&session_id)
    }

    pub fn get(&self, session_id: SessionId) -> Option<Entity> {
        self.map.get(&session_id).copied()
    }

    pub fn contains(&self, session_id: SessionId) -> bool {
        self.map.contains_key(&session_id)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (SessionId, Entity)> + '_ {
        self.map.iter().map(|(&k, &v)| (k, v))
    }
}

/// Data needed to spawn a player entity.
pub struct PlayerSpawnData {
    pub session_id: SessionId,
    pub display_name: String,
    /// The XUID the login proved, which rights belong to; never one a client
    /// only claims (`ValidatedIdentity::xuid`, not `claimed_xuid`).
    pub xuid: Option<String>,
    pub uuid: Option<String>,
    pub runtime_id: i64,
    pub position: DVec3,
    /// Validated persistent state loaded before the StartGame handshake.
    pub saved_data: Option<crate::storage::PlayerData>,
    /// Bounded outbound channel to prevent memory explosion on slow connections.
    pub outbound_tx: mpsc::Sender<McpePacket>,
    pub chunk_radius: i32,
}

/// Data for persisting player state (position, etc.)
pub struct PlayerPersistenceData {
    pub uuid: String,
    pub last_position: PlayerLastPosition,
}

/// Create a system text message packet.
pub fn system_text(message: &str) -> TextPacket {
    TextPacket {
        localize: false,
        body: TextPacketBody::AuthorAndMessage(TextPacketPayloadAuthorAndMessage {
            message_type: TextPacketPayloadAuthorAndMessageMessageType::Chat,
            player_name: "§eServer§r".into(),
            message: message.into(),
        }),
        senders_xuid: "0".into(),
        platform_id: "".into(),
        filtered_message: None,
    }
}
