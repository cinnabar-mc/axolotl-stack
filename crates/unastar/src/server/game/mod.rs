//! ECS-based game server.
//!
//! This module provides the pure ECS server implementation,
//! replacing the legacy Server struct.

pub(crate) mod appearance;
pub mod attributes;
pub(crate) mod block_actors;
mod block_drops;
pub(crate) mod block_update;
pub(crate) mod block_use;
pub(crate) mod blocks;
pub(crate) mod books;
pub(crate) mod boots;
pub(crate) mod bubbles;
#[cfg(test)]
pub(crate) mod capture_replay;
pub(crate) mod chunk_work;
mod chunks;
pub(crate) mod client_packets;
#[cfg(test)]
mod command_order_tests;
#[cfg(test)]
mod command_tests;
pub(crate) mod commands;
#[cfg(test)]
mod conservation;
pub(crate) mod containers;
mod content;
pub(crate) mod copper;
mod crackle;
pub(crate) mod creaking_heart;
pub(crate) mod current_structure;
mod dragon_egg;
pub(crate) mod dried_ghast;
pub mod durability;
pub mod effects;
pub(crate) mod eggs;
pub mod elytra;
pub(crate) mod explosion;
pub(crate) mod falling;
pub(crate) mod farming;
pub(crate) mod fire;
mod flower_pots;
pub mod forms;
pub(crate) mod golem_statue;
mod golems;
pub(crate) mod growth;
pub mod hunger;
pub(crate) mod idle;
mod inventory;
pub mod item_use;
mod items;
pub(crate) mod join;
pub(crate) mod join_data;
pub mod jukebox;
pub(crate) mod liquids;
pub(crate) mod locator;
pub(crate) mod lodestone;
mod loot;
pub(crate) mod maps;
pub(crate) mod mending;
mod mining;
mod movement;
pub(crate) mod nature;
pub(crate) mod operator_blocks;
mod packet_domains;
// The measured BDS packet order; the schedule does not use it until the
// `ordered-packet-apply` change (decision 0045) wires it in.
#[cfg_attr(not(test), allow(dead_code))]
mod packet_order;
pub(crate) mod packet_queues;
mod packets;
mod place_sounds;
pub(crate) mod placement;
#[cfg(test)]
mod placement_capture_tests;
#[cfg(test)]
mod placement_item_tests;
#[cfg(feature = "bedrock-worldgen")]
pub(crate) mod placing;
mod plugins;
pub(crate) mod power;
#[cfg(test)]
mod privilege_tests;
pub(crate) mod random_ticks;
pub(crate) mod redstone;
pub(crate) mod respawn_anchor;
pub(crate) mod roster;
pub(crate) mod scheduled;
pub(crate) mod sculk;
pub mod shown;
pub(crate) mod signs;
pub(crate) mod telemetry;
#[cfg(test)]
pub(crate) mod test_support;
pub(crate) mod trading;
pub mod types;
pub(crate) mod upgraded;
pub(crate) mod utility;
pub(crate) mod vibration;
pub(crate) mod waits;
mod wither;

use std::collections::HashMap;

use bevy_ecs::prelude::*;
pub(crate) use block_drops::{block_drops, drop_block_items, loot_stacks, tile_drops};
pub(crate) use blocks::{commit_block_event, reject_block_event};
pub use commands::ConsoleCommands;
pub(crate) use containers::unpack_carried;
pub use containers::{command_container_slots, command_set_container_slot};
use content::Content;
pub(crate) use growth::pollinate;
pub use inventory::RequestIdAssignments;
pub(crate) use inventory::actor_pick::ActorPickItems;
pub(crate) use inventory::stations::{StationRules, repair::Repairs};
pub(crate) use inventory::{
    FatalInventoryRequest, close_block_window, close_every_window, send_armour_slot, send_offhand,
    send_window,
};
pub(crate) use items::{PICKUP_REACH, item_descriptor, player_box};
pub(crate) use items::{saved_stack, send_slot, world_stack};
pub(crate) use join::{resend_inventory_contents, send_inventory_contents};
use jolyne::WorldTemplate;
use jolyne::valentine::types::{BlockPos, Vec3};
pub(crate) use loot::{LootContext, LootLevel, biome_tags_at};
pub(crate) use movement::InputPace;
pub(crate) use packet_queues::MovementEvents;
pub(crate) use packets::MalformedInput;
pub(crate) use plugins::queue_actions;
use std::collections::HashSet;
use std::sync::Arc;
use tracing::{error, info, warn};

use crate::dimension::portal::end::SeenCredits;
use crate::dimension::travel::{self, exchange};
use crate::dimension::{self, ActorRef, Dimension, DimensionRules, OnlinePlayers, ParkedWorlds};
use crate::ecs::{
    CleanupSet, DimensionTick, EntityLogicSet, NetworkSendSet, PacketApplySet, PhysicsSet,
    TickCounter, UnastarEcs,
};
use crate::entity::bundles::PlayerBundle;
use crate::entity::components::transform::{Position, Rotation};
use crate::entity::components::{
    ActorViewers, ArmourInventory, BreakingState, ChunkRadius, ContainerWindows,
    EnderChestInventory, GameMode, HeldSlot, Inventory, LastBroadcastPosition, MainInventory,
    OffhandSlot, Player, PlayerInput, PlayerName, PlayerSession, PlayerState, PlayerUi, PlayerUuid,
    RuntimeEntityId, SpatialChunk,
};
use crate::entity::dragon::fight::DragonFight;
use crate::entity::mob::persistence::{
    Unsaved, assign_unique_ids, mark_saved, snapshot_with, unsaved_chunks,
};
use crate::entity::spawning::insomnia::TimeSinceRest;
use crate::entity::systems::{
    despawn_dead, despawn_out_of_world, merge_item_entities, tick_age, tick_damage_immunity,
    tick_fire, tick_item_despawn, tick_item_pickup_delay, tick_physics, tick_projectile_lifetime,
};
use crate::network::SessionId;
use crate::registry::addons::Addons;
use crate::registry::{BlockRegistry, ItemRegistry};
use crate::server::broadcast::{
    EntityGrid, broadcast_block_updates, cleanup_despawned_entities, sync_actor_viewers,
    sync_spatial_chunks, tick_block_breaking,
};
use crate::storage::{PlayerData, StoredItemStack};
use crate::world::ChunkManager;
use crate::world::ecs::{
    AwaitingSpawnStatus, BlockBroadcastEvent, ChunkLoadConfig, ChunkLoader, ChunkTickingState,
    ColumnLoads, LastPublisherState, PlayerDespawnedEvent, PlayerSpawnedEvent, StreamStats,
    on_block_changed, register_chunk_systems,
};

// Re-export public types
pub use super::config::ServerConfig;
pub use types::{
    ItemEntityIdCounter, PlayerPersistenceData, PlayerSpawnData, ServerConfigResource,
};

pub(crate) use inventory::stations::enchanting::PlayerEnchanting;

/// The ECS-based game server.
///
/// Thin wrapper around the ECS World and Schedule.
/// All game state lives inside the World as Resources.
pub struct GameServer {
    pub ecs: UnastarEcs,
}

/// How many records a bulk save wrote and how many it failed to write.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SaveCounts {
    pub saved: usize,
    pub failed: usize,
}

/// The loaded chunks a bulk save has to write.
struct ChunksToSave {
    /// The ones it did not come to yet.
    unsaved: Vec<(ActorRef, Unsaved)>,
    /// The ones it copied; nothing changes them meanwhile, so once is enough.
    copied: HashSet<ActorRef>,
    /// What waits in each dimension, for the same reason asked once.
    waits: HashMap<Dimension, waits::Waits>,
    counts: SaveCounts,
}

/// What [`GameServer::save_and_close_storage`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageShutdown {
    pub players_saved: usize,
    /// Players a configured store refused to save; their latest state is lost.
    pub players_failed: usize,
    pub chunks_saved: usize,
    /// Chunks with something to write that storage refused; their unsaved
    /// edits are lost when the process exits.
    pub chunks_failed: usize,
    /// The level data (`level.dat` and the level records) saved, or there
    /// was none to save.
    pub level_saved: bool,
    /// Every attached provider closed (and so flushed) without error.
    pub closed: bool,
}

impl StorageShutdown {
    /// Every save succeeded and every provider closed.
    pub fn is_clean(&self) -> bool {
        self.players_failed == 0 && self.chunks_failed == 0 && self.level_saved && self.closed
    }
}

/// Result of saving one player record to every configured store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlayerSave {
    Saved,
    /// At least one configured store failed.
    Failed,
    /// No player store is configured.
    NoStore,
}

/// The stored game mode of a player: 5 (the wire's `default`) while it follows
/// the world's default, else its own. [`join::own_game_mode`] reads it back.
fn stored_game_mode(world: &World, entity: Entity) -> Option<u8> {
    use crate::entity::player_life::actor_data::ExplicitGameMode;
    let mode = *world.get::<GameMode>(entity)?;
    let default = world.resource::<ServerConfigResource>().0.default_gamemode;
    if mode == default && world.get::<ExplicitGameMode>(entity).is_none() {
        return Some(5);
    }
    Some(match mode {
        GameMode::Survival => 0,
        GameMode::Creative => 1,
        GameMode::Adventure => 2,
        GameMode::Spectator => 6,
    })
}

/// The record a player that leaves is saved with. Whoever takes a leaver's
/// record, to write it now or later, takes it here: a dead one pays its respawn
/// anchor first.
pub(crate) fn record_of_leaver(
    world: &mut World,
    player: Entity,
) -> Option<(uuid::Uuid, PlayerData)> {
    crate::entity::player_life::anchor_spawn::leaves(world, &[player]);
    player_record(world, player)
}

/// The stored state of a player. A player saved while dead is stored as it
/// will respawn (respawn position, full health, fresh hunger, full air), so
/// it never reloads with zero health.
pub(crate) fn player_record(world: &World, entity: Entity) -> Option<(uuid::Uuid, PlayerData)> {
    use crate::entity::components::{Experience, Health, Hunger};
    let uuid = world.get::<PlayerUuid>(entity)?.0;
    let dead = world
        .get::<crate::entity::player_life::Dead>(entity)
        .is_some();
    let (dimension, position) = if dead {
        crate::entity::player_life::respawn::saved_at(world, entity)
    } else {
        let position = crate::entity::player_life::sleep::saved_eye(world, entity)
            .or_else(|| crate::entity::riding::saved_eye(world, entity))
            .unwrap_or(world.get::<Position>(entity)?.0);
        (Dimension::of(world), position)
    };
    let rotation = world.get::<Rotation>(entity)?;
    let mut health = world.get::<Health>(entity).cloned().unwrap_or_default();
    let hunger = if dead {
        Hunger::default()
    } else {
        world.get::<Hunger>(entity).cloned().unwrap_or_default()
    };
    if dead {
        // It comes back without its effects, and so without a Health Boost.
        let boost = world
            .get::<crate::entity::effects::EffectModifiers>(entity)
            .map_or(0.0, |modifiers| modifiers.health_boost);
        health.max = (health.max - boost).max(1.0);
        health.current = health.max;
    }
    let experience = world.get::<Experience>(entity).cloned().unwrap_or_default();
    let anchor = crate::entity::player_life::anchor_spawn::AnchorSpawn::of(world, entity);
    let inventory = world.get::<MainInventory>(entity);
    let armour = world.get::<ArmourInventory>(entity);
    let mut data = PlayerData {
        uuid: uuid.to_string(),
        position: position.to_array(),
        rotation: [rotation.yaw, rotation.pitch],
        dimension: dimension.wire(),
        game_mode: stored_game_mode(world, entity)?,
        health: health.current,
        max_health: health.max,
        food: hunger.food_level,
        saturation: hunger.saturation,
        exhaustion: hunger.exhaustion,
        experience: experience.level,
        experience_progress: experience.progress,
        spawn_point: world
            .get::<crate::entity::player_life::respawn::PlayerSpawnPoint>(entity)
            .map(|point| point.position.to_array()),
        spawn_bed: world
            .get::<crate::entity::player_life::respawn::PlayerSpawnPoint>(entity)
            .and_then(|point| point.bed)
            .filter(|_| anchor.is_none())
            .map(|bed| bed.to_array()),
        spawn_anchor: anchor.map(|spawn| spawn.anchor.to_array()),
        spawn_dimension: anchor.map_or(0, |spawn| spawn.dimension.wire()),
        tags: world
            .get::<crate::entity::components::Tags>(entity)
            .map(|tags| tags.0.clone())
            .unwrap_or_default(),
        unlocked_recipes: world
            .get::<crate::command::exec::UnlockedRecipes>(entity)
            .map(|recipes| recipes.0.clone()),
        unique_id: world
            .get::<crate::world::scoreboard::PlayerUniqueId>(entity)
            .map(|id| id.0),
        air: world
            .get::<crate::entity::player_life::breath::PlayerBreath>(entity)
            .filter(|_| !dead)
            .map_or(crate::storage::default_air(), |breath| {
                // A pack's player can have more; the record keeps vanilla's.
                let (least, most) = (crate::storage::LOWEST_AIR, crate::storage::default_air());
                breath.air.clamp(least, most)
            }),
        inventory: inventory
            .map(|inventory| inventory.0.slots().iter().map(Into::into).collect())
            .unwrap_or_default(),
        armour: std::array::from_fn(|i| {
            armour
                .map(|armour| (&armour.slots()[i]).into())
                .unwrap_or_default()
        }),
        offhand: world
            .get::<OffhandSlot>(entity)
            .map(|slot| (&slot.0).into())
            .unwrap_or_default(),
        cursor: world
            .get::<PlayerUi>(entity)
            .map(|ui| ui.cursor().into())
            .unwrap_or_default(),
        ui: world
            .get::<PlayerUi>(entity)
            .map(saved_ui)
            .unwrap_or_default(),
        enchanting_seed: world
            .get::<PlayerEnchanting>(entity)
            .map(|enchanting| enchanting.seed),
        time_since_rest: world
            .get::<TimeSinceRest>(entity)
            .filter(|_| !dead)
            .map_or(0, |rest| rest.0),
        screens: world
            .get::<client_packets::screens::ScreenOptions>(entity)
            .copied()
            .unwrap_or_default(),
        seen_credits: world.get::<SeenCredits>(entity).is_some(),
        effects: if dead {
            Vec::new()
        } else {
            crate::entity::effects::saved::stored(world, entity)
        },
        absorption: if dead {
            0.0
        } else {
            crate::entity::effects::absorption(world, entity)
        },
        taken_from_bds: world
            .get::<crate::server::bds_players::TakenFromBds>(entity)
            .map(|taken| taken.0.clone())
            .unwrap_or_default(),
        held_slot: world
            .get::<HeldSlot>(entity)
            .map(|slot| slot.0)
            .unwrap_or(0),
        ender_chest: world
            .get::<EnderChestInventory>(entity)
            .map(|ender| ender.0.slots().iter().map(Into::into).collect())
            .unwrap_or_default(),
    };
    let mended = data.mend();
    if !mended.is_empty() {
        error!(%uuid, fields = ?mended, "A player has numbers that are not finite; saving a new player's");
    }
    Some((uuid, data))
}

/// The stacks a player has in a crafting grid or station, by UI slot; empty
/// when there are none. The cursor is saved on its own.
fn saved_ui(ui: &PlayerUi) -> Vec<StoredItemStack> {
    let slots = ui.0.slots().iter().enumerate();
    let besides_cursor = |(slot, stack): (usize, &crate::item::ItemStack)| {
        if slot == crate::entity::components::CURSOR_SLOT {
            StoredItemStack::default()
        } else {
            stack.into()
        }
    };
    let saved: Vec<StoredItemStack> = slots.map(besides_cursor).collect();
    if saved.iter().all(|stack| stack.count == 0) {
        Vec::new()
    } else {
        saved
    }
}

/// Resolve every saved slot before assigning identities or publishing player state.
fn restore_items(
    saved: &mut PlayerData,
    items: &ItemRegistry,
) -> crate::storage::StorageResult<(
    MainInventory,
    ArmourInventory,
    OffhandSlot,
    PlayerUi,
    EnderChestInventory,
)> {
    let mut main = Vec::with_capacity(36);
    for item in std::mem::take(&mut saved.inventory) {
        main.push(item.restore(items)?);
    }
    main.resize_with(36, crate::item::ItemStack::empty);
    let [head, chest, legs, feet] =
        std::mem::take(&mut saved.armour).map(|item| item.restore(items));
    let armour_items = [head?, chest?, legs?, feet?];
    let offhand = std::mem::take(&mut saved.offhand).restore(items)?;
    let cursor = std::mem::take(&mut saved.cursor).restore(items)?;
    let mut ender = Vec::with_capacity(crate::entity::components::ENDER_CHEST_SIZE);
    for item in std::mem::take(&mut saved.ender_chest) {
        ender.push(item.restore(items)?);
    }
    ender.resize_with(
        crate::entity::components::ENDER_CHEST_SIZE,
        crate::item::ItemStack::empty,
    );

    let mut main = MainInventory(Inventory::from_slots(main));
    let mut armour = ArmourInventory::default();
    // Only armour goes on by a client's hand, but commands put anything on a
    // head, and a pack can turn what somebody wears into something else. What
    // was saved in a slot stays there until it is taken out.
    for (slot, item) in armour_items.into_iter().enumerate() {
        armour
            .inventory_mut()
            .set_item(slot, item)
            .expect("four saved armour slots");
    }
    let offhand = OffhandSlot(offhand.into_slot());
    let mut ui = PlayerUi::default();
    ui.set_cursor(cursor);
    // No window is open now: what a crafting grid or station held goes back to
    // the inventory. A stack that does not fit waits in its UI slot
    // until its screen opens.
    for (slot, item) in std::mem::take(&mut saved.ui).into_iter().enumerate() {
        let item = item.restore(items)?;
        if slot == crate::entity::components::CURSOR_SLOT || item.is_empty() {
            continue;
        }
        let (_, leftover) = main.0.add_item(item);
        ui.0.set_item(slot, leftover).map_err(|_| {
            crate::storage::StorageError::Deserialization(format!("invalid saved UI slot {slot}"))
        })?;
    }
    Ok((
        main,
        armour,
        offhand,
        ui,
        EnderChestInventory(Inventory::from_slots(ender)),
    ))
}

