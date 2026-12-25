//! A block that becomes a falling block, or a falling block that lands, tells
//! the clients which actor it was: they swap the two in one frame, where a
//! plain block update shows both or neither for a moment.
//!
//! BDS 1.26.51 sends `UpdateBlockSynced` in place of the `UpdateBlock`, and
//! fills the sync fields of the entry when the sub-chunk changed elsewhere in
//! the tick too (`UpdateSubChunkBlocks`): message 1 with the start, ahead of
//! the actor's `AddActor`, 2 with the landing
//! (`testdata/bds-falling-block.json`; 629 of them in the recordings, all of
//! falling blocks). The landing is silent, and the actor is removed three ticks
//! after it, when the client has drawn the block (167 landings of sand and
//! dragon eggs: no sound or event at any, 158 removed after exactly three).

use std::collections::HashMap;

use bevy_ecs::prelude::{Component, Entity, Resource, World};
use glam::IVec3;

use super::Impact;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{FallingBlock, OnGround, PhysicsBody, RuntimeId, Velocity};
use crate::server::game::blocks::{queue_update, store_block};
use crate::server::game::liquids::live::{ActorSync, SyncMessage};
use crate::world::ecs::BlockBroadcastEvent;

/// The blocks that became an actor or were one, since the last block updates
/// went out, each with the state it was left in.
#[derive(Resource, Debug, Default)]
pub struct BlockSyncs(HashMap<IVec3, (u32, ActorSync)>);

impl BlockSyncs {
    /// The actor behind the block at `pos` being `state` now: none when the
    /// block changed again since.
    pub(crate) fn of(&self, pos: IVec3, state: u32) -> Option<ActorSync> {
        self.0
            .get(&pos)
            .filter(|(left, _)| *left == state)
            .map(|(_, sync)| *sync)
    }
}

/// [`write_block`](crate::server::game::blocks::write_block) for a block that
/// became the falling block `actor`, or that it became: sent once, with the
/// tick's batched block updates.
pub(super) fn write_block_synced(
    world: &mut World,
    pos: IVec3,
    state: u32,
    actor: Entity,
    message: SyncMessage,
) {
    let Some(stored) = store_block(world, pos, state, true) else {
        return;
    };
    if stored.layer.is_some() {
        queue_update(world, pos, 1, BlockBroadcastEvent::FLAGS);
    }
    let Some(actor) = world.get::<RuntimeId>(actor).map(|id| id.0) else {
        return;
    };
    world
        .get_resource_or_insert_with(BlockSyncs::default)
        .0
        .insert(pos, (stored.block, ActorSync { actor, message }));
}

/// The falling block `actor` becomes the block `state` at `pos`.
pub(super) fn land(world: &mut World, pos: IVec3, state: u32, actor: Entity) {
    let state = crate::server::game::liquids::soaked_state(world, pos, state);
    write_block_synced(world, pos, state, actor, SyncMessage::BecameBlock);
    crate::server::game::block_update::world_changed(world, pos, true);
    leave_landed(world, actor);
}

/// Ticks a block that landed stays an actor. Its clients keep it one more, as
/// they hear of its going a tick late: three on BDS.
const LANDED_TICKS: u64 = 2;

/// A falling block that is a block again: only its clients still have it, until
/// this tick.
#[derive(Component, Debug)]
pub(super) struct Landed {
    until: u64,
}

fn now(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current)
}

/// The falling block `actor` landed: it neither falls nor shows itself to
/// anybody new, and goes a little later.
fn leave_landed(world: &mut World, actor: Entity) {
    let until = now(world) + LANDED_TICKS;
    world
        .entity_mut(actor)
        .remove::<(FallingBlock, PhysicsBody, Velocity, OnGround, Impact)>()
        .insert(Landed { until });
}

/// Removes the actors whose time after the landing is over.
pub(super) fn remove_landed(world: &mut World) {
    let now = now(world);
    let over: Vec<Entity> = world
        .query::<(Entity, &Landed)>()
        .iter(world)
        .filter(|(_, landed)| landed.until <= now)
        .map(|(actor, _)| actor)
        .collect();
    for actor in over {
        world.despawn(actor);
    }
}

#[cfg(test)]
mod tests {
    use bevy_ecs::system::RunSystemOnce;
    use jolyne::valentine::{
        McpePacket, McpePacketData, UpdateBlockSyncedPacket, UpdateSubChunkBlocksPacket,
    };
    use tokio::sync::mpsc;
    use valentine::bedrock::codec::BedrockCodec;

    use super::super::tests::{run, world};
    use super::*;
    use crate::entity::components::{PlayerSession, Position};
    use crate::registry::BlockRegistry;
    use crate::server::broadcast::{broadcast_block_updates, sync_actor_viewers};
    use crate::server::game::blocks::{set_block, write_block};
    use crate::server::game::types::ServerConfigResource;
    use crate::world::ecs::ChunkViewers;

    #[derive(serde::Deserialize)]
    struct Recording {
        start: String,
        land: String,
        land_among_others: String,
    }

    fn recording() -> Recording {
        serde_json::from_str(include_str!("testdata/bds-falling-block.json")).unwrap()
    }

    /// A recorded packet, behind its varuint id.
    fn decode<T: BedrockCodec<Args = ()>>(hex: &str) -> T {
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect();
        let id = bytes.iter().position(|byte| byte & 0x80 == 0).unwrap() + 1;
        let mut payload = &bytes[id..];
        let packet = T::decode(&mut payload, ()).unwrap();
        assert!(payload.is_empty());
        packet
    }

