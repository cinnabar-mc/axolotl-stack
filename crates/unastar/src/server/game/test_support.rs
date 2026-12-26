//! What the headless servers of the replay tests share.

use std::time::{Duration, Instant};

use bevy_ecs::prelude::{Entity, World};
use glam::IVec3;

use super::GameServer;
use super::packet_apply::PlayerPackets;
use super::types::{BlockRegistryResource, ItemRegistryResource};
use crate::entity::EntityRandom;
use crate::entity::systems::BlockSource;
use crate::registry::{BlockRegistry, ItemRegistry};
use crate::world::ecs::{ChunkManager, ChunkViewers, world_to_chunk_coords};
use crate::world::rules::WorldTime;

/// A world with the vanilla registries, in which blocks can roll their drops
/// from `seed`.
pub(crate) fn drops_world(seed: u64) -> World {
    let mut items = ItemRegistry::new();
    items.load_vanilla();
    let mut world = World::new();
    world.insert_resource(ItemRegistryResource(items.into()));
    world.insert_resource(BlockRegistryResource(
        BlockRegistry::vanilla().clone().into(),
    ));
    world.insert_resource(EntityRandom::seeded(seed));
    world
}

/// Ends the turn of every player that did something and sent no input after it, as its
/// next input would. For tests about what an attack, a use or a click does, which send no
/// inputs: call it before the tick. On a server only an input ends a turn.
pub(crate) fn end_turns(server: &mut GameServer) {
    crate::dimension::each_world(server.ecs.world_mut(), |world| {
        let mut players = world.query::<&mut PlayerPackets>();
        for mut packets in players.iter_mut(world) {
            packets.end_turn();
        }
    });
}

/// Far longer than a column takes to load, on a busy machine too.
const LOAD_DEADLINE: Duration = Duration::from_secs(30);

/// Runs `tick` until the columns of all `blocks` are loaded. Columns load on
/// background threads, so this waits for them, not for a number of ticks.
///
/// How many ticks that takes differs from run to run: the time of day is put
/// back afterwards, and a test that compares random outcomes seeds
/// [`crate::entity::EntityRandom`] after this, not before.
///
/// # Panics
/// When a column has not loaded after 30 seconds.
pub(crate) fn tick_until_loaded(
    server: &mut GameServer,
    blocks: &[IVec3],
    mut tick: impl FnMut(&mut GameServer),
) {
    let time = *server.ecs.world().resource::<WorldTime>();
    let deadline = Instant::now() + LOAD_DEADLINE;
    while !blocks
        .iter()
        .all(|&pos| server.ecs.world().block_at(pos).is_some())
    {
        assert!(
            Instant::now() < deadline,
            "the columns of {blocks:?} never loaded"
        );
        tick(server);
        std::thread::sleep(Duration::from_millis(2));
    }
    *server.ecs.world_mut().resource_mut::<WorldTime>() = time;
}

/// Runs `tick` until `player` was sent the columns of all `blocks`, so that it
/// hears what happens in them: a player that joins hears nothing before.
///
/// # Panics
/// When a column was not sent after 30 seconds.
pub(crate) fn tick_until_viewed(
    server: &mut GameServer,
    player: Entity,
    blocks: &[IVec3],
    mut tick: impl FnMut(&mut GameServer),
) {
    let deadline = Instant::now() + LOAD_DEADLINE;
    let views = |world: &World, pos: IVec3| {
        let (x, z) = world_to_chunk_coords(pos.x, pos.z);
        world
            .resource::<ChunkManager>()
            .get_by_coords(x, z)
            .and_then(|chunk| world.get::<ChunkViewers>(chunk))
            .is_some_and(|viewers| viewers.contains(player))
    };
    while !blocks.iter().all(|&pos| views(server.ecs.world(), pos)) {
        assert!(
            Instant::now() < deadline,
            "the player was never sent the columns of {blocks:?}"
        );
        tick(server);
        std::thread::sleep(Duration::from_millis(2));
    }
}