/// Whether the stations' rules can be compiled for these items: asked before
/// a server takes the items of a pack.
pub(crate) fn check_station_rules(items: &ItemRegistry) -> Result<(), String> {
    inventory::stations::StationRules::compile(items)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

impl GameServer {
    pub fn new() -> Self {
        Self::with_config(ServerConfig::default())
    }

    pub fn with_config(config: ServerConfig) -> Self {
        Self::with_addons(config, Addons::default())
    }

    /// A server whose data are the vanilla ones with `addons` laid over them.
    pub fn with_addons(config: ServerConfig, mut addons: Addons) -> Self {
        let content = Content::of(&mut addons, config.block_network_ids);
        for problem in addons.problems() {
            warn!("Behaviour pack: {problem}");
        }

        let mut world_template = WorldTemplate::default();
        // The first position of a player and the block of the world spawn: on the
        // ground of a flat world, else on the platform of a void one.
        let (eyes, block) = match config.world.generator.flat_surface() {
            Some(y) => (y as f32 + crate::entity::PLAYER_EYE_HEIGHT as f32, y),
            None => (17.0, 17),
        };
        world_template.start_game_template.position = Vec3 {
            x: 0.5,
            y: eyes,
            z: 0.5,
        };
        world_template
            .start_game_template
            .settings
            .default_spawn_block_position = BlockPos {
            x: 0,
            y: block,
            z: 0,
        };
        world_template
            .start_game_template
            .settings
            .spawn_settings
            .dimension = config.world.dimension;
        world_template
            .start_game_template
            .enable_item_stack_net_manager = true;
        world_template
            .start_game_template
            .movement_settings
            .server_authoritative_block_breaking = true;
        // As BDS: a client told so sends no sound of its own, and one that does is thrown
        // out (`client_packets::throw_out`).
        world_template
            .start_game_template
            .network_permissions
            .server_auth_sound_enabled = true;
        join::as_bds(&mut world_template.start_game_template);
        world_template
            .start_game_template
            .settings
            .server_chunk_tick_range = config.simulation_distance;
        content.advertise(&mut world_template);
        world_template
            .start_game_template
            .block_network_ids_are_hashes = config.block_network_ids.is_hashed();
        world_template.jigsaw_structures = Arc::new(join_data::jigsaw_structures());

        // Difficulty from the config, Bedrock's default game rules and a
        // fresh clock, until `world::level_data` restores the saved ones.
        let difficulty = config.difficulty;
        let game_rules = crate::world::rules::GameRules::default();
        let world_time = crate::world::rules::WorldTime::default();
        let start_game_state = crate::world::rules::StartGameWorldState::default();
        start_game_state.publish(world_time, difficulty, &game_rules);
        start_game_state.apply(&mut world_template.start_game_template);

        let world_template = Arc::new(world_template);
        let runs = config.world.runs();
        let home = runs[0];
        let mut ecs = UnastarEcs::new();

        // What belongs to the server and not to one dimension
        // (`dimension::scope` lists it all).
        content.install(ecs.world_mut());
        ecs.world_mut()
            .insert_resource(types::ServerWorldTemplate(world_template.clone()));
        ecs.world_mut()
            .insert_resource(ServerConfigResource(config.clone()));
        ecs.world_mut().insert_resource(
            crate::command::exec::OperatorList::new(config.operators.clone())
                .with_newcomers(config.default_player_permission_level),
        );
        ecs.world_mut().insert_resource(difficulty);
        ecs.world_mut().insert_resource(game_rules);
        ecs.world_mut().insert_resource(world_time);
        ecs.world_mut().insert_resource(start_game_state);
        ecs.world_mut()
            .insert_resource(roster::OnlineRoster::default());
        ecs.world_mut().init_resource::<OnlinePlayers>();
        ecs.world_mut()
            .init_resource::<crate::world::clock::ClockSync>();
        ecs.world_mut().insert_resource(ItemEntityIdCounter(100000));
        maps::install(ecs.world_mut());
        ecs.world_mut().init_resource::<StreamStats>();
        // Player damage, death and respawn; players respawn where the
        // template spawns them until the runtime resolves the world spawn.
        crate::entity::player_life::install(
            ecs.world_mut(),
            crate::server::connect::spawn_to_dvec3(&world_template.start_game_template.position),
        );

        // A server configured to run another dimension runs only that one.
        let rules = if home == Dimension::Overworld {
            DimensionRules::vanilla(home)
        } else {
            DimensionRules::alone(home)
        };
        ecs.world_mut().insert_resource(dimension::Home);
        ecs.world_mut()
            .insert_resource(ParkedWorlds::new(runs, Self::build_world));
        let mut chunks = ChunkManager::new(config.world);
        let blocks = &ecs.world().resource::<types::BlockRegistryResource>().0;
        if blocks.has_added() {
            chunks.set_added_blocks(Arc::clone(blocks));
        }
        Self::install_dimension(&mut ecs, home, rules, chunks, &config);

        info!("Registries loaded");
        Self { ecs }
    }

    /// The world of `dimension`, for a server whose current world is `current`.
    fn build_world(current: &World, dimension: Dimension) -> World {
        let config = &current.resource::<ServerConfigResource>().0;
        let own = config
            .world
            .beside(dimension)
            .expect("only dimensions that are switched on are entered");
        info!(%dimension, generator = ?own.generator, bounds = ?own.bounds, "Dimension opened");
        let chunks = current.resource::<ChunkManager>().sibling(dimension, own);
        let mut ecs = UnastarEcs::new();
        let rules = DimensionRules::vanilla(dimension);
        Self::install_dimension(&mut ecs, dimension, rules, chunks, config);
        ecs.into_world()
    }

    /// Everything a dimension's world has for itself: its chunks and queues,
    /// its observers and its schedule.
    ///
    /// It must not read or insert a server-wide resource: the Overworld has
    /// them by now, but in another dimension's world they arrive only after
    /// it is built ([`dimension::within`]), so that would panic there or bring
    /// a second one. What a system needs of them it reads when it runs, and
    /// what is compiled from them belongs to [`Content`]. The test
    /// `nested_dimensions_keep_their_own_things_and_share_the_servers` builds
    /// all three.
    fn install_dimension(
        ecs: &mut UnastarEcs,
        dimension: Dimension,
        rules: DimensionRules,
        mut chunks: ChunkManager,
        config: &ServerConfig,
    ) {
        if dimension == Dimension::TheEnd
            && let Some(fight) = DragonFight::of(&chunks.world_config().generator)
        {
            ecs.world_mut().insert_resource(fight);
        }
        chunks.set_build_range(rules.build.clone());
        ecs.world_mut().insert_resource(dimension);
        ecs.world_mut().insert_resource(rules);
        ecs.world_mut().insert_resource(chunks);
        ecs.world_mut().insert_resource(ChunkLoadConfig {
            dimension: dimension.wire(),
            ..ChunkLoadConfig::from_server_config(config)
        });
        ecs.world_mut().init_resource::<ColumnLoads>();
        ecs.world_mut()
            .init_resource::<crate::world::light::WorldLight>();
        ecs.world_mut().init_resource::<ChunkTickingState>();
        ecs.world_mut()
            .init_resource::<bevy_ecs::message::Messages<BlockBroadcastEvent>>();
        ecs.world_mut()
            .init_resource::<bevy_ecs::message::Messages<PlayerSpawnedEvent>>();
        ecs.world_mut()
            .init_resource::<bevy_ecs::message::Messages<PlayerDespawnedEvent>>();
        ecs.world_mut()
            .init_resource::<bevy_ecs::message::Messages<crate::entity::mob::state::MateRequest>>();
        ecs.world_mut()
            .init_resource::<crate::entity::EntityRandom>();
        ecs.world_mut().insert_resource(EntityGrid::default());

        // Per-domain packet queues and event buffers
        ecs.world_mut().init_resource::<commands::PendingCommands>();
        ecs.world_mut().init_resource::<commands::CommandOrder>();
        ecs.world_mut()
            .init_resource::<packet_queues::MovementPacketQueue>();
        ecs.world_mut()
            .init_resource::<packet_queues::BlockPacketQueue>();
        ecs.world_mut()
            .init_resource::<packet_queues::InventoryPacketQueue>();
        ecs.world_mut()
            .init_resource::<packet_queues::ChatPacketQueue>();
        ecs.world_mut()
            .init_resource::<packet_queues::ChunkPacketQueue>();
        ecs.world_mut()
            .init_resource::<packet_queues::MovementEvents>();
        ecs.world_mut()
            .init_resource::<crate::server::player_view::RelayedMoves>();
        ecs.world_mut()
            .init_resource::<crate::entity::vehicle::steer::SteerReports>();
        ecs.world_mut()
            .init_resource::<packet_queues::InventoryEvents>();
        ecs.world_mut().init_resource::<packet_queues::ChatEvents>();
        ecs.world_mut()
            .init_resource::<crate::entity::mob::interaction::actions::MobActionQueue>();
        ecs.world_mut()
            .init_resource::<crate::entity::projectile::ThrowQueue>();
        ecs.world_mut().init_resource::<item_use::ItemUseQueue>();
        ecs.world_mut()
            .init_resource::<crate::entity::player_life::respawn::RespawnQueue>();
        crate::entity::player_life::sleep::install_dimension(ecs.world_mut());

        ecs.world_mut().add_observer(on_block_changed);
        crate::world::scoreboard::install(ecs.world_mut());
        ecs.world_mut()
            .init_resource::<containers::BlockContainers>();
        ecs.world_mut()
            .add_observer(containers::register_chunk_tickers);
        ecs.world_mut().add_observer(containers::forget_replaced);
        ecs.world_mut()
            .add_observer(jukebox::drop_record_when_replaced);
        utility::install(ecs.world_mut());
        golem_statue::install(ecs.world_mut());
        vibration::install(ecs.world_mut());
        creaking_heart::install(ecs.world_mut());
        lodestone::install(ecs.world_mut());
        operator_blocks::install(ecs.world_mut());
        maps::install_dimension(ecs.world_mut());
        power::install(ecs.world_mut());
        redstone::install(ecs.world_mut());
        chunk_work::install(ecs.world_mut());
        ecs.world_mut().add_observer(waits::take_up);
        ecs.world_mut()
            .init_resource::<crate::world::weather::lightning::RodPulses>();
        ecs.world_mut()
            .add_observer(crate::world::weather::lightning::rods_loaded);
        ecs.world_mut()
            .init_resource::<crate::entity::mob::ai::FlightBudget>();
        ecs.world_mut()
            .init_resource::<crate::entity::mob::ai::WalkBudget>();
        ecs.world_mut().init_resource::<fire::FireTicks>();
        ecs.world_mut().init_resource::<fire::FireRandom>();
        ecs.world_mut()
            .init_resource::<dimension::portal::PortalWork>();
        ecs.world_mut()
            .init_resource::<dimension::portal::end::LostFrames>();
        ecs.world_mut()
            .init_resource::<dimension::portal::gateway::Gateways>();
        ecs.world_mut()
            .add_observer(dimension::portal::gateway::note_loaded);
        ecs.world_mut()
            .add_observer(dimension::portal::end::note_frame);
        ecs.world_mut().add_observer(fire::note_fire);
        ecs.world_mut()
            .init_resource::<growth::sniffer_egg::EggTicks>();
        ecs.world_mut().add_observer(growth::sniffer_egg::note_egg);
        ecs.world_mut()
            .add_observer(growth::sniffer_egg::note_loaded);
        ecs.world_mut()
            .add_observer(crate::entity::mob::leash::knot::break_with_fence);
        ecs.world_mut()
            .add_observer(crate::entity::painting::watch_walls);
        ecs.world_mut()
            .insert_resource(crate::entity::mob::village::poi::PointsOfInterest::new(
                BlockRegistry::vanilla(),
            ));
        ecs.world_mut()
            .add_observer(crate::entity::mob::village::poi::note_change);
        ecs.world_mut()
            .init_resource::<crate::entity::mob::village::settlement::Villages>();
        register_chunk_systems(ecs.schedule_mut());
        // What players stand on beside blocks, once for all inputs of the tick.
        ecs.world_mut()
            .init_resource::<crate::entity::solid::Solids>();
        ecs.schedule_mut()
            .add_systems(crate::entity::solid::collect.before(PacketApplySet));
        ecs.schedule_mut().add_systems(
            (exchange::repeat_old_view, exchange::repeat_view)
                .in_set(crate::ecs::ChunkSet)
                .before(crate::world::ecs::systems::send_chunk_publisher_updates),
        );

        // Domain systems in PacketApplySet (movement, inventory, chunks run parallel)
        ecs.schedule_mut().add_systems(
            (
                movement::apply_movement,
                inventory::apply_inventory,
                chunks::apply_chunk_requests,
                commands::apply_chat_and_commands,
            )
                .in_set(PacketApplySet),
        );
        // An input that starts a riptide spin wears the trident, where it was drawn:
        // before this tick's inventory moves it or another item is used.
        ecs.schedule_mut().add_systems(
            crate::entity::projectile::trident::pay_for_spins
                .in_set(PacketApplySet)
                .after(movement::apply_movement)
                .before(inventory::apply_inventory)
                .before(blocks::apply_block_actions),
        );
        // Gliding needs a usable elytra and wears it, before the tick's input moves
        // the player: the one whose wear ends the glide already falls.
        ecs.schedule_mut().add_systems(
            elytra::tick_gliding
                .in_set(PacketApplySet)
                .before(movement::apply_movement),
        );
        // The sneak a shield needs counts this tick's input before any hit
        // of the tick: players' attacks and `/damage` (`run_commands`, after
        // them) here, mobs and projectiles in the later sets.
        ecs.schedule_mut().add_systems(
            item_use::shield::count_sneak_ticks
                .in_set(PacketApplySet)
                .after(movement::apply_movement)
                .before(crate::entity::mob::interaction::actions::apply_mob_actions)
                .before(commands::run_commands),
        );
        // Command requests that arrived ahead of their player's inputs run
        // before every input system, like BDS (`commands::CommandOrder`).
        ecs.schedule_mut().add_systems(
            commands::run_early_commands
                .in_set(PacketApplySet)
                .before(movement::apply_movement)
                .before(inventory::apply_inventory),
        );
        // Exclusive block system runs after movement (which forwards block actions)
        ecs.schedule_mut().add_systems(
            blocks::apply_block_actions
                .in_set(PacketApplySet)
                .after(movement::apply_movement),
        );
        // Riders that sneak or ask to leave get off after this tick's input,
        // before anyone uses a mob.
        ecs.schedule_mut().add_systems(
            crate::entity::riding::requests::apply_requests
                .in_set(PacketApplySet)
                .after(movement::apply_movement)
                .before(crate::entity::mob::interaction::actions::apply_mob_actions),
        );
        // What the riders' inputs mean for their mounts.
        ecs.world_mut()
            .init_resource::<crate::entity::mob::mounts::steer::DriverInputs>();
        ecs.schedule_mut().add_systems(
            (
                crate::entity::mob::mounts::steer::hear_drivers,
                crate::entity::riding::dash::dash_on_release,
            )
                .chain()
                .in_set(PacketApplySet)
                .after(crate::entity::riding::requests::apply_requests)
                .before(crate::entity::mob::interaction::actions::apply_mob_actions),
        );
        // Player attacks/interactions with mobs (exclusive), after inventory
        // so the held item reflects this tick's slot changes.
        ecs.schedule_mut().add_systems(
            crate::entity::mob::interaction::actions::apply_mob_actions
                .in_set(PacketApplySet)
                .after(inventory::apply_inventory)
                .after(blocks::apply_block_actions),
        );
        // What players tell NPCs, whose commands run before the players' own.
        ecs.schedule_mut().add_systems(
            crate::entity::mob::npc::dialogue::apply_npc_inputs
                .in_set(PacketApplySet)
                .after(crate::entity::mob::interaction::actions::apply_mob_actions)
                .before(commands::run_commands),
        );
        // Air use of the held item (eating, throwing), after the inventory
        // so the held slot reflects this tick's changes; thrown items it
        // queued fly the same tick.
        ecs.schedule_mut().add_systems(
            (
                item_use::apply_item_use,
                crate::entity::projectile::apply_throws,
            )
                .chain()
                .in_set(PacketApplySet)
                .after(inventory::apply_inventory)
                .after(blocks::apply_block_actions),
        );
        // Commands run with the whole world, after this tick's movement,
        // inventory and block/mob actions were applied.
        ecs.schedule_mut().add_systems(
            commands::run_commands
                .in_set(PacketApplySet)
                .after(commands::apply_chat_and_commands)
                .after(crate::entity::mob::interaction::actions::apply_mob_actions)
                .after(crate::entity::projectile::apply_throws),
        );
        // Consolidate per-domain events into main EventBuffer after all domain systems
        ecs.schedule_mut().add_systems(
            packet_queues::consolidate_domain_events
                .in_set(PacketApplySet)
                .after(blocks::apply_block_actions)
                .after(inventory::apply_inventory)
                .after(chunks::apply_chunk_requests)
                .after(commands::apply_chat_and_commands),
        );
        // The state a player joining this tick finds the others in.
        ecs.schedule_mut().add_systems(
            crate::entity::player_life::actor_data::announce_players
                .in_set(PacketApplySet)
                .before(movement::apply_movement),
        );
        // What this tick's movement inputs ask for beyond the position
        // (sprint, swim and glide, `MOVING`, exhaustion), with the world at
        // hand; their plugin events join this tick's.
        ecs.schedule_mut().add_systems(
            crate::entity::player_life::motion::settle_moves
                .in_set(PacketApplySet)
                .after(movement::apply_movement)
                .before(packet_queues::consolidate_domain_events),
        );
        ecs.schedule_mut().add_systems(
            crate::entity::player_life::spread::answer_first_joins.in_set(PacketApplySet),
        );
        // Respawn requests from dead players, after the movement system has
        // applied this tick's input.
        ecs.schedule_mut().add_systems(
            crate::entity::player_life::respawn::apply_respawn_requests
                .in_set(PacketApplySet)
                .after(movement::apply_movement),
        );

        // Target-nearby sensors read where the targets stand before the
        // mobs' AI and their group changes apply at once: BDS 1.26.51's
        // creeper lit the tick after it took its target and put its fuse
        // out on the tick its target left (`sweep.py creeper`).
        ecs.schedule_mut().add_systems(
            (
                crate::entity::mob::life::sensors::tick_target_nearby_sensors,
                crate::entity::definition::apply_pending_definitions,
                crate::entity::mob::derive_mob_state,
                tick_physics,
            )
                .chain()
                .in_set(PhysicsSet),
        );
        // Riders loaded with their mount sit down before anything moves, and
        // every rider follows its mount's move.
        ecs.schedule_mut().add_systems((
            crate::entity::riding::persist::seat_restored_riders
                .in_set(PhysicsSet)
                .before(crate::entity::mob::life::sensors::tick_target_nearby_sensors),
            // So do projectiles find who threw them.
            crate::entity::mob::persistence::loose::reunite_owners
                .in_set(PhysicsSet)
                .before(crate::entity::projectile::tick_projectiles),
            crate::entity::riding::seat_riders
                .in_set(PhysicsSet)
                .after(tick_physics)
                .before(crate::entity::projectile::tick_projectiles),
            // Boats and minecarts move by their own rules, then seat riders.
            crate::entity::vehicle::tick_vehicles
                .in_set(PhysicsSet)
                .after(tick_physics)
                .before(crate::entity::riding::seat_riders),
        ));
        // A client that predicts its mount is corrected after the mount moved.
        ecs.schedule_mut()
            .add_systems((crate::entity::mob::mounts::steer::correct_predictions
                .in_set(PhysicsSet)
                .after(crate::entity::riding::seat_riders),));
        // Wall climbers show whether their move climbed.
        ecs.schedule_mut().add_systems(
            crate::entity::mob::ai::sync_wall_climbing
                .in_set(PhysicsSet)
                .after(tick_physics),
        );
        // Projectiles fly after the living bodies moved.
        ecs.schedule_mut().add_systems(
            crate::entity::projectile::tick_projectiles
                .in_set(PhysicsSet)
                .after(tick_physics),
        );
        // Tridents on their way back, and players a trident takes along.
        ecs.schedule_mut().add_systems(
            crate::entity::projectile::trident::tick_tridents
                .in_set(PhysicsSet)
                .after(crate::entity::projectile::tick_projectiles),
        );
        // The actors without a flight of their own: clouds (after the
        // potions that leave them), rockets and thrown eyes; those without
        // any state end at once.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::projectile::end_strays,
                crate::entity::projectile::cloud::tick_clouds,
                crate::entity::projectile::firework::tick_rockets,
                crate::entity::projectile::eye::tick_eyes,
                crate::entity::projectile::ominous::tick_item_spawners,
            )
                .chain()
                .in_set(PhysicsSet)
                .after(crate::entity::projectile::tick_projectiles),
        );
        // Fishing hooks fly and bob by their own rules, after the rest moved.
        ecs.schedule_mut().add_systems(
            item_use::fishing::tick_fishing_hooks
                .in_set(PhysicsSet)
                .after(crate::entity::projectile::tick_projectiles),
        );
        // Stomp goals decide by where the mob stands after its move.
        ecs.schedule_mut().add_systems(
            crate::entity::mob::ai::tick_stomp_attacks
                .in_set(PhysicsSet)
                .after(tick_physics),
        );
        // A charging vex hits by where it stands after its move.
        ecs.schedule_mut().add_systems(
            crate::entity::mob::ai::tick_charge_hits
                .in_set(PhysicsSet)
                .after(tick_physics),
        );
        // Whoever stands on turtle eggs may break one.
        ecs.schedule_mut()
            .add_systems(eggs::tread.in_set(PhysicsSet).after(tick_physics));
        // The slime classes report leaving the ground and landing.
        ecs.schedule_mut().add_systems(
            crate::entity::mob::ai::hop::report_ground_changes
                .in_set(PhysicsSet)
                .after(tick_physics),
        );
        // Mob AI turns goals into rotation and velocity before the physics
        // step integrates them; pushing separates overlapping mobs.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::mob::ai::tick_mob_ai,
                crate::entity::mob::ai::push_mobs,
            )
                .chain()
                .in_set(PhysicsSet)
                .after(crate::entity::mob::derive_mob_state)
                .before(tick_physics),
        );
        // Shulkers stay in their place whatever pushed them, and open and
        // shut their shells.
        ecs.schedule_mut().add_systems(
            crate::entity::mob::life::shulker::tick_shulkers
                .in_set(PhysicsSet)
                .after(crate::entity::mob::ai::push_mobs)
                .before(tick_physics),
        );
        // Leads pull and break on top of the motion the AI chose.
        ecs.schedule_mut().add_systems(
            crate::entity::mob::leash::tick_leashes
                .in_set(PhysicsSet)
                .after(crate::entity::mob::ai::push_mobs)
                .before(tick_physics),
        );
        // Players kick balls and liquids lift what floats, before they move.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::mob::ai::ball::kick_balls,
                crate::entity::mob::mounts::buoyancy::float_mobs,
            )
                .chain()
                .in_set(PhysicsSet)
                .after(crate::entity::mob::ai::push_mobs)
                .before(tick_physics),
        );
        // Stage markers inside the physics set (see `TickStages`).
        ecs.schedule_mut().add_systems((
            crate::ecs::stage_marker("physics: mob ai")
                .in_set(PhysicsSet)
                .after(crate::entity::mob::derive_mob_state)
                .before(crate::entity::mob::ai::tick_mob_ai),
            crate::ecs::stage_marker("physics: bodies")
                .in_set(PhysicsSet)
                .after(crate::entity::mob::ai::push_mobs)
                .before(tick_physics),
            crate::ecs::stage_marker("physics: projectiles")
                .in_set(PhysicsSet)
                .after(tick_physics)
                .before(crate::entity::projectile::tick_projectiles),
        ));

        ecs.schedule_mut().add_systems(
            (tick_block_breaking, plugins::process_plugin_actions).in_set(EntityLogicSet),
        );
        ecs.schedule_mut().add_systems(
            (
                tick_age,
                tick_fire,
                tick_damage_immunity,
                tick_item_pickup_delay,
                tick_item_despawn,
                merge_item_entities,
                items::pickup_items,
                despawn_out_of_world,
                tick_projectile_lifetime,
                despawn_dead,
            )
                .chain()
                .in_set(EntityLogicSet)
                .before(tick_block_breaking)
                .before(plugins::process_plugin_actions),
        );
        // The work of the blocks, before the entities and after what players and
        // commands did (exclusive: edits chunks): what is due, then the chunks one
        // after the other.
        ecs.schedule_mut().add_systems(
            (
                containers::begin_tick,
                utility::begin_tick,
                chunk_work::tick_chunks,
                nature::lift_by_geysers,
                crackle::crackle,
            )
                .chain()
                .after(PacketApplySet)
                .before(PhysicsSet),
        );
        // Falling blocks: land the ones physics stopped this tick (exclusive: edits
        // chunks).
        ecs.schedule_mut().add_systems(
            falling::land_falling_blocks
                .in_set(EntityLogicSet)
                .after(despawn_dead)
                .before(tick_block_breaking),
        );
        // Hoppers of minecarts and container viewers (exclusive: edits chunks).
        ecs.schedule_mut().add_systems(
            containers::end_tick
                .in_set(EntityLogicSet)
                .after(falling::land_falling_blocks)
                .before(tick_block_breaking),
        );
        // Trades that cannot go on, and traders that earned their next tier
        // (exclusive: moves the items of a trade screen).
        ecs.schedule_mut().add_systems(
            (
                trading::close_ended_trades,
                crate::entity::mob::trade::tick_level_ups,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(crate::entity::mob::combat::death::tick_dying)
                .after(crate::entity::mob::life::transformation::tick_transformations)
                .before(tick_block_breaking),
        );
        // Villagers: disturbed sleepers, then beds, job sites and bells, and
        // their villages (exclusive: a freed bed edits its chunk).
        ecs.schedule_mut().add_systems(
            (
                crate::entity::mob::village::bed::tick_asleep,
                crate::entity::mob::village::tick_dwellers,
                crate::entity::mob::village::census::tick_villages,
                // Bad Omen in a village, and the raids that follow.
                crate::entity::mob::raid::omen::tick_omens,
                crate::entity::mob::raid::tick_raids,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(crate::world::clock::tick_world_clock)
                .after(crate::entity::mob::combat::death::tick_dying)
                .before(tick_block_breaking),
        );
        // Station windows whose block is gone (exclusive: moves their items).
        ecs.schedule_mut().add_systems(
            inventory::stations::close_lost_stations
                .in_set(EntityLogicSet)
                .after(containers::end_tick),
        );
        // Jukeboxes: ticks playing and the actor data changed last tick.
        ecs.schedule_mut().add_systems(
            jukebox::tick_jukeboxes
                .in_set(EntityLogicSet)
                .before(redstone::decide),
        );
        // Mobs dancing to them, and allays healing.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::mob::life::dancing::tick_dances,
                crate::entity::mob::life::allay::tick_allays,
                crate::entity::mob::life::imitation::imitate,
                crate::entity::mob::life::happy_ghast::heal_happy_ghasts,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(jukebox::tick_jukeboxes),
        );
        // What moved is heard; then what happened reaches its listeners and
        // the sculk blocks change (exclusive: edits chunks), before the
        // circuit sees what the sensors power.
        ecs.schedule_mut().add_systems(
            (
                vibration::emit_movement,
                vibration::emit_worn,
                vibration::tick,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(utility::end_tick)
                .before(block_update::stepped::step_on_blocks),
        );
        // What changed on campfires, lecterns and the like is shown (exclusive).
        ecs.schedule_mut().add_systems(
            utility::end_tick
                .in_set(EntityLogicSet)
                .after(containers::end_tick)
                .before(tick_block_breaking),
        );
        // Fences and the like of old chunks that were loaded (exclusive).
        ecs.schedule_mut().add_systems(
            upgraded::shape_old_blocks
                .in_set(EntityLogicSet)
                .after(containers::end_tick)
                .before(block_update::stepped::step_on_blocks),
        );
        // Structures that waited for their chunks or are animated (exclusive).
        ecs.schedule_mut().add_systems(
            crate::command::exec::structure::tick_builds
                .in_set(EntityLogicSet)
                .after(containers::end_tick)
                .before(block_update::stepped::step_on_blocks),
        );
        // `/place` structures that waited for their chunks (exclusive).
        #[cfg(feature = "bedrock-worldgen")]
        ecs.schedule_mut().add_systems(
            placing::tick
                .in_set(EntityLogicSet)
                .after(containers::end_tick)
                .before(block_update::stepped::step_on_blocks),
        );
        // What follows a finished search of the world (exclusive).
        ecs.schedule_mut().add_systems(
            crate::world::search::finish
                .in_set(EntityLogicSet)
                .before(maps::tick),
        );
        // Held maps, and the maps players see (exclusive: reads chunks).
        ecs.schedule_mut()
            .add_systems(maps::tick.in_set(EntityLogicSet).after(utility::end_tick));
        // The blocks actors stand on, then the circuit decides what it does in the
        // next tick, after this tick's other block changes (exclusive: edit chunks).
        ecs.schedule_mut().add_systems(
            (
                block_update::stepped::step_on_blocks,
                boots::walk,
                redstone::press_plates,
                redstone::decide,
                crate::entity::mob::armor_stand::tick,
                redstone::push_actors,
                // Structure blocks, after the circuit that sets them off, and minecarts
                // with commands. Command blocks run in the turn of their chunk.
                operator_blocks::tick,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(utility::end_tick)
                .before(tick_block_breaking),
        );
        // Paintings whose wall changed, after this tick's block changes.
        ecs.schedule_mut().add_systems(
            crate::entity::painting::drop_unheld
                .in_set(EntityLogicSet)
                .after(operator_blocks::tick)
                .before(tick_block_breaking),
        );
        // The mobs' effect step, mob fall damage, contact damage, condition damage,
        // thorns and freezing, air, daylight burning and fire, death, then experience
        // orbs. After the entity chain so deaths from fire/effects are caught the same
        // tick.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::effects::tick_mob_effects,
                crate::entity::mob::combat::fall::apply_fall_damage,
                crate::entity::mob::combat::area_attack::area_attacks,
                crate::entity::mob::combat::hurt_on_condition,
                crate::entity::mob::combat::damage_over_time,
                crate::entity::mob::environment::exposure::expose,
                crate::entity::mob::environment::breath::breathe,
                crate::entity::mob::combat::fire::burn_in_daylight,
                crate::entity::mob::combat::fire::burn_mobs,
                crate::entity::end_crystal::burst_crystals,
                crate::entity::mob::combat::explode::tick_fuses,
                crate::entity::mob::combat::death::die_at_zero_health,
                crate::entity::mob::combat::death::tick_dying,
                crate::entity::loose_harm::wear_loose,
                crate::entity::xp_orb::tick_xp_orbs,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(despawn_dead)
                .before(tick_block_breaking),
        );
        // Evocation fangs bite, then sink away; ghosts rise out of the world.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::evocation_fang::tick_fangs,
                crate::entity::guardian_ghost::tick_ghosts,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(crate::entity::mob::combat::death::tick_dying)
                .before(tick_block_breaking),
        );
        // Player landings, then lava, fire, burning and the void, then the
        // air supply and drowning: the player tick, whose deaths reach the
        // clients with the tick's actor-data update.
        // Between the world's damage and the breath, the tick's attribute
        // changes go out (BDS sends them before the breath's actor data);
        // the breath's update follows at once, `MOVING` at the end of the tick.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::player_life::environment::land_players,
                crate::entity::projectile::wind::settle_thrown,
                crate::entity::player_life::environment::hurt_players_by_environment,
                crate::entity::player_life::hazards::expose_players,
                attributes::sync_player_attributes,
                crate::entity::player_life::breath::breathe,
                crate::entity::player_life::actor_data::sync_breath,
                crate::entity::player_life::submerged::hear_heads,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(despawn_dead)
                .before(tick_block_breaking),
        );
        // Player food and effects after the damage above, then the eating
        // animation of players still using an item.
        ecs.schedule_mut().add_systems(
            (
                hunger::tick_hunger,
                item_use::tick_using,
                crate::entity::mob::combat::spear::tick_charges,
                crate::entity::projectile::pick_up_stuck_projectiles,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(crate::entity::xp_orb::tick_xp_orbs)
                .after(crate::entity::player_life::breath::breathe)
                .before(tick_block_breaking),
        );
        // What else changed for each player this tick, to it and its
        // viewers.
        ecs.schedule_mut().add_systems(
            (
                effects::sync_visible_effects,
                crate::world::scoreboard::sync_score_tags,
                crate::entity::player_life::actor_data::sync_players,
                attributes::sync_player_attributes,
                books::sync_interact_text,
                crate::entity::riding::requests::sync_ride_text,
                // After the attributes were sent: what a player's effect
                // step changes reaches it the next tick, as BDS sends it.
                crate::entity::effects::tick_player_effects,
            )
                .chain()
                .in_set(NetworkSendSet),
        );
        // Love and breed-cooldown timers and mating, then baby growth.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::mob::life::breeding::tick_breeding,
                crate::entity::mob::life::ageing::tick_baby_growth,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(despawn_dead)
                .before(tick_block_breaking),
        );
        // What a mob holds changed (`minecraft:on_equipment_changed`).
        ecs.schedule_mut().add_systems(
            crate::entity::mob::life::equipment_events::fire_equipment_events
                .in_set(EntityLogicSet)
                .after(despawn_dead)
                .before(tick_block_breaking),
        );
        // Golems finish with their chests; statues whose block changed.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::mob::ai::transport::tick_visits,
                golem_statue::resend_changed,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(despawn_dead)
                .before(tick_block_breaking),
        );
        // Mobs that go at once, once they dropped what they leave.
        ecs.schedule_mut().add_systems(
            crate::entity::mob::life::instant_despawn::despawn_instantly
                .in_set(EntityLogicSet)
                .after(crate::entity::mob::life::spawn_entity::tick_spawn_entity),
        );
        // `minecraft:spawn_entity` (egg laying), ambient sound names,
        // transformations and `minecraft:trail` (edits chunks).
        ecs.schedule_mut().add_systems(
            (
                crate::entity::mob::life::spawn_entity::tick_spawn_entity,
                crate::entity::mob::net::ambient::update_ambient_sound_names,
                crate::entity::mob::life::transformation::tick_transformations,
                crate::entity::mob::life::trail::tick_trails,
                crate::entity::mob::life::grows_crop::grow_crops,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(despawn_dead)
                .before(tick_block_breaking),
        );
        // Creaking hearts, before their creakings ask whether they are bound.
        ecs.schedule_mut().add_systems(
            creaking_heart::tick_hearts
                .in_set(EntityLogicSet)
                .after(crate::world::clock::tick_world_clock)
                .after(despawn_dead)
                .before(crate::entity::mob::life::sensors::tick_environment_sensors),
        );
        // Beacons and conduits, after this tick's block changes.
        ecs.schedule_mut().add_systems(
            power::tick_power_blocks
                .in_set(EntityLogicSet)
                .after(operator_blocks::tick)
                .before(tick_block_breaking),
        );
        // Ravagers break the plants in their way.
        ecs.schedule_mut().add_systems(
            crate::entity::mob::life::trample::trample
                .in_set(EntityLogicSet)
                .after(crate::entity::mob::combat::death::tick_dying)
                .before(tick_block_breaking),
        );
        // Withers grow, break out of blocks and take up their armour after this
        // tick's hurts.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::mob::boss::wither::tick_withers,
                crate::entity::mob::boss::wither::fade_withers,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(crate::entity::mob::combat::death::tick_dying)
                .before(tick_block_breaking),
        );
        ecs.schedule_mut()
            .add_systems(crate::entity::riding::dash::end_dash_cooldowns.in_set(EntityLogicSet));
        // The ender dragon and the fight around it, after this tick's hurts too.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::dragon::fight::tick,
                crate::entity::dragon::tick_dragons,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(crate::entity::mob::boss::wither::tick_withers)
                .before(tick_block_breaking),
        );
        // Environment sensors, timers, then anger. Their group changes
        // apply at the next tick's definition barrier (`PhysicsSet`), which
        // is when anger that spread this tick starts on its receivers.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::mob::life::sensors::tick_environment_sensors,
                crate::entity::mob::life::entity_sensor::tick_entity_sensors,
                crate::entity::mob::life::sensors::tick_timers,
                crate::entity::mob::life::scheduler::tick_schedulers,
                crate::entity::mob::life::attack_cooldown::tick_attack_cooldowns,
                crate::entity::mob::life::drying::tick_drying,
                crate::entity::mob::interaction::bribe::tick_bribes,
                crate::entity::mob::life::celebrate::tick_celebrations,
                crate::entity::mob::life::looked_at::tick_looked_at,
                crate::entity::mob::life::anger::tick_anger,
                crate::entity::mob::life::suspicion::tick_suspicion,
                crate::entity::mob::life::teleport::tick_random_teleports,
                crate::entity::mob::life::pets::refresh_owners,
                crate::entity::mob::ai::spell::find_summoners,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(despawn_dead)
                .before(tick_block_breaking),
        );
        // Natural despawning of mobs far from every player, then by
        // despawn filters.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::mob::life::despawn::despawn_mobs,
                crate::entity::mob::life::despawn::despawn_mobs_by_filters,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(despawn_dead),
        );
        // Natural spawning of mobs from the spawn rules.
        ecs.schedule_mut().add_systems(
            crate::entity::spawning::natural_spawning
                .in_set(EntityLogicSet)
                .after(crate::entity::mob::life::despawn::despawn_mobs_by_filters),
        );
        // Phantoms over players who do not sleep.
        ecs.schedule_mut().add_systems(
            crate::entity::spawning::insomnia::spawn_phantoms
                .in_set(EntityLogicSet)
                .after(crate::entity::spawning::natural_spawning),
        );
        // Pillager patrols.
        ecs.schedule_mut().add_systems(
            crate::entity::spawning::delayed::spawn_delayed
                .in_set(EntityLogicSet)
                .after(crate::entity::spawning::natural_spawning),
        );
        // The wandering trader's visits.
        ecs.schedule_mut().add_systems(
            crate::entity::spawning::wanderer::send_traders
                .in_set(EntityLogicSet)
                .after(crate::entity::spawning::insomnia::spawn_phantoms),
        );
        ecs.schedule_mut().add_systems(
            crate::entity::mob::net::flair::glitter
                .in_set(EntityLogicSet)
                .after(crate::entity::spawning::natural_spawning),
        );
        ecs.schedule_mut().add_systems(
            crate::entity::spawning::spawner::tick_spawners
                .in_set(EntityLogicSet)
                .after(crate::entity::spawning::natural_spawning)
                .before(crate::entity::riding::jockeys::spawn_riders),
        );
        // Riders of this tick's spawns, then the rides that a death (by
        // lightning too), a despawn or a game mode ended.
        ecs.schedule_mut().add_systems(
            (
                crate::entity::mob::mounts::trap::tick_traps,
                crate::entity::riding::jockeys::spawn_riders,
                crate::entity::mob::mounts::buoyancy::dismount_sunk,
                crate::entity::riding::shoulders::tick_shoulders,
                crate::entity::riding::end_rides,
                crate::entity::mob::mounts::steer::show_drivers,
                crate::entity::mob::mounts::end_rearing,
                crate::entity::mob::mounts::screen::close_lost,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(crate::entity::spawning::natural_spawning)
                .after(crate::entity::xp_orb::tick_xp_orbs)
                .after(crate::entity::player_life::breath::breathe)
                .after(crate::entity::mob::life::transformation::tick_transformations)
                .after(crate::world::weather::lightning::tick_lightning)
                .after(plugins::process_plugin_actions),
        );
        // Sleepers: leaving beds, beds gone, the night skip (exclusive: edits
        // chunks), after the clock and this tick's block changes.
        ecs.schedule_mut().add_systems(
            crate::entity::player_life::sleep::tick_sleepers
                .in_set(EntityLogicSet)
                .after(crate::world::clock::tick_world_clock)
                .after(plugins::process_plugin_actions)
                .after(chunk_work::tick_chunks)
                .before(tick_block_breaking),
        );
        // The weather changes before anything asks for it, once a tick for the
        // whole server; its work on the ground and the fires follow the random
        // ticks (exclusive: they edit chunks), lightning last.
        ecs.schedule_mut().add_systems(
            crate::world::weather::cycle::tick_weather
                .run_if(dimension::at_home)
                .in_set(EntityLogicSet)
                .before(crate::world::clock::tick_world_clock)
                .before(tick_age),
        );
        ecs.schedule_mut().add_systems(
            (
                dimension::portal::tick,
                dimension::portal::passers::tick,
                dimension::portal::end::close,
                dimension::portal::end::tick,
                dimension::portal::gateway::search,
                growth::sniffer_egg::tick_eggs,
                crate::world::weather::ground::tick_ground,
                crate::world::weather::lightning::tick_lightning,
            )
                .chain()
                .in_set(EntityLogicSet)
                .after(operator_blocks::tick)
                .before(tick_block_breaking),
        );
        // The world clock advances before anything reads the time of day, once
        // a tick for the whole server.
        ecs.schedule_mut().add_systems(
            crate::world::clock::tick_world_clock
                .run_if(dimension::at_home)
                .in_set(EntityLogicSet)
                .before(crate::entity::spawning::natural_spawning)
                .before(tick_age),
        );
        ecs.schedule_mut().add_systems(
            (
                sync_spatial_chunks,
                appearance::skin::change_skins,
                appearance::equipment::sync_player_equipment,
                appearance::equipment::show_reported_hands,
                exchange::fade_afterimages,
                crate::server::player_view::sync_player_viewers,
                locator::sync_locator_bars,
                broadcast_block_updates,
                block_actors::send_pasted_actors,
                client_packets::send_owed_blobs,
                sync_actor_viewers,
                crate::entity::mob::leash::knot::sync_knot_viewers,
                crate::entity::painting::sync_viewers,
                crate::entity::mob::net::sound::flush_synced_sounds,
                crate::entity::mob::derive::sync_mob_health,
                crate::entity::mob::net::network::sync_mob_viewers,
                crate::entity::mob::boss::bar::sync_boss_bars,
                crate::entity::mob::mounts::storage::show_body_armour,
                crate::entity::riding::links::sync_links,
                (current_structure::tell_players, exchange::land).chain(),
            )
                .chain()
                .in_set(NetworkSendSet),
        );
        // What is in the bundles a player can look into, after the bundles.
        ecs.schedule_mut().add_systems(
            inventory::bundles::show_bundles
                .in_set(NetworkSendSet)
                .after(broadcast_block_updates),
        );
        // What clients did this tick that only modified ones do.
        ecs.schedule_mut()
            .add_systems(crate::protection::violations::settle_violations.in_set(NetworkSendSet));
        ecs.schedule_mut()
            .add_systems(idle::kick_idle_players.in_set(NetworkSendSet));
        ecs.schedule_mut()
            .add_systems(join::preload::end_waits.in_set(NetworkSendSet));
        ecs.schedule_mut()
            .add_systems(cleanup_despawned_entities.in_set(CleanupSet));
        ecs.schedule_mut()
            .add_systems(crate::world::light::forget_unloaded_columns.in_set(CleanupSet));
        ecs.schedule_mut().add_systems(
            crate::entity::mob::village::poi::forget_unloaded_columns.in_set(CleanupSet),
        );
        crate::crafting::unlocks::register(ecs);
    }

    /// Runs `f` with `dimension` as the current one: every method of the
    /// server then means that dimension's world. Like [`dimension::within`],
    /// `None` when the server does not run it.
    pub(crate) fn in_dimension<R>(
        &mut self,
        dimension: Dimension,
        f: impl FnOnce(&mut Self) -> R,
    ) -> Option<R> {
        let back = dimension::enter(self.ecs.world_mut(), dimension)?;
        let result = f(self);
        dimension::enter(self.ecs.world_mut(), back);
        Some(result)
    }

    /// Saves the players in the world, in whatever dimension, and those who
    /// left since the last autosave pass.
    pub async fn save_all_players(&mut self) -> SaveCounts {
        let mut records = Vec::new();
        self.in_each_dimension(|world| {
            let mut query = world.query_filtered::<Entity, With<PlayerUuid>>();
            records.extend(
                query
                    .iter(world)
                    .filter_map(|entity| player_record(world, entity)),
            );
        });
        let roster = self.ecs.world().resource::<roster::OnlineRoster>().clone();
        let mut counts = SaveCounts::default();
        for (uuid, record) in roster.left_behind() {
            match self.save_player_record(uuid, &record).await {
                PlayerSave::Saved => {
                    roster.written(uuid, &record);
                    counts.saved += 1;
                }
                PlayerSave::Failed => counts.failed += 1,
                PlayerSave::NoStore => {}
            }
        }
        for (uuid, data) in records {
            match self.save_player_record(uuid, &data).await {
                PlayerSave::Saved => counts.saved += 1,
                PlayerSave::Failed => counts.failed += 1,
                PlayerSave::NoStore => {}
            }
        }
        counts
    }

    /// Writes every loaded chunk with something to write, in the order of
    /// [`Self::save_and_close_storage`].
    pub async fn save_all_chunks(&mut self) -> SaveCounts {
        let mut chunks = self.chunks_to_save().await;
        for why in [
            Unsaved::Exchanged,
            Unsaved::Edited,
            Unsaved::Actors,
            Unsaved::Waiting,
            Unsaved::Untouched,
        ] {
            self.save_chunks(&mut chunks, why).await;
        }
        chunks.counts
    }

    /// Runs `f` in each dimension there is a world for by now.
    fn in_each_dimension(&mut self, mut f: impl FnMut(&mut World)) {
        let world = self.ecs.world_mut();
        for dimension in dimension::opened(world) {
            dimension::within(world, dimension, &mut f);
        }
    }

    /// Every loaded chunk with something to write, in every dimension: changed
    /// terrain, mobs standing in it, or actors stored with it earlier.
    async fn chunks_to_save(&mut self) -> ChunksToSave {
        let mut unsaved = Vec::new();
        let mut waits = HashMap::new();
        for dimension in dimension::opened(self.ecs.world()) {
            // `within` cannot wait for a write. Nothing else runs meanwhile.
            let Some(back) = dimension::enter(self.ecs.world_mut(), dimension) else {
                continue;
            };
            // Unloaded columns still being written finish first; one whose
            // write failed comes back as a loaded chunk and is among these.
            if let Some(mut loads) = self.ecs.world_mut().remove_resource::<ColumnLoads>() {
                loads.finish_saves().await;
                let held = loads.take_held();
                self.ecs.world_mut().insert_resource(loads);
                crate::world::ecs::restore_held_columns(self.ecs.world_mut(), held);
            }
            let here = waits::Waits::reckon(self.ecs.world());
            let chunks = unsaved_chunks(self.ecs.world_mut(), &here).into_iter();
            waits.insert(dimension, here);
            unsaved.extend(chunks.map(|(chunk, why)| (ActorRef::new(dimension, chunk), why)));
            dimension::enter(self.ecs.world_mut(), back);
        }
        ChunksToSave {
            unsaved,
            copied: HashSet::new(),
            waits,
            counts: SaveCounts::default(),
        }
    }

    /// Writes the chunks that are unsaved for the reason `why`, one after the
    /// other. A chunk that a mob listed by one of them walked into goes before
    /// the chunk it left, whatever its own reason: the other way round, a kill
    /// between the two writes would lose the mob.
    async fn save_chunks(&mut self, chunks: &mut ChunksToSave, why: Unsaved) {
        let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut chunks.unsaved)
            .into_iter()
            .partition(|&(_, reason)| reason == why);
        chunks.unsaved = later;
        for dimension in dimension::opened(self.ecs.world()) {
            let here: Vec<Entity> = now
                .iter()
                .filter(|(chunk, _)| chunk.dimension() == dimension)
                .map(|(chunk, _)| chunk.entity())
                .collect();
            if here.is_empty() {
                continue;
            }
            // As in `chunks_to_save`.
            let Some(back) = dimension::enter(self.ecs.world_mut(), dimension) else {
                continue;
            };
            self.save_chunks_here(chunks, here).await;
            dimension::enter(self.ecs.world_mut(), back);
        }
    }

    /// [`Self::save_chunks`] for `now`, chunks of the current dimension.
    async fn save_chunks_here(&mut self, chunks: &mut ChunksToSave, now: Vec<Entity>) {
        let world = self.ecs.world_mut();
        let here = Dimension::of(world);
        let manager = world.get_resource::<ChunkManager>();
        let Some(provider) = manager.and_then(ChunkManager::provider) else {
            return;
        };
        maps::without_record(world).write_first().await;
        for chunk in now {
            let mut snapshots = Vec::new();
            let mut next = vec![ActorRef::new(here, chunk)];
            loop {
                next.retain(|&chunk| chunks.copied.insert(chunk));
                if next.is_empty() {
                    break;
                }
                // A mob that went through a portal is in another dimension.
                let mut crossed = Vec::new();
                for at in Dimension::ALL {
                    let there = next.iter().filter(|chunk| chunk.dimension() == at);
                    let there: Vec<Entity> = there.map(|chunk| chunk.entity()).collect();
                    if there.is_empty() {
                        continue;
                    }
                    dimension::within(world, at, |world| {
                        let none = waits::Waits::default();
                        let waits = chunks.waits.get(&at).unwrap_or(&none);
                        let copies = snapshot_with(world, &there, false, waits);
                        crossed.extend(crate::server::autosave::crossed_into(world, &copies));
                        let stored_as = world.resource::<ChunkManager>().dimension();
                        snapshots.extend(copies.into_iter().map(|copy| (at, stored_as, copy)));
                    });
                }
                next = crossed;
            }
            for (at, stored_as, snapshot) in snapshots.into_iter().rev() {
                let Some(column) = &snapshot.column else {
                    continue;
                };
                let saved = provider.save_column(snapshot.pos, stored_as, column);
                match saved.await {
                    Ok(()) => {
                        chunks.counts.saved += 1;
                        dimension::within(world, at, |world| mark_saved(world, &snapshot));
                    }
                    Err(e) => {
                        chunks.counts.failed += 1;
                        warn!(chunk = ?snapshot.pos, error = %e, "Failed to save chunk");
                    }
                }
            }
        }
    }

    /// Makes the chunks written so far survive a kill (see
    /// [`crate::storage::WorldProvider::checkpoint`]).
    async fn checkpoint_chunks(&self) {
        let manager = self.ecs.world().get_resource::<ChunkManager>();
        // A provider that keeps failing fails to close as well, which counts.
        if let Some(provider) = manager.and_then(ChunkManager::provider)
            && let Err(error) = provider.checkpoint().await
        {
            warn!(%error, "Failed to checkpoint the world storage");
        }
    }

    /// Shutdown persistence, each step in every dimension. The process may be
    /// killed at any point of it (a closed console, a container's stop
    /// timeout), so what belongs together is written together, and what can
    /// best be missed is written last:
    ///
    /// 1. Sleepers wake: a bed saved with its sleeper in it would be taken for
    ///    good.
    /// 2. The chunks in which something may have changed hands, then every
    ///    player, also those who left. An item that moved between the two since
    ///    the last autosave is lost or doubled by a kill in between, so nothing
    ///    else is written there.
    /// 3. The level data. Whom its raids name is stored by then: who was never
    ///    saved before is in a chunk of step 2.
    /// 4. The chunks that only changed by themselves, and the others with mobs
    ///    or stored actors: they are older by the mobs' last steps until then.
    /// 5. The generated chunks nobody touched, which can be tens of thousands.
    /// 6. The world provider and the player provider are closed, so queued
    ///    writes (BlazeDB's background writer) reach disk.
    ///
    /// What each kill leaves is in
    /// docs/decisions/0073-autosave-in-budgeted-passes.md. Failed saves and a
    /// failed close are logged and counted; see [`StorageShutdown::is_clean`].
    pub async fn save_and_close_storage(&mut self) -> StorageShutdown {
        self.in_each_dimension(crate::entity::player_life::sleep::wake_all);
        // Before the chunks, which have the anchors the dead pay.
        self.in_each_dimension(|world| {
            let mut players = world.query_filtered::<Entity, With<PlayerUuid>>();
            let players: Vec<Entity> = players.iter(world).collect();
            crate::entity::player_life::anchor_spawn::leaves(world, &players);
        });
        let mut chunks = self.chunks_to_save().await;
        self.save_chunks(&mut chunks, Unsaved::Exchanged).await;
        self.checkpoint_chunks().await;
        let players = self.save_all_players().await;
        // The mobs' chunks follow, but their scores are stored now.
        self.in_each_dimension(assign_unique_ids);
        crate::world::level_data::copy_closing(self.ecs.world_mut());
        let mut level_saved = true;
        if let Some(save) = crate::world::level_data::capture(self.ecs.world_mut()) {
            match save.write().await {
                Ok(()) => info!("Level data saved"),
                Err(error) => {
                    error!(%error, "Failed to save the level data");
                    level_saved = false;
                }
            }
        }
        self.save_chunks(&mut chunks, Unsaved::Edited).await;
        self.save_chunks(&mut chunks, Unsaved::Actors).await;
        self.save_chunks(&mut chunks, Unsaved::Waiting).await;
        self.checkpoint_chunks().await;
        self.save_chunks(&mut chunks, Unsaved::Untouched).await;
        let mut closed = true;
        let world_provider = self
            .ecs
            .world()
            .get_resource::<ChunkManager>()
            .and_then(ChunkManager::provider);
        if let Some(provider) = world_provider
            && let Err(error) = provider.close().await
        {
            error!(%error, "Failed to close world storage; recent chunk saves may be lost");
            closed = false;
        }
        let player_provider = self
            .ecs
            .world()
            .get_resource::<types::PlayerProviderResource>()
            .map(|r| r.0.clone());
        if let Some(provider) = player_provider
            && let Err(error) = provider.close().await
        {
            error!(%error, "Failed to close player storage");
            closed = false;
        }
        StorageShutdown {
            players_saved: players.saved,
            players_failed: players.failed,
            chunks_saved: chunks.counts.saved,
            chunks_failed: chunks.counts.failed,
            level_saved,
            closed,
        }
    }

    /// The player of `session_id` leaves. Its record waits for the next autosave
    /// pass, which writes it in one tick with the chunks that have what it gave
    /// or took ([`crate::server::autosave::player_left`]). A server without an
    /// autosave has no such tick and writes it at once.
    pub async fn player_leaves(&mut self, session_id: SessionId) {
        if !crate::server::autosave::saves_players(self.ecs.world()) {
            self.save_player(session_id).await;
        } else if let Some((uuid, record)) = self.record_of(session_id) {
            crate::server::autosave::player_left(self.ecs.world_mut(), uuid, record);
        }
        // From here on the account may join again.
        self.despawn_player(session_id);
    }

    /// The record the player of `session_id` leaves with, from the dimension it
    /// is in ([`record_of_leaver`]).
    fn record_of(&mut self, session_id: SessionId) -> Option<(uuid::Uuid, PlayerData)> {
        let player = self
            .ecs
            .world()
            .resource::<OnlinePlayers>()
            .get(session_id)?;
        player.within(self.ecs.world_mut(), record_of_leaver)?
    }

    /// Saves the player of `session_id`, which is leaving.
    pub async fn save_player(&mut self, session_id: SessionId) -> bool {
        let Some((uuid, data)) = self.record_of(session_id) else {
            return false;
        };
        self.save_player_record(uuid, &data).await == PlayerSave::Saved
    }

    async fn save_player_record(&self, uuid: uuid::Uuid, data: &PlayerData) -> PlayerSave {
        let Some(stores) = types::PlayerStores::of(self.ecs.world()) else {
            return PlayerSave::NoStore;
        };
        let maps = maps::without_record(self.ecs.world());
        maps.write_first().await;
        match stores.save(uuid, data).await {
            Ok(()) => PlayerSave::Saved,
            Err(error) => {
                warn!(%uuid, %error, "Failed to save player data");
                PlayerSave::Failed
            }
        }
    }

    /// Gives a spawned player's session the transport's send queue, which
    /// chunk streaming reads to stay under the transport's queue limit.
    pub fn attach_send_queue(
        &mut self,
        player: Entity,
        probe: jolyne::stream::transport::SendQueueProbe,
    ) {
        if let Some(mut session) = self.ecs.world_mut().get_mut::<PlayerSession>(player) {
            session.set_send_queue(probe);
        }
    }

    /// Gives a spawned player the enchanting seed its `StartGame` carried.
    pub fn set_enchanting_seed(&mut self, player: Entity, seed: u32) {
        if let Ok(mut player) = self.ecs.world_mut().get_entity_mut(player) {
            player.insert(PlayerEnchanting::with_seed(seed));
        }
    }

    pub fn spawn_player(&mut self, data: PlayerSpawnData) -> crate::storage::StorageResult<Entity> {
        self.spawn_player_with_entry(data, None)
    }

    /// [`Self::spawn_player`] with the player's list entry (skin, platform),
    /// which the connection task built from its login; without it the entry
    /// carries a plain skin.
    pub fn spawn_player_with_entry(
        &mut self,
        data: PlayerSpawnData,
        roster_entry: Option<roster::RosterEntry>,
    ) -> crate::storage::StorageResult<Entity> {
        let player_uuid = data
            .uuid
            .as_ref()
            .and_then(|s| uuid::Uuid::parse_str(s).ok())
            .unwrap_or_else(uuid::Uuid::new_v4);
        let player_name = data.display_name.clone();
        let player_name_for_roster = player_name.clone();
        let player_xuid = data.xuid.clone();
        let position = Position(data.position);
        let runtime_id = data.runtime_id;
        let chunk_x = (position.0.x / 16.0).floor() as i32;
        let chunk_z = (position.0.z / 16.0).floor() as i32;

        let chunk_loader = ChunkLoader::new_at(data.chunk_radius, (chunk_x, chunk_z));

        let config = &self
            .ecs
            .world()
            .get_resource::<ServerConfigResource>()
            .unwrap()
            .0;
        let default_gamemode = config.default_gamemode;
        let permission_level = self
            .ecs
            .world()
            .resource::<crate::command::exec::OperatorList>()
            .level(&data.display_name, data.xuid.as_deref());

        let mut rotation = Rotation::default();
        let mut own_game_mode = None;
        let mut saved_data = data.saved_data;
        let (main_inventory, armour, offhand, ui, ender_chest) = match saved_data.as_mut() {
            Some(saved) => {
                saved.validate(player_uuid)?;
                let items = &self.ecs.world().resource::<types::ItemRegistryResource>().0;
                restore_items(saved, items)?
            }
            None => (
                MainInventory::default(),
                ArmourInventory::default(),
                OffhandSlot::default(),
                PlayerUi::default(),
                EnderChestInventory::default(),
            ),
        };
        let mut held_slot = HeldSlot::default();
        let mut health = crate::entity::components::Health::default();
        let mut hunger = crate::entity::components::Hunger::default();
        let mut experience = crate::entity::components::Experience::default();
        let enchanting_seed = saved_data
            .as_ref()
            .and_then(|saved| saved.enchanting_seed)
            .unwrap_or_else(|| crate::item::enchanting::new_seed(&mut rand::thread_rng()));
        let awake = saved_data.as_ref().map_or(0, |saved| saved.time_since_rest);
        let seen_credits = saved_data.as_ref().is_some_and(|saved| saved.seen_credits);
        let (spawn_point, spawn_bed, spawn_anchor, tags, unlocked_recipes, unique_id) = saved_data
            .as_mut()
            .map(|saved| {
                (
                    saved.spawn_point,
                    saved.spawn_bed,
                    saved
                        .spawn_anchor
                        .map(|anchor| (anchor, saved.spawn_dimension)),
                    std::mem::take(&mut saved.tags),
                    saved.unlocked_recipes.take(),
                    saved.unique_id,
                )
            })
            .unwrap_or_default();
        let mut air = None;
        let screens = saved_data.as_ref().map(|saved| saved.screens);
        let (stored_effects, absorption) = saved_data
            .as_mut()
            .map(|saved| (std::mem::take(&mut saved.effects), saved.absorption))
            .unwrap_or_default();
        let taken_from_bds = saved_data
            .as_mut()
            .map(|saved| std::mem::take(&mut saved.taken_from_bds))
            .unwrap_or_default();
        if let Some(saved) = saved_data {
            rotation = Rotation::new(saved.rotation[0], saved.rotation[1]);
            own_game_mode = join::own_game_mode(saved.game_mode);
            held_slot.0 = saved.held_slot;
            // Until 2026-12-25 one who left with a Health Boost lost the effect and kept
            // its maximum. Nothing else raises a player's.
            let most = health.max + crate::entity::effects::saved::boost_of(&stored_effects);
            health.max = saved.max_health.min(most);
            health.current = saved.health.min(health.max);
            hunger.food_level = saved.food;
            hunger.saturation = saved.saturation;
            hunger.exhaustion = saved.exhaustion;
            experience.level = saved.experience;
            experience.progress = saved.experience_progress;
            air = Some(saved.air);
        }
        let game_mode = own_game_mode.unwrap_or(default_gamemode);

        let entity = self
            .ecs
            .world_mut()
            .spawn(PlayerBundle {
                player: Player,
                name: PlayerName(player_name),
                uuid: PlayerUuid(player_uuid),
                session: PlayerSession::new(
                    data.session_id,
                    data.display_name,
                    data.xuid,
                    data.uuid,
                    data.outbound_tx,
                ),
                runtime_id: RuntimeEntityId(runtime_id),
                position,
                rotation,
                game_mode,
                state: PlayerState::default(),
                input: PlayerInput::default(),
                chunk_radius: ChunkRadius(data.chunk_radius),
                breaking_state: BreakingState::default(),
                spatial_chunk: SpatialChunk::from_position(&position),
                last_broadcast: LastBroadcastPosition {
                    x: position.0.x,
                    y: position.0.y,
                    z: position.0.z,
                    yaw: rotation.yaw,
                    pitch: rotation.pitch,
                },
                viewers: ActorViewers::default(),
                chunk_loader,
                last_publisher_state: LastPublisherState::default(),
                main_inventory,
                armour,
                offhand,
                held_slot,
                ui,
                ender_chest,
                windows: ContainerWindows::default(),
                request_ids: RequestIdAssignments::default(),
                violations: crate::protection::Violations::default(),
            })
            .id();
        // The streamed spawn still owes `PlayStatus(PlayerSpawn)`; the chunk
        // systems send it after the player's first view and chunks.
        let (health_sent, hunger_sent) = (health.clone(), hunger.clone());
        let player_rules = self
            .ecs
            .world()
            .resource::<crate::entity::player_life::PlayerRules>();
        let (breath_rules, shoulders) = (player_rules.breath, player_rules.shoulders.clone());
        let breath = match air {
            Some(air) => {
                crate::entity::player_life::breath::PlayerBreath::restored(&breath_rules, air)
            }
            None => crate::entity::player_life::breath::PlayerBreath::joined(&breath_rules),
        };
        let index = crate::entity::player_life::actor_data::next_index(self.ecs.world_mut());
        let actor_data = if air.is_some() {
            crate::entity::player_life::actor_data::PlayerActorData::rejoined(index)
        } else {
            crate::entity::player_life::actor_data::PlayerActorData::joined(index)
        };
        self.ecs.world_mut().entity_mut(entity).insert((
            actor_data,
            crate::entity::player_life::environment::PlayerFall::default(),
            crate::entity::player_life::motion::PlayerMoves::default(),
            crate::entity::player_life::motion::InWater::default(),
            crate::entity::player_life::authority::PlayerMotion::spawned(data.position),
            movement::InputPace::default(),
            crate::entity::player_life::pvp::InputStart::default(),
            shoulders,
        ));
        if own_game_mode.is_some() {
            self.ecs
                .world_mut()
                .entity_mut(entity)
                .insert(crate::entity::player_life::actor_data::ExplicitGameMode);
        }
        self.ecs.world_mut().entity_mut(entity).insert((
            health,
            hunger,
            experience,
            breath,
            AwaitingSpawnStatus,
            hunger::FoodTimer::default(),
            // Join sends these values in its first UpdateAttributes.
            attributes::SentAttributes::sent(&health_sent, &hunger_sent, 0.0),
            crate::entity::components::Effects::default(),
            books::InteractText::default(),
            effects::SentVisibleEffects::default(),
            PlayerEnchanting::with_seed(enchanting_seed),
            appearance::equipment::ShownEquipment::default(),
        ));
        client_packets::permissions::set_access(
            self.ecs.world_mut(),
            entity,
            permission_level.into(),
        );
        // The `/spawnpoint`, `/tag` and `/recipe` state saved with the player,
        // and how long it has been awake.
        // An anchor of a dimension this server does not run sets no point: its
        // coordinates mean nothing elsewhere.
        let anchor = spawn_anchor.map(|(anchor, dimension)| {
            let dimension = Dimension::try_from(dimension)
                .ok()
                .filter(|dimension| dimension::runs(self.ecs.world(), *dimension))?;
            Some(crate::entity::player_life::anchor_spawn::AnchorSpawn {
                anchor: glam::IVec3::from_array(anchor),
                dimension,
            })
        });
        let mut player = self.ecs.world_mut().entity_mut(entity);
        player.insert(TimeSinceRest(awake));
        if let Some(screens) = screens {
            player.insert(screens);
        }
        if seen_credits {
            player.insert(SeenCredits);
        }
        if !taken_from_bds.is_empty() {
            player.insert(crate::server::bds_players::TakenFromBds(taken_from_bds));
        }
        if let Some(point) = spawn_point.filter(|_| anchor != Some(None)) {
            let anchor = anchor.flatten();
            player.insert(crate::entity::player_life::respawn::PlayerSpawnPoint {
                position: glam::DVec3::from_array(point),
                bed: anchor
                    .map(|spawn| spawn.anchor)
                    .or(spawn_bed.map(glam::IVec3::from_array)),
            });
            if let Some(anchor) = anchor {
                player.insert(anchor);
            }
        }
        if !tags.is_empty() {
            player.insert(crate::entity::components::Tags(tags));
        }
        if let Some(recipes) = unlocked_recipes {
            player.insert(crate::command::exec::UnlockedRecipes(recipes));
        }
        // The id its scores are saved under: inserting it gives the player
        // back the scores it had when it left.
        let unique_id = unique_id.map_or_else(
            crate::world::scoreboard::PlayerUniqueId::fresh,
            crate::world::scoreboard::PlayerUniqueId,
        );
        player.insert(unique_id);

        let actor = ActorRef::of(self.ecs.world(), entity);
        self.ecs.world_mut().resource_mut::<OnlinePlayers>().insert(
            data.session_id,
            unique_id,
            actor,
        );
        // Plugins see the join (`on-player-join`) once the client has spawned:
        // `send_spawn_status` queues it when it clears `AwaitingSpawnStatus`.

        // The colour reserved when the join reached StartGame (a player
        // spawned without a connection task reserves its place here).
        let (colour, _) = self
            .ecs
            .world()
            .resource::<roster::OnlineRoster>()
            .join(data.session_id);
        self.ecs
            .world()
            .resource::<roster::OnlineRoster>()
            .take_up(player_uuid);
        let roster_entry = roster_entry.unwrap_or_else(|| {
            roster::RosterEntry::new(
                player_uuid,
                runtime_id,
                &player_name_for_roster,
                player_xuid.as_deref(),
                &jolyne::auth::ClientData::default(),
                colour,
            )
        });
        self.ecs.world_mut().entity_mut(entity).insert(roster_entry);

        self.ecs.world_mut().write_message(PlayerSpawnedEvent {
            entity,
            position: data.position,
            runtime_id,
        });
        self.send_join_packets(entity);
        crate::entity::effects::saved::restore(
            self.ecs.world_mut(),
            entity,
            &stored_effects,
            absorption,
        );
        join::preload::joined(self.ecs.world_mut(), entity);
        self.announce_join(entity);
        appearance::skin::owe_large_skins(self.ecs.world_mut(), entity);
        info!(session_id = data.session_id, "Player spawned as ECS entity");
        Ok(entity)
    }

    /// Queue a plugin `PlayerQuit` for every online player, for shutdown. The
    /// players stay spawned so they can still be saved afterwards.
    pub fn queue_quit_for_online_players(&mut self) -> usize {
        let world = self.ecs.world_mut();
        let online: Vec<ActorRef> = world
            .resource::<OnlinePlayers>()
            .iter()
            .map(|(_, player)| player)
            .collect();
        dimension::each_world(world, |world| {
            for player in &online {
                let Some(entity) = player.entity_in(world) else {
                    continue;
                };
                world
                    .resource_mut::<crate::ecs::events::EventBuffer>()
                    .push(crate::ecs::events::ServerEvent::PlayerQuit { entity });
            }
        });
        online.len()
    }

    pub fn despawn_player(&mut self, session_id: SessionId) {
        let player = self
            .ecs
            .world_mut()
            .resource_mut::<OnlinePlayers>()
            .remove(session_id);
        self.ecs
            .world()
            .resource::<roster::OnlineRoster>()
            .leave(session_id);
        if let Some(player) = player {
            self.in_dimension(player.dimension(), |server| {
                server.remove_player(player.entity());
            });
            info!(session_id, "Player despawned");
        }
    }

    /// Takes the leaving player `entity` out of the current dimension.
    fn remove_player(&mut self, entity: Entity) {
        // A rider leaving gets off, a sleeper leaving frees its bed.
        crate::entity::riding::dismount(
            self.ecs.world_mut(),
            entity,
            crate::entity::riding::Leave::Unseated,
        );
        crate::entity::player_life::sleep::wake(
            self.ecs.world_mut(),
            entity,
            crate::entity::player_life::sleep::WakeCause::Gone,
        );
        self.announce_leave(entity);
        // Every leave path (disconnect packet, network drop) ends here, so
        // plugins see exactly one `on-player-quit` per online player.
        if let Some(mut events) = self
            .ecs
            .world_mut()
            .get_resource_mut::<crate::ecs::events::EventBuffer>()
        {
            events.push(crate::ecs::events::ServerEvent::PlayerQuit { entity });
        }
        self.ecs.world_mut().despawn(entity);
    }

    /// One server tick: each dimension that is awake runs its schedule, the
    /// home first, then the tick counts.
    pub fn tick(&mut self) {
        let world = self.ecs.world_mut();
        world
            .resource_mut::<crate::ecs::resources::RealTime>()
            .pass();
        for dimension in dimension::awake(world) {
            dimension::within(world, dimension, |world| world.run_schedule(DimensionTick));
        }
        world.resource_mut::<TickCounter>().increment();
    }

    /// Moves the players that change dimension. Once a tick after the plugins
    /// had its events, which still name the players in their old worlds.
    pub fn travel(&mut self) {
        travel::run(self.ecs.world_mut());
    }

    fn build_creative_content(
        items: &ItemRegistry,
        blocks: &BlockRegistry,
        block_ids: crate::registry::block::BlockNetworkIds,
    ) -> jolyne::valentine::CreativeContentPacket {
        use crate::registry::CreativeInventoryData;
        use jolyne::valentine::{
            CreativeContentPacket, CreativeGroupInfoPayload, CreativeItemEntryPayload,
            EnumsSharedTypesCreativeItemCategory, TypedServerNetIdstructCreativeItemNetIdTag,
        };

        let creative_data = CreativeInventoryData::load();

        let mut protocol_groups = Vec::new();
        let mut items_list = Vec::new();
        let mut entry_id_counter = 1u32;
        let mut global_group_index = 0u32;

        for (tab_name, tab_groups) in creative_data.all_groups_ordered() {
            let category_map = |tab_name: &str| match tab_name {
                "Construction" => EnumsSharedTypesCreativeItemCategory::Construction,
                "Nature" => EnumsSharedTypesCreativeItemCategory::Nature,
                "Equipment" => EnumsSharedTypesCreativeItemCategory::Equipment,
                _ => EnumsSharedTypesCreativeItemCategory::Items,
            };
            let category = category_map(tab_name);

            for group in tab_groups {
                protocol_groups.push(CreativeGroupInfoPayload {
                    creative_category: category,
                    name: group.group_name.into(),
                    group_icon_item: group
                        .group_icon
                        .as_ref()
                        .and_then(|icon| creative_instance(items, blocks, block_ids, icon))
                        .unwrap_or_default(),
                });

                for entry in group.items {
                    let Some(item_instance) = creative_instance(items, blocks, block_ids, entry)
                    else {
                        continue;
                    };
                    items_list.push(CreativeItemEntryPayload {
                        creative_net_id: TypedServerNetIdstructCreativeItemNetIdTag {
                            id: entry_id_counter,
                        },
                        item_instance,
                        group_index: global_group_index,
                    });
                    entry_id_counter += 1;
                }
                global_group_index += 1;
            }
        }
        CreativeContentPacket {
            groups: protocol_groups,
            entries: items_list,
        }
    }
}

