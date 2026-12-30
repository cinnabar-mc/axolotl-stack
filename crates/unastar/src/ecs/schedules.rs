//! ECS system schedules.

use bevy_ecs::prelude::*;
use bevy_ecs::schedule::ScheduleLabel;

/// One tick of one dimension: the schedule in every dimension's world.
/// `GameServer::tick` runs it in each dimension that is awake.
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct DimensionTick;

/// System set for applying packet-driven state changes.
/// Runs before physics so that movement, inventory, blocks, etc.
/// are applied before physics simulation.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PacketApplySet;

/// Chunk turns and other block work after packet application and before physics.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlockWorkSet;

/// System set for physics and movement.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PhysicsSet;

/// System set for entity logic (AI, effects, etc).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct EntityLogicSet;

/// System set for chunk management.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ChunkSet;

/// System set for network sending.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct NetworkSendSet;

/// System set for cleanup and tick increment.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct CleanupSet;