    /// A world one player sees, and what it is sent.
    fn watched() -> (World, mpsc::Receiver<McpePacket>) {
        let (mut world, chunk) = world();
        world.insert_resource(ServerConfigResource(Default::default()));
        let (tx, rx) = mpsc::channel(256);
        let player = world
            .spawn((
                PlayerSession::new(1, "viewer".into(), None, None, tx),
                Position(glam::DVec3::new(8.5, 65.62, 8.5)),
            ))
            .id();
        let mut viewers = ChunkViewers::default();
        viewers.insert(player);
        world.entity_mut(chunk).insert(viewers);
        (world, rx)
    }

    /// One tick, and what the player was sent in it.
    fn tick(world: &mut World, rx: &mut mpsc::Receiver<McpePacket>) -> Vec<McpePacketData> {
        world
            .resource_mut::<bevy_ecs::message::Messages<BlockBroadcastEvent>>()
            .clear();
        run(world, 1);
        world.run_system_once(broadcast_block_updates).unwrap();
        world.run_system_once(sync_actor_viewers).unwrap();
        std::iter::from_fn(|| rx.try_recv().ok().map(|packet| packet.data)).collect()
    }

    fn dragon_egg() -> u32 {
        BlockRegistry::vanilla()
            .default_state_id_by_name("minecraft:dragon_egg")
            .unwrap()
    }

    /// A dragon egg starts to fall and lands as on BDS: both updates name the
    /// actor, the start a tick before its `AddActor`; no other update shows the
    /// block, nothing sounds, and the actor goes three ticks after the landing.
    #[test]
    fn a_block_that_falls_and_lands_names_its_actor_as_bds_does() {
        let recorded = recording();
        let (mut world, mut rx) = watched();
        world.init_resource::<crate::entity::births::Departures>();
        set_block(&mut world, IVec3::new(8, 63, 8), dragon_egg(), false);
        while rx.try_recv().is_ok() {}

        let sent: Vec<(usize, McpePacketData)> = (0..60)
            .flat_map(|at| {
                crate::entity::births::begin_tick(&mut world);
                tick(&mut world, &mut rx)
                    .into_iter()
                    .map(move |packet| (at, packet))
            })
            .filter(|(_, packet)| {
                !matches!(
                    packet,
                    McpePacketData::MoveActorAbsolutePacket(_)
                        | McpePacketData::SetActorMotionPacket(_)
                )
            })
            .collect();
        // The egg that was set is told again with the first tick's changes.
        let sent = match sent.as_slice() {
            [(_, McpePacketData::UpdateBlockPacket(_)), rest @ ..] => rest,
            rest => rest,
        };
        let [
            (started, McpePacketData::UpdateBlockSyncedPacket(start)),
            (added, McpePacketData::AddActorPacket(actor)),
            (landed, McpePacketData::UpdateBlockSyncedPacket(land)),
            (removed, McpePacketData::RemoveActorPacket(_)),
        ] = sent
        else {
            panic!("{sent:?}");
        };
        assert_eq!(started + 1, *added);
        assert_eq!(removed - landed, 3);
        for (ours, recorded, y) in [(start, &recorded.start, 63), (land, &recorded.land, 61)] {
            let mut bds: UpdateBlockSyncedPacket = decode(recorded);
            assert_eq!(ours.block_position.y, y);
            bds.block_position = ours.block_position.clone();
            bds.unique_actor_id = actor.target_actor_id.actor_unique_id as u64;
            assert_eq!(*ours, bds);
        }
    }

    /// Among other changes of its sub-chunk the landing is an entry of their
    /// batch that names the actor; the other entries name none.
    #[test]
    fn a_landing_among_other_changes_is_named_in_their_batch() {
        let bds: UpdateSubChunkBlocksPacket = decode(&recording().land_among_others);
        let synced = |packet: &UpdateSubChunkBlocksPacket| -> Vec<(u32, u32)> {
            packet
                .blocks_changed
                .blocks_changed_standards
                .iter()
                .filter(|entry| entry.sync_message_entity_unique_id != u64::MAX)
                .map(|entry| (entry.runtime_id, entry.sync_message_message))
                .collect()
        };
        let (mut world, mut rx) = watched();
        set_block(&mut world, IVec3::new(8, 63, 8), dragon_egg(), false);
        let stone = *crate::world::chunk::blocks::STONE;
        let batch = (0..60).find_map(|at| {
            world
                .resource_mut::<bevy_ecs::message::Messages<BlockBroadcastEvent>>()
                .clear();
            run(&mut world, 1);
            // Another block of the sub-chunk changes in every tick, told with the
            // tick's batch as the landing is.
            write_block(&mut world, IVec3::new(at % 16, 62, 0), stone, false);
            world.run_system_once(broadcast_block_updates).unwrap();
            let sent: Vec<McpePacketData> =
                std::iter::from_fn(|| rx.try_recv().ok().map(|packet| packet.data)).collect();
            sent.into_iter().find_map(|packet| match packet {
                McpePacketData::UpdateSubChunkBlocksPacket(batch)
                    if synced(&batch).iter().any(|(_, message)| *message == 2) =>
                {
                    Some(batch)
                }
                _ => None,
            })
        });
        let batch = batch.expect("the egg landed");
        assert!(batch.blocks_changed.blocks_changed_standards.len() > 1);
        assert_eq!(synced(&batch), synced(&bds));
    }
}
