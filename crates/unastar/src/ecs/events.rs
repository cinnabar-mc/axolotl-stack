use bevy_ecs::prelude::*;

/// Actions produced by plugin host trait implementations.
/// These are queued during WASM calls and processed by the ECS system.
#[derive(Debug, Clone)]
pub enum PluginAction {
    SendMessage {
        entity: Entity,
        message: String,
    },
    Teleport {
        entity: Entity,
        position: (f64, f64, f64),
    },
    GiveItem {
        entity: Entity,
        item_id: String,
        count: u8,
    },
    Kick {
        entity: Entity,
        reason: String,
    },
    SetBlock {
        position: (i32, i32, i32),
        block_id: u32,
    },
    /// Shown when the plugin's call returned (`server::game::forms`).
    ShowForm {
        entity: Entity,
        plugin_id: crate::plugin::PluginId,
        form_id: u32,
        form: crate::server::game::forms::Form,
    },
    CloseForms {
        entity: Entity,
    },
    /// Shown when the plugin's call returned (`server::game::shown`).
    Show {
        entity: Entity,
        plugin_id: crate::plugin::PluginId,
        show: crate::server::game::shown::Show,
    },
}

impl PluginAction {
    /// The player it is about, if it is about one.
    pub fn player_mut(&mut self) -> Option<&mut Entity> {
        match self {
            Self::SendMessage { entity, .. }
            | Self::Teleport { entity, .. }
            | Self::GiveItem { entity, .. }
            | Self::Kick { entity, .. }
            | Self::ShowForm { entity, .. }
            | Self::CloseForms { entity }
            | Self::Show { entity, .. } => Some(entity),
            Self::SetBlock { .. } => None,
        }
    }
}

/// Event kind for subscription filtering (host-side only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Tick,
    PlayerJoin,
    PlayerChat,
    BlockBreak,
    BlockPlace,
    Timer,
    PlayerMove,
    PlayerJump,
    PlayerToggleSneak,
    PlayerToggleSprint,
    PlayerQuit,
    PlayerHeldSlotChange,
    PlayerStartBreak,
    PlayerInteractBlock,
    PlayerItemUse,
    PlayerSwing,
    FormResponse,
    ClientMessage,
}

/// Internal event representation carrying Entity references.
/// These are dispatched as individual typed WIT export calls by the PluginManager.
#[derive(Debug, Clone)]
pub enum ServerEvent {
    Tick {
        tick_id: u64,
    },
    PlayerJoin {
        entity: Entity,
        player_id: String,
        username: String,
    },
    PlayerChat {
        entity: Entity,
        player_id: String,
        message: String,
    },
    BlockBreak {
        entity: Entity,
        player_id: String,
        position: (i32, i32, i32),
        block_id: u32,
    },
    BlockPlace {
        entity: Entity,
        player_id: String,
        position: (i32, i32, i32),
        block_id: u32,
        /// The clicked block and face the placement came from.
        clicked: (i32, i32, i32),
        face: u8,
    },
    /// A plugin timer fired. Delivered only to `plugin_id`, the plugin that set it.
    Timer {
        id: u64,
        plugin_id: crate::plugin::PluginId,
    },
    PlayerMove {
        entity: Entity,
        from: (f64, f64, f64),
        to: (f64, f64, f64),
    },
    PlayerJump {
        entity: Entity,
    },
    PlayerToggleSneak {
        entity: Entity,
        is_sneaking: bool,
    },
    PlayerToggleSprint {
        entity: Entity,
        is_sprinting: bool,
    },
    PlayerQuit {
        entity: Entity,
    },
    PlayerHeldSlotChange {
        entity: Entity,
        old_slot: u8,
        new_slot: u8,
    },
    PlayerStartBreak {
        entity: Entity,
        position: (i32, i32, i32),
        face: u8,
    },
    PlayerInteractBlock {
        entity: Entity,
        position: (i32, i32, i32),
        face: u8,
    },
    PlayerItemUse {
        entity: Entity,
    },
    PlayerSwing {
        entity: Entity,
    },
    /// What became of a form a player was shown. Delivered only to
    /// `plugin_id`, the plugin that showed it.
    FormResponse {
        entity: Entity,
        plugin_id: crate::plugin::PluginId,
        form_id: u32,
        answer: crate::server::game::forms::Answer,
    },
    /// A client's answer to something a plugin showed. Delivered to `plugin_id`,
    /// or to every plugin that listens when there is none.
    ClientMessage {
        entity: Entity,
        plugin_id: Option<crate::plugin::PluginId>,
        message: crate::server::game::shown::ClientMessage,
    },
}

impl ServerEvent {
    pub fn kind(&self) -> EventKind {
        match self {
            ServerEvent::Tick { .. } => EventKind::Tick,
            ServerEvent::PlayerJoin { .. } => EventKind::PlayerJoin,
            ServerEvent::PlayerChat { .. } => EventKind::PlayerChat,
            ServerEvent::BlockBreak { .. } => EventKind::BlockBreak,
            ServerEvent::BlockPlace { .. } => EventKind::BlockPlace,
            ServerEvent::Timer { .. } => EventKind::Timer,
            ServerEvent::PlayerMove { .. } => EventKind::PlayerMove,
            ServerEvent::PlayerJump { .. } => EventKind::PlayerJump,
            ServerEvent::PlayerToggleSneak { .. } => EventKind::PlayerToggleSneak,
            ServerEvent::PlayerToggleSprint { .. } => EventKind::PlayerToggleSprint,
            ServerEvent::PlayerQuit { .. } => EventKind::PlayerQuit,
            ServerEvent::PlayerHeldSlotChange { .. } => EventKind::PlayerHeldSlotChange,
            ServerEvent::PlayerStartBreak { .. } => EventKind::PlayerStartBreak,
            ServerEvent::PlayerInteractBlock { .. } => EventKind::PlayerInteractBlock,
            ServerEvent::PlayerItemUse { .. } => EventKind::PlayerItemUse,
            ServerEvent::PlayerSwing { .. } => EventKind::PlayerSwing,
            ServerEvent::FormResponse { .. } => EventKind::FormResponse,
            ServerEvent::ClientMessage { .. } => EventKind::ClientMessage,
        }
    }
}

/// A buffer of events that occurred during the current tick.
/// This is drained by the PluginManager and dispatched to WASM plugins.
#[derive(Resource, Default)]
pub struct EventBuffer {
    events: Vec<ServerEvent>,
}

impl EventBuffer {
    pub fn push(&mut self, event: ServerEvent) {
        self.events.push(event);
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn drain(&mut self) -> Vec<ServerEvent> {
        std::mem::take(&mut self.events)
    }
}

/// A queue of actions requested by plugins or internal logic.
/// These are processed in the post-simulation phase.
#[derive(Resource, Default)]
pub struct ActionQueue {
    actions: Vec<PluginAction>,
}

impl ActionQueue {
    pub fn push(&mut self, action: PluginAction) {
        self.actions.push(action);
    }

    pub fn drain(&mut self) -> Vec<PluginAction> {
        std::mem::take(&mut self.actions)
    }

    /// Takes the actions about `player` out, in order.
    pub fn take_of(&mut self, player: Entity) -> Vec<PluginAction> {
        self.actions
            .extract_if(.., |action| {
                action.player_mut().is_some_and(|named| *named == player)
            })
            .collect()
    }
}
