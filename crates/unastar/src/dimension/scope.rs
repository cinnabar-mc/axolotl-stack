//! Which resources belong to the server and not to one dimension.
//!
//! A resource is per dimension unless it is listed here. That is the safe
//! side: state about blocks and actors never mixes two dimensions because
//! somebody forgot it, and a server-wide resource that somebody forgot works
//! in one dimension at a time, which shows.
//!
//! Server-wide state holds no `Entity`, which names nothing outside its
//! world: it holds an [`ActorRef`](super::ActorRef), a session or a unique id.
//!
//! The tests `every_resource_has_a_scope` and
//! `server_wide_state_holds_no_bare_entity` (`scope_tests.rs`) read the crate's sources and
//! compare them with these lists, so a new resource fails the first until it is
//! on one of them.

use bevy_ecs::prelude::*;

/// Lists the server-wide resources, and what moves them between worlds.
macro_rules! server_wide {
    ($($path:ident::$name:ident),* $(,)?) => {
        /// Moves every server-wide resource there is from `from` to `to`.
        ///
        /// A resource that is not there stays away: `to` creates it like
        /// `from` would have.
        pub(super) fn carry(from: &mut World, to: &mut World) {
            $(if let Some(resource) = from.remove_resource::<$path::$name>() {
                to.insert_resource(resource);
            })*
        }

        /// Their names.
        #[cfg(test)]
        pub(super) const SERVER_WIDE: &[&str] = &[$(stringify!($name)),*];

        /// How many of them `world` has.
        #[cfg(test)]
        pub(super) fn count(world: &World) -> usize {
            [$(world.contains_resource::<$path::$name>()),*]
                .into_iter()
                .filter(|there| *there)
                .count()
        }
    };
}

use crate::command as commands;
use crate::command::exec;
use crate::crafting::unlocks;
use crate::ecs::resources as ticks;
use crate::entity::definition::properties;
use crate::entity::mob;
use crate::entity::mob::npc::{dialogue, scenes};
use crate::entity::mob::persistence::loose::projectile as saved_flight;
use crate::entity::mob::{ai, persistence};
use crate::entity::player_life::{authority, respawn, rules as player_rules, sleep};
use crate::entity::spawning;
use crate::registry::cameras;
use crate::registry::entity as actors;
use crate::registry::tables;
use crate::server::autosave;
use crate::server::game;
use crate::server::game::appearance::skin;
use crate::server::game::{
    books, forms, hunger, liquids, lodestone, maps, redstone, roster, types,
};
use crate::server::timer;
use crate::world::weather::cycle;
use crate::world::{clock, ecs as chunks, level_data, rules, scoreboard, weather};

server_wide! {
    // Registries and what is compiled from them, fixed after the start.
    actors::ActorDefinitionRegistry,
    actors::EntityRegistryResource,
    tables::Tables,
    ai::PathBlockTable,
    authority::MotionTable,
    scenes::DialogueScenes,
    books::BookItems,
    commands::CommandRegistry,
    cameras::Cameras,
    exec::FunctionRegistry,
    game::ActorPickItems,
    game::StationRules,
    hunger::ExhaustionValues,
    liquids::LiquidStates,
    mob::MobRegistry,
    player_rules::PlayerRules,
    properties::ActorPropertyRegistry,
    redstone::CircuitTable,
    sleep::SleepIds,
    spawning::NaturalSpawnRules,
    types::BlockRegistryResource,
    types::CraftingCatalogResource,
    types::CraftingExecutorResource,
    types::ItemRegistryResource,
    types::RecipeRegistryResource,
    types::ServerConfigResource,
    types::ServerWorldTemplate,
    unlocks::RecipeUnlocks,
    // Files, storage and statistics.
    chunks::StreamStats,
    exec::ServerFiles,
    exec::ServerIdentity,
    exec::WorldFiles,
    level_data::LevelStorage,
    types::PlayerDataStoreResource,
    types::PlayerProviderResource,
    unlocks::UnlockWork,
    // The state of the world.
    clock::ClockSync,
    cycle::WeatherRandom,
    exec::FunctionSchedule,
    exec::MobEvents,
    exec::RunningFunction,
    exec::Structures,
    exec::TickingAreas,
    level_data::LevelSpawn,
    maps::Maps,
    lodestone::Lodestones,
    maps::Budget,
    maps::NewMaps,
    portals::PortalRecords,
    respawn::WorldSpawn,
    rules::Difficulty,
    rules::GameRules,
    rules::StartGameWorldState,
    rules::WorldTime,
    scoreboard::Scoreboard,
    // Saving: one pass and one hold for all dimensions.
    autosave::Autosave,
    chunks::UnloadWritesPaused,
    ticks::RealTime,
    ticks::TickCounter,
    weather::Weather,
    weather::WeatherLevels,
    // Ids that no two actors of the server share.
    persistence::ActorIds,
    saved_flight::ServerRun,
    types::ItemEntityIdCounter,
    forms::FormIds,
    exchange::LoadingScreens,
    // Who is online, and administration.
    commands::Asker,
    commands::ConsoleNotes,
    dialogue::Initiator,
    exec::ActivePacks,
    exec::Allowlist,
    exec::OperatorList,
    exec::PlayerLimit,
    exec::SaveState,
    exec::ServerSettings,
    exec::StopRequested,
    game::ConsoleCommands,
    online::OnlinePlayers,
    roster::OnlineRoster,
    skin::SkinChecks,
    skin::SkinDeliveries,
    timer::TimerManager,
}

