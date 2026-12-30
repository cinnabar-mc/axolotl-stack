//! ECS application wrapper.

use bevy_ecs::prelude::*;
use bevy_tasks::{ComputeTaskPool, TaskPoolBuilder};

use super::events::{ActionQueue, EventBuffer};
use super::resources::*;
use super::schedules::*;

/// Main ECS application wrapper for Unastar: one dimension's world, its
/// schedule ([`DimensionTick`]) included.
pub struct UnastarEcs {
    world: World,
}

impl UnastarEcs {
    /// Create a new ECS application with default resources.
    pub fn new() -> Self {
        // Initialize the compute task pool for multi-threaded system scheduling.
        // bevy_ecs's multi-threaded executor uses ComputeTaskPool internally.
        ComputeTaskPool::get_or_init(|| TaskPoolBuilder::default().build());

        let mut world = World::new();

        // Insert global resources
        world.insert_resource(TickCounter::default());
        world.insert_resource(RealTime::default());
        world.insert_resource(EventBuffer::default());
        world.insert_resource(ActionQueue::default());
        world.insert_resource(TickStages::default());

        // Build tick schedule with ordered system sets
        let mut tick_schedule = Schedule::new(DimensionTick);
        tick_schedule.configure_sets(
            (
                PacketApplySet,
                BlockWorkSet,
                PhysicsSet,
                EntityLogicSet,
                ChunkSet,
                NetworkSendSet,
                CleanupSet,
            )
                .chain(),
        );

        // Stage markers between the sets (see `TickStages`).
        tick_schedule.add_systems((
            (|mut stages: ResMut<TickStages>| {
                stages.begin();
                stages.mark("packets");
            })
            .before(PacketApplySet),
            stage_marker("blocks")
                .after(PacketApplySet)
                .before(BlockWorkSet),
            stage_marker("physics")
                .after(BlockWorkSet)
                .before(PhysicsSet),
            stage_marker("entities")
                .after(PhysicsSet)
                .before(EntityLogicSet),
            stage_marker("chunks")
                .after(EntityLogicSet)
                .before(ChunkSet),
            stage_marker("network send")
                .after(ChunkSet)
                .before(NetworkSendSet),
            stage_marker("cleanup")
                .after(NetworkSendSet)
                .before(CleanupSet),
        ));

        world.add_schedule(tick_schedule);
        Self { world }
    }

    /// Get mutable access to the ECS world.
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// Get read access to the ECS world.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// The world alone, to park it ([`crate::dimension`]).
    pub fn into_world(self) -> World {
        self.world
    }

    /// Get the tick schedule for adding systems.
    pub fn schedule_mut(&mut self) -> &mut Schedule {
        self.world
            .get_resource_or_init::<Schedules>()
            .into_inner()
            .entry(DimensionTick)
    }
}

impl Default for UnastarEcs {
    fn default() -> Self {
        Self::new()
    }
}