/// An entry or group icon of the creative inventory as it is sent: the item, the
/// block it describes and its user data. `None`, with a warning, for one the
/// registries do not know.
fn creative_instance(
    items: &ItemRegistry,
    blocks: &BlockRegistry,
    block_ids: crate::registry::block::BlockNetworkIds,
    entry: &'static crate::registry::creative::CreativeItemEntry,
) -> Option<jolyne::valentine::CerealizerNetworkItemInstanceDescriptorSerializedData> {
    use base64::Engine as _;
    let instance = || {
        let id = items.get_by_name(entry.item_id())?.network_id();
        // The entry's own state (a creative piston faces up, a given one down).
        let block_runtime_id = match entry.block_states() {
            Some(encoded) => {
                let states = unastar_data::item_blocks::creative_block_states(encoded)?;
                let state =
                    crate::registry::item::block_state_with(blocks, entry.item_id(), states)?;
                block_ids.item_block_to_wire(id, state) as i32
            }
            None => 0,
        };
        let user_data = match entry.user_data() {
            Some(encoded) => Some(
                base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .ok()?,
            ),
            None => None,
        };
        Some(
            jolyne::valentine::CerealizerNetworkItemInstanceDescriptorSerializedData {
                id,
                stacksize: 1,
                auxvalue: u32::try_from(entry.damage()).ok()?,
                block_runtime_id,
                user_data_buffer: crate::item::user_data::network_user_data(
                    entry.item_id(),
                    user_data.as_deref(),
                ),
            },
        )
    };
    let instance = instance();
    if instance.is_none() {
        tracing::warn!(
            item = entry.item_id(),
            "creative item left out: not in the registries"
        );
    }
    instance
}