use super::online;
use super::portal::records as portals;
use super::travel::exchange;

/// The resources every dimension has for itself. Only for the test: whatever
/// is not server-wide is per dimension, listed or not.
#[cfg(test)]
pub(super) const PER_DIMENSION: &[&str] = &[
    // What the world is.
    "ChunkLoadConfig",
    "Dimension",
    "DimensionRules",
    "Home",
    "ParkedWorlds",
    // Chunks, blocks and block timers.
    "Batch",
    "ByItself",
    "BlockContainers",
    "Brushing",
    "BlockSyncs",
    "Builds",
    "Campfires",
    "Changed",
    "ChunkManager",
    "ChunkOrder",
    "ChunkTickingState",
    "ColumnLoads",
    "CommandBlocks",
    "CreakingHearts",
    "Deferred",
    "EggTicks",
    "FireTicks",
    "FramedMaps",
    "Gateways",
    "Geysers",
    "GravityChecks",
    "HeldChunkReport",
    "Hisses",
    "Hives",
    "Jukeboxes",
    "Liquids",
    "Loaded",
    "LostFrames",
    "Moves",
    "PastedActors",
    "Placings",
    "Plates",
    "PowerBlocks",
    "PortalWork",
    "Readings",
    "Reckoned",
    "Redstone",
    "RodPulses",
    "RuleSeed",
    "ScaffoldChecks",
    "Sculk",
    "Scheduled",
    "ScheduledBlocks",
    "Searches",
    "WaitingShapes",
    "Spawners",
    "Stirred",
    "StructureBlocks",
    "TickedLayers",
    "TreesLeft",
    "Turns",
    "UnfinishedMoves",
    "Unseen",
    "Untold",
    "Vibrations",
    "WorldLight",
    "Swimmers",
    "Wobbles",
    // What a test does in a chunk's turn.
    "Meddling",
    // Actors, and what players asked for this tick.
    "ActionQueue",
    "BlockPacketQueue",
    "ChatEvents",
    "ChatPacketQueue",
    "ChunkPacketQueue",
    "DefinitionApplyQueue",
    "DelayClocks",
    "Destroyed",
    "DragonFight",
    "DriverInputs",
    "EntityGrid",
    "EventBuffer",
    "FlightBudget",
    "HitSounds",
    "InsomniaClock",
    "InventoryEvents",
    "InventoryPacketQueue",
    "ItemUseQueue",
    "LeashKnots",
    "Markers",
    "MobActionQueue",
    "MovementEvents",
    "MovementPacketQueue",
    "PlacementSlots",
    "NpcInputs",
    "OpenSigns",
    "Paintings",
    "PendingCommands",
    "PlayerTick",
    "PointsOfInterest",
    "Raids",
    "RelayedMoves",
    "RespawnQueue",
    "RideRequests",
    "SavedVillages",
    "Solids",
    "SteerReports",
    "Strongholds",
    "SyncedSounds",
    "ThrowQueue",
    "TraderVisits",
    "Villages",
    "WaitingBlockActions",
    "WakeQueue",
    "WalkBudget",
    "Watch",
    "Ways",
    // Explosion targets and scratch buffers.
    "BlastIndex",
    "ExplosionScratch",
    // Random generators and timings: one per dimension is as good as one.
    "EntityRandom",
    "ExplosionRandom",
    "FireRandom",
    "Fires",
    "Flair",
    "RandomTickRandom",
    "TickStages",
    // Block ids looked up when first needed: the same in every dimension.
    "AnchorIds",
    "ExplosionBlocks",
    "GolemBlocks",
];
