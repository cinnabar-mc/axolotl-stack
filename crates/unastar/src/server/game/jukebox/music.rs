//! What the clients hear of a disc: BDS 1.26.51 starts the sound with a handle and stops
//! it by that (see the parent module).

use std::sync::atomic::{AtomicU64, Ordering};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    ClientboundUpdateSoundDataPacketEvent, EnumsSoundDataEventType, ServerSoundHandle,
    SoundDataEventStop,
};
use jolyne::valentine::{
    BlockPos, ClientboundUpdateSoundDataPacket, PlaySoundPacket, RecordStartedPacket,
};

use super::chunk_entity;
use super::playing::length;
use crate::ecs::TickCounter;
use crate::entity::components::PlayerSession;
use crate::network::outbound::{self, SharedPacket};
use crate::world::ecs::ChunkViewers;

/// The handles count from here, over all those of plugins' sounds (`plugin::manager`),
/// which are 32 bits long.
static NEXT: AtomicU64 = AtomicU64::new(1 << 32);

const fn handle(music: u64) -> ServerSoundHandle {
    ServerSoundHandle {
        server_sound_handle: music,
    }
}

/// A disc that clients hear.
#[derive(Debug)]
pub(super) struct Music {
    handle: u64,
    /// The tick its sound is over in by itself.
    pub ends: u64,
    /// Those who were told of its start. They may see the jukebox no more, or have left:
    /// this keeps no connection open.
    listeners: Vec<outbound::WeakSender>,
}

pub(super) fn now(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |ticks| ticks.current)
}

/// Starts `disc` in the jukebox at `pos` for whoever sees it.
pub(super) fn start(world: &World, pos: IVec3, disc: &str) -> Option<Music> {
    let tune = disc.strip_prefix("minecraft:music_disc_")?;
    let music = NEXT.fetch_add(1, Ordering::Relaxed);
    let centre = pos.as_dvec3() + DVec3::splat(0.5);
    let sound = SharedPacket::new(PlaySoundPacket {
        bypass_listener_range_check: true,
        server_sound_handle: Some(handle(music)),
        ..crate::command::exec::play_sound(&format!("record.{tune}"), centre, 1.0, 1.0)
    });
    let started = SharedPacket::new(RecordStartedPacket {
        block_position: BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
        server_sound_handle: handle(music),
    });
    let viewers = chunk_entity(world, pos).and_then(|chunk| world.get::<ChunkViewers>(chunk));
    let mut listeners = Vec::new();
    for viewer in viewers.into_iter().flat_map(ChunkViewers::iter) {
        if let Some(session) = world.get::<PlayerSession>(viewer) {
            let _ = session.share(&sound);
            let _ = session.share(&started);
            listeners.push(session.outbound_tx.downgrade());
        }
    }
    Some(Music {
        handle: music,
        ends: now(world) + length(disc).unwrap_or(0),
        listeners,
    })
}

impl Music {
    /// Stops it for those who hear it.
    pub fn stop(self) {
        let packet = SharedPacket::new(ClientboundUpdateSoundDataPacket {
            server_sound_handle: handle(self.handle),
            event: ClientboundUpdateSoundDataPacketEvent::Stop(SoundDataEventStop {
                type_: EnumsSoundDataEventType::Stop,
            }),
        });
        for listener in self
            .listeners
            .iter()
            .filter_map(outbound::WeakSender::upgrade)
        {
            let _ = listener.try_send((&packet).into());
        }
    }
}