impl Default for GameServer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::components::{
        Age, ChunkRadius, DroppedItem, Living, OnGround, PickupDelay, PlayerSession, Velocity,
    };
    use glam::DVec3;
    use jolyne::valentine::{McpePacketData, McpePacketName};

    /// A survival block break spawns a real item entity: viewers of the chunk
    /// get `AddItemActor`, the item falls onto the floor under block physics,
    /// and once its 10-tick pickup delay ran out the nearby player collects it
    /// (`InventorySlot` + `TakeItemActor`) and every viewer gets `RemoveActor`.
    #[test]
    fn broken_block_drops_a_real_item_that_players_pick_up() {
        let mut server = void_server();
        let world = server.ecs.world_mut();
        world.insert_resource(crate::entity::EntityRandom::seeded(9));
        let mut column = crate::world::chunk::Chunk::new(0, 0);
        for x in 0..16 {
            for z in 0..16 {
                column.set_block(x, 63, z, *crate::world::chunk::blocks::STONE);
            }
        }
        let chunk = world.spawn(crate::world::ecs::ChunkData::new(column)).id();
        world
            .resource_mut::<ChunkManager>()
            .insert(crate::world::ecs::ChunkPosition::new(0, 0), chunk);
        let (tx, mut rx) = tokio::sync::mpsc::channel(256);
        let player = world
            .spawn((
                Player,
                Position(DVec3::new(
                    8.5,
                    64.0 + crate::entity::PLAYER_EYE_HEIGHT,
                    8.5,
                )),
                Rotation::default(),
                GameMode::Survival,
                MainInventory::default(),
                RuntimeEntityId(1),
                PlayerSession::new(1, "viewer".into(), None, None, tx),
            ))
            .id();
        let mut viewers = crate::world::ecs::ChunkViewers::default();
        viewers.insert(player);
        world.entity_mut(chunk).insert(viewers);
        // Dirt drops itself without a tool (stone would need a pickaxe).
        let dirt = *crate::world::chunk::blocks::DIRT;
        block_drops::drop_block_items(world, glam::IVec3::new(8, 64, 8), dirt, None);

        let mut packets = Vec::new();
        for _ in 0..30 {
            server.tick();
            while let Ok(packet) = rx.try_recv() {
                packets.push(packet.data);
            }
        }
        let added = packets
            .iter()
            .position(|p| matches!(p, McpePacketData::AddItemActorPacket(_)))
            .expect("viewer saw the item spawn");
        let taken = packets
            .iter()
            .position(|p| matches!(p, McpePacketData::TakeItemActorPacket(_)))
            .expect("player picked the item up");
        let removed = packets
            .iter()
            .position(|p| matches!(p, McpePacketData::RemoveActorPacket(_)))
            .expect("item removed from viewers");
        assert!(added < taken && taken < removed);
        let world = server.ecs.world_mut();
        assert_eq!(
            world
                .query_filtered::<Entity, With<DroppedItem>>()
                .iter(world)
                .count(),
            0
        );
        let inventory = &world.get::<MainInventory>(player).unwrap().0;
        assert_eq!(
            inventory
                .slots()
                .iter()
                .find(|s| !s.is_empty())
                .map(|s| (s.item_id(), s.count)),
            Some(("minecraft:dirt", 1))
        );
    }

    /// A server over a void world: no generation pool, so no tokio runtime needed.
    /// Storage calls in the order they happened.
    type CallLog = Arc<std::sync::Mutex<Vec<String>>>;

    struct RecordingWorld(CallLog);

    impl RecordingWorld {
        fn log(&self, call: impl Into<String>) {
            self.0.lock().unwrap().push(call.into());
        }
    }

    /// Storage that refuses every write but closes cleanly.
    struct RefusingWorld;

    #[async_trait::async_trait]
    impl crate::storage::WorldProvider for RefusingWorld {
        async fn load_column(
            &self,
            _: crate::world::ChunkPos,
            _: i32,
        ) -> crate::storage::StorageResult<Option<crate::storage::ChunkColumn>> {
            Ok(None)
        }
        async fn save_column(
            &self,
            _: crate::world::ChunkPos,
            _: i32,
            _: &crate::storage::ChunkColumn,
        ) -> crate::storage::StorageResult<()> {
            Err(crate::storage::StorageError::Database("disk full".into()))
        }
        async fn flush(&self) -> crate::storage::StorageResult<()> {
            Ok(())
        }
        async fn close(&self) -> crate::storage::StorageResult<()> {
            Ok(())
        }
    }

    /// Storage whose every read fails.
    struct UnreadableWorld;

    #[async_trait::async_trait]
    impl crate::storage::WorldProvider for UnreadableWorld {
        async fn load_column(
            &self,
            _: crate::world::ChunkPos,
            _: i32,
        ) -> crate::storage::StorageResult<Option<crate::storage::ChunkColumn>> {
            Err(crate::storage::StorageError::Database(
                "unreadable column".into(),
            ))
        }
        async fn save_column(
            &self,
            _: crate::world::ChunkPos,
            _: i32,
            _: &crate::storage::ChunkColumn,
        ) -> crate::storage::StorageResult<()> {
            panic!("a failed read must never produce terrain to save")
        }
        async fn flush(&self) -> crate::storage::StorageResult<()> {
            Ok(())
        }
        async fn close(&self) -> crate::storage::StorageResult<()> {
            Ok(())
        }
    }

    /// Streaming drops a column whose storage read fails: the tick doesn't
    /// panic, no chunk entity is created (nothing is generated over it), the
    /// chunk isn't marked loaded for the player and no `LevelChunk` is sent.
    #[test]
    fn a_storage_read_error_drops_the_request() {
        let mut server = void_server();
        assert!(
            !server
                .ecs
                .world()
                .resource::<ChunkManager>()
                .has_generation_pool(),
            "the void world generates inline, right after a storage miss"
        );
        server
            .ecs
            .world_mut()
            .resource_mut::<ChunkManager>()
            .set_provider(Arc::new(UnreadableWorld));
        let (outbound_tx, mut rx) = tokio::sync::mpsc::channel(1 << 16);
        let player = server
            .spawn_player(PlayerSpawnData {
                session_id: 1,
                display_name: "Steve".into(),
                xuid: None,
                uuid: Some("00000000-0000-0000-0000-000000000001".into()),
                runtime_id: 1,
                position: DVec3::new(0.5, 17.0, 0.5),
                outbound_tx,
                saved_data: None,
                chunk_radius: 2,
            })
            .unwrap();
        assert!(
            server
                .ecs
                .world()
                .get::<ChunkLoader>(player)
                .unwrap()
                .has_pending(),
            "the player starts with chunks to load"
        );

        // Reads finish in the background; each failure leaves the queue.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            server.tick();
            let world = server.ecs.world();
            if !world.get::<ChunkLoader>(player).unwrap().has_pending()
                && world.resource::<crate::world::ecs::ColumnLoads>().is_idle()
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the reads never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        let world = server.ecs.world_mut();
        assert!(world.resource::<ChunkManager>().is_empty());
        assert_eq!(
            world
                .query::<&crate::world::ecs::ChunkData>()
                .iter(world)
                .count(),
            0
        );
        let loader = world.get::<ChunkLoader>(player).unwrap();
        assert_eq!(loader.loaded_count(), 0);
        assert!(!loader.is_loaded(0, 0));
        let mut level_chunks = 0;
        while let Ok(packet) = rx.try_recv() {
            if packet.data.packet_id() == McpePacketName::LevelChunkPacket {
                level_chunks += 1;
            }
        }
        assert_eq!(level_chunks, 0);
    }

    /// Storage whose first read of each column fails, as while its database is
    /// opened again.
    #[derive(Default)]
    struct ShutForAMoment(std::sync::Mutex<HashSet<(i32, i32)>>);

    #[async_trait::async_trait]
    impl crate::storage::WorldProvider for ShutForAMoment {
        async fn load_column(
            &self,
            pos: crate::world::ChunkPos,
            _: i32,
        ) -> crate::storage::StorageResult<Option<crate::storage::ChunkColumn>> {
            if self.0.lock().unwrap().insert((pos.x, pos.z)) {
                return Err(crate::storage::StorageError::Database("shut".into()));
            }
            Ok(None)
        }
        async fn save_column(
            &self,
            _: crate::world::ChunkPos,
            _: i32,
            _: &crate::storage::ChunkColumn,
        ) -> crate::storage::StorageResult<()> {
            Ok(())
        }
        async fn flush(&self) -> crate::storage::StorageResult<()> {
            Ok(())
        }
        async fn close(&self) -> crate::storage::StorageResult<()> {
            Ok(())
        }
    }

    /// A player who does not move gets the columns that failed once.
    #[test]
    fn columns_that_failed_for_a_moment_reach_a_player_who_stands_still() {
        let mut server = void_server();
        server
            .ecs
            .world_mut()
            .resource_mut::<ChunkManager>()
            .set_provider(Arc::new(ShutForAMoment::default()));
        let (outbound_tx, mut rx) = tokio::sync::mpsc::channel(1 << 16);
        let player = server
            .spawn_player(PlayerSpawnData {
                session_id: 1,
                display_name: "Steve".into(),
                xuid: None,
                uuid: Some("00000000-0000-0000-0000-000000000001".into()),
                runtime_id: 1,
                position: DVec3::new(0.5, 17.0, 0.5),
                outbound_tx,
                saved_data: None,
                chunk_radius: 1,
            })
            .unwrap();
        let view = |server: &GameServer| {
            let loader = server.ecs.world().get::<ChunkLoader>(player).unwrap();
            (loader.queue_len(), loader.loaded_count())
        };
        let (queued, _) = view(&server);
        assert!(queued > 0);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while view(&server) != (0, queued) {
            assert!(std::time::Instant::now() < deadline, "{:?}", view(&server));
            server.tick();
            while rx.try_recv().is_ok() {}
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    struct RefusingPlayers;

    #[async_trait::async_trait]
    impl crate::storage::PlayerProvider for RefusingPlayers {
        async fn load(&self, _: uuid::Uuid) -> crate::storage::StorageResult<Option<PlayerData>> {
            Ok(None)
        }
        async fn save(&self, _: uuid::Uuid, _: &PlayerData) -> crate::storage::StorageResult<()> {
            Err(crate::storage::StorageError::Database("disk full".into()))
        }
        async fn close(&self) -> crate::storage::StorageResult<()> {
            Ok(())
        }
    }

    /// Saves that fail at shutdown are counted, so the shutdown is not clean
    /// even though every provider closed.
    #[tokio::test]
    async fn failed_shutdown_saves_make_the_shutdown_unclean() {
        use crate::world::ecs::ChunkManagerWorldExt;
        let mut server = void_server();
        let world = server.ecs.world_mut();
        world
            .resource_mut::<ChunkManager>()
            .set_provider(Arc::new(RefusingWorld));
        world.insert_resource(types::PlayerProviderResource(Arc::new(RefusingPlayers)));
        world.get_or_create_chunk(0, 0).unwrap();
        let (outbound_tx, _rx) = tokio::sync::mpsc::channel(256);
        server
            .spawn_player(PlayerSpawnData {
                session_id: 1,
                display_name: "Steve".into(),
                xuid: None,
                uuid: Some("00000000-0000-0000-0000-000000000001".into()),
                runtime_id: 1,
                position: DVec3::new(0.5, 17.0, 0.5),
                outbound_tx,
                saved_data: None,
                chunk_radius: 2,
            })
            .unwrap();

        let result = server.save_and_close_storage().await;
        assert_eq!(
            result,
            StorageShutdown {
                players_saved: 0,
                players_failed: 1,
                chunks_saved: 0,
                chunks_failed: 1,
                level_saved: true,
                closed: true,
            }
        );
        assert!(!result.is_clean());
    }

    #[async_trait::async_trait]
    impl crate::storage::WorldProvider for RecordingWorld {
        async fn load_column(
            &self,
            _: crate::world::ChunkPos,
            _: i32,
        ) -> crate::storage::StorageResult<Option<crate::storage::ChunkColumn>> {
            Ok(None)
        }
        async fn save_column(
            &self,
            pos: crate::world::ChunkPos,
            _: i32,
            column: &crate::storage::ChunkColumn,
        ) -> crate::storage::StorageResult<()> {
            let mobs = column.actors.len();
            self.log(format!("save chunk {} with {mobs} mobs", pos.x));
            Ok(())
        }
        async fn flush(&self) -> crate::storage::StorageResult<()> {
            self.log("flush world");
            Ok(())
        }
        async fn close(&self) -> crate::storage::StorageResult<()> {
            self.log("close world");
            Ok(())
        }
    }

    #[async_trait::async_trait]
    impl crate::storage::level::LevelRecordStore for RecordingWorld {
        async fn load_level_records(
            &self,
        ) -> crate::storage::StorageResult<Vec<crate::storage::level::RawRecord>> {
            Ok(Vec::new())
        }
        async fn save_level_records(
            &self,
            puts: Vec<crate::storage::level::RawRecord>,
            _: Vec<Vec<u8>>,
        ) -> crate::storage::StorageResult<()> {
            use crate::storage::level::records::{
                SCOREBOARD_KEY, StoredIdentity, StoredScoreboard,
            };
            let board = puts.iter().find(|(key, _)| key == SCOREBOARD_KEY);
            let board = StoredScoreboard::decode(&board.expect("a scoreboard").1).unwrap();
            let mobs = board.entries.iter();
            let mobs = mobs.filter(|(_, holder)| matches!(holder, StoredIdentity::Entity(_)));
            self.log(format!("save level with {} mob scores", mobs.count()));
            Ok(())
        }
    }

    struct RecordingPlayers(CallLog);

    #[async_trait::async_trait]
    impl crate::storage::PlayerProvider for RecordingPlayers {
        async fn load(&self, _: uuid::Uuid) -> crate::storage::StorageResult<Option<PlayerData>> {
            Ok(None)
        }
        async fn save(&self, _: uuid::Uuid, _: &PlayerData) -> crate::storage::StorageResult<()> {
            self.0.lock().unwrap().push("save player".into());
            Ok(())
        }
        async fn close(&self) -> crate::storage::StorageResult<()> {
            self.0.lock().unwrap().push("close players".into());
            Ok(())
        }
    }

    /// The process can be killed at any point of the final save. Changed chunks
    /// and players, between which items move, are written one right after the
    /// other, a mob's new chunk before the one it left, and what no player
    /// misses comes last. Closing the world store drains BlazeDB's writes.
    #[tokio::test]
    async fn the_final_save_writes_what_a_kill_must_not_tear_apart_first() {
        use crate::entity::mob::{SpawnCause, spawn_mob};
        use crate::world::ecs::{ChunkManagerWorldExt, ChunkStateFlags};
        use crate::world::level_data;

        const UNTOUCHED: [i32; 2] = [0, 5];
        const ANIMALS: i32 = 1;
        const EDITED: i32 = 2;
        const WALKED_INTO: i32 = 3;
        let log = CallLog::default();
        let directory = tempfile::tempdir().unwrap();
        let storage = Arc::new(RecordingWorld(log.clone()));
        let mut server = void_server();
        level_data::open(
            crate::storage::level::LevelFiles::new(directory.path()),
            storage.clone(),
            &level_data::new_world(&ServerConfig::default()),
        )
        .await
        .unwrap()
        .apply(server.ecs.world_mut())
        .unwrap();
        let world = server.ecs.world_mut();
        world.resource_mut::<ChunkManager>().set_provider(storage);
        world.insert_resource(types::PlayerProviderResource(Arc::new(RecordingPlayers(
            log.clone(),
        ))));
        let cow = |world: &mut World, x: i32| {
            let feet = DVec3::new(f64::from(x * 16) + 8.5, 16.0, 8.5);
            spawn_mob(world, "minecraft:cow", feet, 0.0, SpawnCause::Spawned).unwrap()
        };
        for x in [EDITED, WALKED_INTO] {
            world.get_or_create_chunk(x, 0).unwrap();
        }
        let walker = cow(world, EDITED);
        server.save_all_chunks().await;
        log.lock().unwrap().clear();

        let world = server.ecs.world_mut();
        for x in UNTOUCHED {
            world.get_or_create_chunk(x, 0).unwrap();
        }
        world.get_or_create_chunk(ANIMALS, 0).unwrap();
        cow(world, ANIMALS);
        world.get_mut::<Position>(walker).unwrap().0.x += 16.0;
        let edited = world.get_or_create_chunk(EDITED, 0).unwrap();
        world
            .get_mut::<ChunkStateFlags>(edited)
            .unwrap()
            .mark_dirty();
        for line in [
            "scoreboard objectives add steps dummy",
            "scoreboard players set @e[type=cow] steps 1",
        ] {
            let answer =
                crate::command::execute(world, crate::command::CommandSource::server(), line);
            assert!(answer.is_success(), "{line}");
        }
        let (outbound_tx, _rx) = tokio::sync::mpsc::channel(256);
        server
            .spawn_player(PlayerSpawnData {
                session_id: 1,
                display_name: "Steve".into(),
                xuid: None,
                uuid: Some("00000000-0000-0000-0000-000000000001".into()),
                runtime_id: 1,
                position: DVec3::new(0.5, 17.0, 0.5),
                outbound_tx,
                saved_data: None,
                chunk_radius: 2,
            })
            .unwrap();

        let result = server.save_and_close_storage().await;
        assert_eq!(
            result,
            StorageShutdown {
                players_saved: 1,
                players_failed: 0,
                chunks_saved: 5,
                chunks_failed: 0,
                level_saved: true,
                closed: true,
            }
        );
        let mut calls = log.lock().unwrap().clone();
        // The two untouched chunks are equal: which goes first means nothing.
        calls[7..9].sort();
        assert_eq!(
            calls,
            [
                "save chunk 3 with 1 mobs",
                "save chunk 2 with 0 mobs",
                "flush world",
                "save player",
                "save level with 2 mob scores",
                "save chunk 1 with 1 mobs",
                "flush world",
                "save chunk 0 with 0 mobs",
                "save chunk 5 with 0 mobs",
                "close world",
                "close players",
            ]
        );
    }

    fn void_server() -> GameServer {
        GameServer::with_config(ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        })
    }

    #[test]
    fn game_tick_runs_physics_set_for_bodies_in_loaded_chunks() {
        let mut server = void_server();
        let world = server.ecs.world_mut();
        let chunk = world
            .spawn(crate::world::ecs::ChunkData::new(
                crate::world::chunk::Chunk::new(0, 0),
            ))
            .id();
        world
            .resource_mut::<ChunkManager>()
            .insert(crate::world::ecs::ChunkPosition::new(0, 0), chunk);
        let entity = world
            .spawn((
                Living,
                // Centred in the chunk: neighbouring chunks are unloaded and
                // therefore solid.
                Position(DVec3::new(8.0, 10.0, 8.0)),
                Velocity(DVec3::ZERO),
                OnGround(false),
                crate::entity::components::PhysicsBody::living(0.6, 1.8),
            ))
            .id();

        // Living bodies apply gravity after the move: the first tick only
        // builds velocity, the second one moves.
        server.tick();
        server.tick();

        let world = server.ecs.world();
        let position = world.get::<Position>(entity).expect("position");
        let velocity = world.get::<Velocity>(entity).expect("velocity");
        assert!(
            position.0.y < 10.0,
            "scheduled physics should move airborne living entities downward"
        );
        assert!(
            velocity.0.y < 0.0,
            "scheduled physics should leave falling velocity after drag"
        );
    }

    /// The creative inventory is the one BDS 1.26.51 sends: every group with its
    /// icon and every item in order, with network id, data value, block and user
    /// data (the join capture; `creative_inventory.json` is the same list).
    #[test]
    fn the_creative_inventory_is_the_one_bds_sends() {
        use jolyne::valentine::bedrock::codec::{BedrockCodec, VarUInt};
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../bds-extractor/captures/1.26.51/member/join/00047-CreativeContentPacket.bin");
        let bytes = std::fs::read(path).unwrap();
        let mut input = bytes.as_slice();
        let _header = VarUInt::decode(&mut input, ()).unwrap();
        let payload = input;
        let bds = jolyne::valentine::CreativeContentPacket::decode(&mut input, ()).unwrap();
        let mut items = ItemRegistry::new();
        items.load_vanilla();
        let mut blocks = BlockRegistry::new();
        blocks.load_vanilla();
        let ours = GameServer::build_creative_content(
            &items,
            &blocks,
            crate::registry::block::BlockNetworkIds::Hashed,
        );
        assert_eq!((bds.groups.len(), bds.entries.len()), (124, 1980));
        for (index, (ours, bds)) in ours.groups.iter().zip(&bds.groups).enumerate() {
            assert_eq!(ours, bds, "group {index}");
        }
        for (index, (ours, bds)) in ours.entries.iter().zip(&bds.entries).enumerate() {
            assert_eq!(ours, bds, "entry {index}");
        }
        let mut sent = Vec::new();
        ours.encode(&mut sent).unwrap();
        assert!(sent == payload, "the packets differ");
    }

    #[test]
    fn game_tick_runs_entity_lifecycle_systems() {
        let mut server = void_server();
        let entity = server
            .ecs
            .world_mut()
            .spawn((Age(0), DroppedItem, PickupDelay::new(2)))
            .id();

        server.tick();

        let world = server.ecs.world();
        let age = world.get::<Age>(entity).expect("age");
        let pickup_delay = world.get::<PickupDelay>(entity).expect("pickup delay");
        assert_eq!(age.0, 1);
        assert_eq!(pickup_delay.0, 1);
    }

    #[test]
    fn configured_operators_are_granted_on_join_by_proven_xuid() {
        let mut server = GameServer::with_config(ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            operators: vec!["MobBot".into(), "2535400000000042".into()],
            ..ServerConfig::default()
        });
        let mut join = |session_id: u64, name: &str, xuid: Option<&str>| {
            let (outbound_tx, _rx) = tokio::sync::mpsc::channel(256);
            let entity = server
                .spawn_player(PlayerSpawnData {
                    session_id,
                    display_name: name.to_string(),
                    xuid: xuid.map(str::to_owned),
                    uuid: None,
                    runtime_id: session_id as i64,
                    position: DVec3::new(0.5, 17.0, 0.5),
                    outbound_tx,
                    saved_data: None,
                    chunk_radius: 2,
                })
                .expect("fresh player spawns without saved data");
            server
                .ecs
                .world()
                .get::<crate::command::Operator>(entity)
                .is_some()
        };
        assert!(join(1, "Someone", Some("2535400000000042")));
        assert!(!join(2, "Someone", Some("2535400000000043")));
        // A name is nobody's, listed or not, and neither is an XUID as one.
        assert!(!join(3, "MobBot", None));
        assert!(!join(4, "MobBot", Some("2535400000000044")));
        assert!(!join(5, "2535400000000042", None));
    }

    fn join_for_events(server: &mut GameServer, session_id: u64) -> Entity {
        let (outbound_tx, _rx) = tokio::sync::mpsc::channel(256);
        server
            .spawn_player(PlayerSpawnData {
                session_id,
                display_name: format!("Player{session_id}"),
                xuid: None,
                uuid: None,
                runtime_id: session_id as i64,
                position: DVec3::new(0.5, 17.0, 0.5),
                outbound_tx,
                saved_data: None,
                chunk_radius: 2,
            })
            .expect("fresh player spawns without saved data")
    }

    fn drain_events(server: &mut GameServer) -> Vec<crate::ecs::events::ServerEvent> {
        server
            .ecs
            .world_mut()
            .resource_mut::<crate::ecs::events::EventBuffer>()
            .drain()
    }

    fn quits(events: &[crate::ecs::events::ServerEvent]) -> Vec<Entity> {
        events
            .iter()
            .filter_map(|event| match event {
                crate::ecs::events::ServerEvent::PlayerQuit { entity } => Some(*entity),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn shutdown_queues_one_quit_per_online_player_and_keeps_them_spawned() {
        let mut server = void_server();
        let first = join_for_events(&mut server, 5);
        let second = join_for_events(&mut server, 6);
        drain_events(&mut server);
        assert_eq!(server.queue_quit_for_online_players(), 2);
        let mut quit = quits(&drain_events(&mut server));
        quit.sort();
        let mut expected = vec![first, second];
        expected.sort();
        assert_eq!(quit, expected);
        assert!(server.ecs.world().get_entity(first).is_ok());
        assert!(server.ecs.world().get_entity(second).is_ok());
    }

    #[test]
    fn every_despawn_queues_exactly_one_plugin_quit() {
        use bytes::BytesMut;
        use jolyne::valentine::{
            BorrowedMcpePacket, DisconnectPacket, DisconnectPacketMessages,
            DisconnectPacketMessagesUnion, EnumsConnectionDisconnectFailReason, McpePacket,
            McpePacketArgs,
        };
        let mut server = void_server();
        let dropped = join_for_events(&mut server, 5);
        let leaving = join_for_events(&mut server, 6);
        drain_events(&mut server);

        // A network-level drop despawns without any client packet.
        server.despawn_player(5);
        assert_eq!(quits(&drain_events(&mut server)), [dropped]);
        server.despawn_player(5);
        assert!(drain_events(&mut server).is_empty(), "already gone");

        // A client disconnect packet keeps the player for the leave path's save, so it
        // queues nothing itself; the leave path's despawn then queues exactly one quit.
        let packet = McpePacket::from(DisconnectPacket {
            reason: EnumsConnectionDisconnectFailReason::Disconnected,
            messages: DisconnectPacketMessagesUnion::DisconnectPacketMessages(
                DisconnectPacketMessages {
                    message: "bye".into(),
                    filtered_message: "bye".into(),
                },
            ),
        });
        let mut buf = BytesMut::new();
        packet.data.encode_inner(&mut buf, 0, 0).unwrap();
        let borrowed = BorrowedMcpePacket::decode_inner(&mut buf.freeze()).unwrap();
        server.route_packet(6, McpePacketArgs, borrowed);
        assert!(
            quits(&drain_events(&mut server)).is_empty(),
            "the player stays until the leave path saves it"
        );
        server.despawn_player(6);
        assert_eq!(quits(&drain_events(&mut server)), [leaving]);
    }

    #[test]
    fn plugin_join_fires_once_after_the_client_has_spawned() {
        use crate::ecs::events::ServerEvent;
        let joins = |events: &[ServerEvent]| -> Vec<(Entity, String, String)> {
            events
                .iter()
                .filter_map(|event| match event {
                    ServerEvent::PlayerJoin {
                        entity,
                        player_id,
                        username,
                    } => Some((*entity, player_id.clone(), username.clone())),
                    _ => None,
                })
                .collect()
        };
        let mut server = void_server();
        let (outbound_tx, _rx) = tokio::sync::mpsc::channel(4096);
        let entity = server
            .spawn_player(PlayerSpawnData {
                session_id: 5,
                display_name: "Joiner".to_string(),
                xuid: None,
                uuid: Some("00000000-0000-0000-0000-000000000005".to_string()),
                runtime_id: 5,
                position: DVec3::new(0.5, 17.0, 0.5),
                outbound_tx,
                saved_data: None,
                chunk_radius: 2,
            })
            .expect("fresh player spawns without saved data");
        assert!(
            joins(&drain_events(&mut server)).is_empty(),
            "no join while the client is still loading"
        );
        let mut seen = Vec::new();
        for _ in 0..20 {
            let awaiting = server
                .ecs
                .world()
                .get::<AwaitingSpawnStatus>(entity)
                .is_some();
            server.tick();
            let tick_joins = joins(&drain_events(&mut server));
            if !tick_joins.is_empty() {
                assert!(
                    awaiting,
                    "join is queued on the tick the spawn status goes out"
                );
                assert!(
                    server
                        .ecs
                        .world()
                        .get::<AwaitingSpawnStatus>(entity)
                        .is_none(),
                    "join is queued only once the client has spawned"
                );
            }
            seen.extend(tick_joins);
        }
        assert_eq!(
            seen,
            [(
                entity,
                "00000000-0000-0000-0000-000000000005".to_string(),
                "Joiner".to_string()
            )],
            "exactly one join"
        );
    }

    #[test]
    fn player_spawn_sets_join_chunk_gate_without_network_io() {
        let mut server = GameServer::with_config(ServerConfig {
            max_chunk_radius: 4,
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        });
        // Room for the whole join (about 40 packets) so none is dropped.
        let (outbound_tx, mut outbound_rx) = tokio::sync::mpsc::channel(64);

        let entity = server
            .spawn_player(PlayerSpawnData {
                session_id: 42,
                display_name: "smoke".to_string(),
                xuid: None,
                uuid: Some("00000000-0000-0000-0000-000000000042".to_string()),
                runtime_id: 7,
                position: DVec3::new(0.5, 17.0, 0.5),
                outbound_tx,
                saved_data: None,
                chunk_radius: 2,
            })
            .expect("valid player spawn");

        {
            let world = server.ecs.world();
            let chunk_radius = world.get::<ChunkRadius>(entity).expect("chunk radius");
            assert_eq!(chunk_radius.0, 2);

            let chunk_loader = world.get::<ChunkLoader>(entity).expect("chunk loader");
            assert_eq!(chunk_loader.position(), (0, 0));
            // The whole view of radius 2.
            assert_eq!(chunk_loader.queue_len(), 25);
            assert_eq!(chunk_loader.queue().first(), Some(&(0, 0)));
            assert!(
                chunk_loader.has_pending(),
                "spawn should leave chunk publish work queued for the join gate"
            );

            let session = world.get::<PlayerSession>(entity).expect("player session");
            assert_eq!(session.packets_dropped(), 0);
        }

        // jolyne's join already answered RequestChunkRadius and sent the actor
        // identifiers with StartGame; BDS sends neither again after spawn.
        let mut names = Vec::new();
        while let Ok(packet) = outbound_rx.try_recv() {
            names.push(packet.data.packet_id());
        }
        for duplicate in [
            McpePacketName::ChunkRadiusUpdatedPacket,
            McpePacketName::AvailableActorIdentifiersPacket,
        ] {
            assert!(
                !names.contains(&duplicate),
                "{duplicate:?} resent: {names:?}"
            );
        }
    }

    /// The streamed spawn hands the player over at its radius request, before
    /// `PlayStatus(PlayerSpawn)`. The first tick sends the view
    /// (`NetworkChunkPublisherUpdate`) and then `PlayerSpawn`, once; the
    /// terrain, loaded in the background, follows the view.
    #[test]
    fn first_tick_after_join_sends_view_then_player_spawn_and_terrain_follows() {
        let mut server = GameServer::with_config(ServerConfig {
            max_chunk_radius: 4,
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        });
        let (outbound_tx, mut outbound_rx) = tokio::sync::mpsc::channel(1024);
        server
            .spawn_player(PlayerSpawnData {
                session_id: 42,
                display_name: "smoke".to_string(),
                xuid: None,
                uuid: Some("00000000-0000-0000-0000-000000000042".to_string()),
                runtime_id: 7,
                position: DVec3::new(0.5, 17.0, 0.5),
                outbound_tx,
                saved_data: None,
                chunk_radius: 4,
            })
            .expect("fresh player spawns");
        let mut drain = || {
            let mut names = Vec::new();
            while let Ok(packet) = outbound_rx.try_recv() {
                names.push(packet.data.packet_id());
            }
            names
        };
        assert!(
            !drain().contains(&McpePacketName::PlayStatusPacket),
            "PlayerSpawn waits for the first view"
        );

        server.tick();
        let first = drain();
        let position = |name| first.iter().position(|sent| *sent == name);
        let publisher = position(McpePacketName::NetworkChunkPublisherUpdatePacket)
            .unwrap_or_else(|| panic!("no publisher update on the first tick: {first:?}"));
        let spawn = position(McpePacketName::PlayStatusPacket)
            .unwrap_or_else(|| panic!("no PlayerSpawn on the first tick: {first:?}"));
        assert!(publisher < spawn, "{first:?}");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut later = Vec::new();
        while !later.contains(&McpePacketName::LevelChunkPacket) {
            assert!(std::time::Instant::now() < deadline, "no terrain followed");
            std::thread::sleep(std::time::Duration::from_millis(2));
            server.tick();
            later.extend(drain());
        }
        assert!(
            !later.contains(&McpePacketName::PlayStatusPacket),
            "PlayerSpawn is sent once"
        );
    }

    /// Without a configured place a player starts on the grass of a flat world, at
    /// the height BDS has it, or where an old world of ours has it: from y 17, where
    /// all once started, the fall to y -60 would kill.
    #[test]
    fn players_start_on_the_ground_of_a_flat_world() {
        use crate::world::{WorldConfig, WorldGenerator};
        for (generator, ground) in [
            (WorldGenerator::SuperFlat, -60),
            (WorldGenerator::RaisedFlat, 4),
        ] {
            let mut server = GameServer::with_config(ServerConfig {
                world: WorldConfig {
                    generator,
                    ..WorldConfig::default()
                },
                ..ServerConfig::default()
            });
            let world = server.ecs.world_mut();
            let start = &world
                .resource::<types::ServerWorldTemplate>()
                .0
                .start_game_template;
            let feet = f64::from(start.position.y) - crate::entity::PLAYER_EYE_HEIGHT;
            assert!((feet - f64::from(ground)).abs() < 1e-4, "{feet}");
            assert_eq!(start.settings.default_spawn_block_position.y, ground);
            let respawn = world.resource::<crate::entity::player_life::respawn::WorldSpawn>();
            assert_eq!(respawn.0.y.floor() as i32, ground + 1);
        }
    }

    /// The view streams within the player's send window: the first tick sends
    /// one window of columns nearest first, nothing more goes out until the
    /// client requests sub-chunks, and every request lets more through until
    /// the whole view arrived, each column once.
    #[test]
    fn the_view_streams_within_the_acknowledged_send_window() {
        use super::packet_queues::{ChunkAction, ChunkPacketQueue};
        use crate::world::ecs::{
            ChunkData, ChunkManagerWorldExt, ChunkNetCache, ColumnLoads, EncodedColumn, SendWindow,
        };
        use jolyne::valentine::SubChunkRequestPacket;
        use jolyne::valentine::types::{
            DimensionType, SubChunkPacketPayloadSubChunkPosOffset, SubChunkPos,
        };

        let radius = 8;
        let mut server = GameServer::with_config(ServerConfig {
            max_chunk_radius: radius,
            world: crate::world::WorldConfig {
                generator: crate::world::WorldGenerator::SuperFlat,
                ..crate::world::WorldConfig::default()
            },
            ..ServerConfig::default()
        });
        // The view. It is there before the
        // player joins, encoded too: a column waits only three seconds for its
        // request, and a busy machine may take longer to prepare them all.
        let in_view =
            |(x, z): (i32, i32)| crate::world::ecs::ChunkLoader::is_in_view_range(x, z, radius);
        let view: Vec<_> = (-radius..=radius)
            .flat_map(|x| (-radius..=radius).map(move |z| (x, z)))
            .filter(|&c| in_view(c))
            .collect();
        let world = server.ecs.world_mut();
        let ids = super::types::block_network_ids(world);
        for &(x, z) in &view {
            let column = world.get_or_create_chunk(x, z).expect("a flat column");
            let contents = &world.get::<ChunkData>(column).expect("contents").inner;
            let encoded = Arc::new(EncodedColumn::encode(contents, ids));
            world.entity_mut(column).insert(ChunkNetCache::new(encoded));
        }
        let view = view.len();
        let (outbound_tx, mut outbound_rx) = tokio::sync::mpsc::channel(4096);
        let player = server
            .spawn_player(PlayerSpawnData {
                session_id: 42,
                display_name: "streamer".to_string(),
                xuid: None,
                uuid: Some("00000000-0000-0000-0000-000000000043".to_string()),
                runtime_id: 7,
                position: DVec3::new(0.5, -50.0, 0.5),
                outbound_tx,
                saved_data: None,
                chunk_radius: radius,
            })
            .expect("fresh player spawns");
        // Columns that arrived this tick, in order.
        let mut columns = || {
            let mut columns = Vec::new();
            while let Ok(packet) = outbound_rx.try_recv() {
                if let McpePacketData::LevelChunkPacket(chunk) = packet.data {
                    assert!(chunk.client_request_sub_chunk_limit.unwrap_or(0) > 0);
                    columns.push((chunk.chunk_position.x, chunk.chunk_position.z));
                }
            }
            columns
        };

        // Ticks until `ticks` in a row sent nothing new with no column left
        // loading in the background, however long a busy machine takes for
        // that; returns what was sent.
        let mut settle = |server: &mut GameServer, ticks: usize| {
            let started = std::time::Instant::now();
            let mut sent = Vec::new();
            let mut quiet = 0;
            while quiet < ticks || sent.is_empty() {
                assert!(started.elapsed() < std::time::Duration::from_secs(60));
                std::thread::sleep(std::time::Duration::from_millis(2));
                server.tick();
                let more = columns();
                let idle = server.ecs.world().resource::<ColumnLoads>().is_idle();
                quiet = if more.is_empty() && idle {
                    quiet + 1
                } else {
                    0
                };
                sent.extend(more);
            }
            sent
        };

        let first = settle(&mut server, 20);
        assert_eq!(
            first.len(),
            SendWindow::INITIAL,
            "one window, then nothing more without requests"
        );

        let mut received: Vec<(i32, i32)> = first.clone();
        let mut unacked = first;
        for _ in 0..100 {
            // The client requests every column it got, like load_bench does.
            let requests = unacked.drain(..).map(|(x, z)| {
                (
                    player,
                    ChunkAction::SubchunkRequest(SubChunkRequestPacket {
                        dimension_type: DimensionType { value: 0 },
                        sub_chunk_position_offset_list: vec![
                            SubChunkPacketPayloadSubChunkPosOffset::default(),
                        ],
                        center_pos: SubChunkPos {
                            subchunk_position_x: x,
                            subchunk_position_y: -4,
                            subchunk_position_z: z,
                        },
                    }),
                )
            });
            server
                .ecs
                .world_mut()
                .resource_mut::<ChunkPacketQueue>()
                .0
                .extend(requests);
            // The requests reopen the window.
            let more = settle(&mut server, 5);
            assert!(!more.is_empty(), "requests reopen the window");
            received.extend(&more);
            unacked = more;
            if received.len() >= view {
                break;
            }
        }
        let distinct: std::collections::HashSet<_> = received.iter().copied().collect();
        assert_eq!(received.len(), view, "every column once");
        assert_eq!(distinct.len(), view);
        assert!(distinct.iter().all(|&c| in_view(c)));
    }
}

#[cfg(test)]
mod saved_inventory_validation_tests {
    use super::*;
    use crate::storage::{StorageError, StoredItemStack};

    #[test]
    fn a_broken_late_saved_slot_cannot_publish_a_reset_or_partial_player() {
        let mut server = GameServer::with_config(ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        });
        let uuid = uuid::Uuid::from_u128(42).to_string();
        let saved = PlayerData {
            uuid: uuid.clone(),
            inventory: vec![StoredItemStack {
                item_id: "minecraft:stick".into(),
                count: 3,
                ..Default::default()
            }],
            cursor: StoredItemStack {
                item_id: "minecraft:diamond_sword".into(),
                count: 1,
                damage: -1,
                ..Default::default()
            },
            ..Default::default()
        };
        let entities_before = server.ecs.world().entities().len();
        let (outbound_tx, mut outbound_rx) = tokio::sync::mpsc::channel(32);
        let result = server.spawn_player(PlayerSpawnData {
            session_id: 42,
            display_name: "saved-inventory".into(),
            xuid: None,
            uuid: Some(uuid),
            runtime_id: 7,
            position: glam::DVec3::new(0.5, 17.0, 0.5),
            outbound_tx,
            saved_data: Some(saved),
            chunk_radius: 0,
        });
        assert!(matches!(result, Err(StorageError::Deserialization(_))));
        assert_eq!(server.ecs.world().entities().len(), entities_before);
        assert!(
            server
                .ecs
                .world()
                .resource::<OnlinePlayers>()
                .get(42)
                .is_none()
        );
        assert!(
            outbound_rx.try_recv().is_err(),
            "invalid saved state must not emit a successful join"
        );
        for _ in 0..3 {
            server.tick();
        }
        assert!(
            !server
                .ecs
                .world_mut()
                .resource_mut::<crate::ecs::events::EventBuffer>()
                .drain()
                .iter()
                .any(|event| matches!(event, crate::ecs::events::ServerEvent::PlayerJoin { .. })),
            "a refused join never reaches plugins"
        );
    }

    /// Packs that changed since a player left cost it nothing: an item of one
    /// that is gone, a stack larger than the item now stacks to and armour that
    /// no longer is come back in their slots, and are saved as they were.
    #[test]
    fn items_of_changed_packs_are_kept() {
        let item = |item_id: &str, count, damage, nbt: Option<Vec<u8>>| StoredItemStack {
            item_id: item_id.into(),
            count,
            damage,
            nbt,
            ..Default::default()
        };
        let gone = || item("addon:gone", 40, 3, Some(vec![1, 2, 3]));
        let pearls = || item("minecraft:ender_pearl", 64, 0, None);
        let uuid = uuid::Uuid::from_u128(43).to_string();
        let mut server = GameServer::with_config(ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        });
        let (outbound_tx, _outbound_rx) = tokio::sync::mpsc::channel(1024);
        let player = server
            .spawn_player(PlayerSpawnData {
                session_id: 43,
                display_name: "kept".into(),
                xuid: None,
                uuid: Some(uuid.clone()),
                runtime_id: 8,
                position: glam::DVec3::new(0.5, 17.0, 0.5),
                outbound_tx,
                saved_data: Some(PlayerData {
                    uuid,
                    inventory: vec![gone(), pearls()],
                    armour: [gone(), pearls(), Default::default(), Default::default()],
                    offhand: gone(),
                    cursor: gone(),
                    ender_chest: vec![pearls(), gone()],
                    ..Default::default()
                }),
                chunk_radius: 0,
            })
            .expect("the player joins");
        let world = server.ecs.world();
        let held = world.get::<MainInventory>(player).unwrap().0.item(0);
        let sent = inventory::wire_item(held.unwrap(), types::block_network_ids(world))
            .expect("clients are shown it");
        let unknown = world.resource::<types::ItemRegistryResource>().0.clone();
        let unknown = unknown.get_by_name("minecraft:unknown").unwrap();
        assert_eq!(
            (i32::from(sent.id), sent.stacksize),
            (unknown.network_id(), 40)
        );
        // A client cannot turn it into what it is shown as.
        let ids = types::block_network_ids(world);
        let items = &world.resource::<types::ItemRegistryResource>().0;
        assert!(inventory::validated_item(&sent, items, ids).is_none());

        let (_, saved) = player_record(world, player).unwrap();
        let same = |a: &StoredItemStack, b: &StoredItemStack| {
            let what = |s: &StoredItemStack| (s.item_id.clone(), s.count, s.damage, s.nbt.clone());
            assert_eq!(what(a), what(b));
        };
        same(&saved.inventory[0], &gone());
        same(&saved.inventory[1], &pearls());
        same(&saved.armour[0], &gone());
        same(&saved.armour[1], &pearls());
        same(&saved.offhand, &gone());
        same(&saved.cursor, &gone());
        same(&saved.ender_chest[0], &pearls());
        same(&saved.ender_chest[1], &gone());
    }

    /// Whether a player follows the world's default game mode survives a
    /// rejoin: `/gamemode survival` in a survival world does not turn into
    /// `/gamemode default`, and a follower takes a default that changed
    /// meanwhile.
    #[test]
    fn following_the_default_game_mode_survives_a_rejoin() {
        use crate::command::{CommandSource, execute};
        use crate::entity::player_life::actor_data::ExplicitGameMode;

        let join = |default_gamemode, saved: Option<PlayerData>| {
            let mut server = GameServer::with_config(ServerConfig {
                world: crate::world::WorldConfig::void_spawn_platform(1),
                default_gamemode,
                ..ServerConfig::default()
            });
            let (outbound_tx, outbound_rx) = tokio::sync::mpsc::channel(1024);
            let entity = server
                .spawn_player(PlayerSpawnData {
                    session_id: 44,
                    display_name: "Alice".into(),
                    xuid: None,
                    uuid: Some(uuid::Uuid::from_u128(44).to_string()),
                    runtime_id: 8,
                    position: glam::DVec3::new(0.5, 17.0, 0.5),
                    outbound_tx,
                    saved_data: saved,
                    chunk_radius: 0,
                })
                .expect("valid player spawn");
            (server, entity, outbound_rx)
        };
        // The command, the mode played after a rejoin into a creative world.
        for (command, own, rejoined) in [
            ("gamemode default Alice", false, GameMode::Creative),
            ("gamemode survival Alice", true, GameMode::Survival),
            ("gamemode adventure Alice", true, GameMode::Adventure),
        ] {
            let (mut server, entity, _rx) = join(GameMode::Survival, None);
            let world = server.ecs.world_mut();
            let output = execute(world, CommandSource::server(), command);
            assert!(output.is_success(), "{command}: {output:?}");
            let (_, record) = player_record(world, entity).expect("a player record");

            let (server, entity, _rx) = join(GameMode::Creative, Some(record));
            let world = server.ecs.world();
            assert_eq!(world.get::<GameMode>(entity), Some(&rejoined), "{command}");
            assert_eq!(
                world.get::<ExplicitGameMode>(entity).is_some(),
                own,
                "{command}"
            );
        }
    }

    /// `/spawnpoint`, `/tag` and `/recipe` state and the time awake go through
    /// the stored record (JSON, as the player store writes it) into the next
    /// join; a player who left dead comes back rested.
    #[test]
    fn spawn_point_tags_and_recipes_round_trip_through_the_player_record() {
        use crate::command::exec::UnlockedRecipes;
        use crate::entity::components::Tags;
        use crate::entity::player_life::respawn::PlayerSpawnPoint;

        let uuid = uuid::Uuid::from_u128(43);
        let join = |saved: Option<PlayerData>| {
            let mut server = GameServer::with_config(ServerConfig {
                world: crate::world::WorldConfig::void_spawn_platform(1),
                ..ServerConfig::default()
            });
            let (outbound_tx, outbound_rx) = tokio::sync::mpsc::channel(1024);
            let entity = server
                .spawn_player(PlayerSpawnData {
                    session_id: 43,
                    display_name: "saved-state".into(),
                    xuid: None,
                    uuid: Some(uuid.to_string()),
                    runtime_id: 8,
                    position: glam::DVec3::new(0.5, 17.0, 0.5),
                    outbound_tx,
                    saved_data: saved,
                    chunk_radius: 0,
                })
                .expect("valid player spawn");
            (server, entity, outbound_rx)
        };

        let (mut server, entity, _rx) = join(None);
        let world = server.ecs.world_mut();
        let recipes = vec!["minecraft:crafting_table".to_owned()];
        world.entity_mut(entity).insert((
            PlayerSpawnPoint::at(glam::DVec3::new(3.5, 71.62, -2.5)),
            Tags(vec!["second".into(), "first".into()]),
            UnlockedRecipes(recipes.clone()),
            TimeSinceRest(71_000),
        ));
        let (saved_uuid, record) = player_record(world, entity).expect("a player record");
        assert_eq!(saved_uuid, uuid);
        let stored = serde_json::to_vec(&record).unwrap();
        let loaded: PlayerData = serde_json::from_slice(&stored).unwrap();

        world
            .entity_mut(entity)
            .insert(crate::entity::player_life::Dead);
        let (_, dead) = player_record(world, entity).expect("a player record");
        assert_eq!(dead.time_since_rest, 0);

        let (server, entity, _rx) = join(Some(loaded));
        let world = server.ecs.world();
        assert_eq!(
            world.get::<TimeSinceRest>(entity),
            Some(&TimeSinceRest(71_000))
        );
        assert_eq!(
            world.get::<PlayerSpawnPoint>(entity),
            Some(&PlayerSpawnPoint::at(glam::DVec3::new(3.5, 71.62, -2.5)))
        );
        assert_eq!(
            world.get::<Tags>(entity).map(|t| t.0.clone()),
            Some(vec!["second".to_owned(), "first".to_owned()])
        );
        assert_eq!(
            world.get::<UnlockedRecipes>(entity).map(|r| r.0.clone()),
            Some(recipes)
        );

        // A record from before these fields joins with none of them.
        let mut old: serde_json::Value = serde_json::from_slice(&stored).unwrap();
        for field in ["spawn_point", "tags", "unlocked_recipes"] {
            old.as_object_mut().unwrap().remove(field);
        }
        let (server, entity, _rx) = join(Some(serde_json::from_value(old).unwrap()));
        let world = server.ecs.world();
        assert!(world.get::<PlayerSpawnPoint>(entity).is_none());
        assert!(world.get::<Tags>(entity).is_none());
        assert!(world.get::<UnlockedRecipes>(entity).is_none());

        // A spawn point that is not a position is refused like the rest.
        let mut bad = record.clone();
        bad.spawn_point = Some([f64::NAN, 70.0, 0.0]);
        assert!(bad.validate(uuid).is_err());
    }
}
