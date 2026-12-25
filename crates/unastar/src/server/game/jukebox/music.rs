//! What the clients hear of a disc: BDS 1.26.51 starts the sound with a handle and stops
//! it by that (see the parent module).

use std::sync::atomic::{AtomicU64, Ordering};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    ClientboundUpdateSoundDataPacketFade as Fade, ClientboundUpdateSoundDataPacketPause as Pause,
    ClientboundUpdateSoundDataPacketResume as Resume,
    ClientboundUpdateSoundDataPacketSeekTo as SeekTo,
    ClientboundUpdateSoundDataPacketSetPitch as SetPitch,
    ClientboundUpdateSoundDataPacketSetVolume as SetVolume,
    ClientboundUpdateSoundDataPacketStop as Stop, ServerSoundHandle, SoundDataEventStop,
};
use jolyne::valentine::{
    BlockPos, ClientboundUpdateSoundDataPacket, McpePacket, PlaySoundPacket, RecordStartedPacket,
};

use tokio::sync::mpsc::WeakSender;

use super::chunk_entity;
use super::playing::length;
use crate::ecs::TickCounter;
use crate::entity::components::PlayerSession;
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
    listeners: Vec<WeakSender<McpePacket>>,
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
    let sound = McpePacket::from(PlaySoundPacket {
        bypass_listener_range_check: true,
        server_sound_handle: Some(handle(music)),
        ..crate::command::exec::play_sound(&format!("record.{tune}"), centre, 1.0, 1.0)
    });
    let started = McpePacket::from(RecordStartedPacket {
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
            let _ = session.send(sound.clone());
            let _ = session.send(started.clone());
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
    /// Stops it for those who hear it. The packet has seven places for a change, and BDS
    /// says it in each.
    pub fn stop(self) {
        let stop = SoundDataEventStop {};
        let packet = McpePacket::from(ClientboundUpdateSoundDataPacket {
            server_sound_handle: handle(self.handle),
            stop: Stop::Stop(stop.clone()),
            set_volume: SetVolume::Stop(stop.clone()),
            set_pitch: SetPitch::Stop(stop.clone()),
            fade: Fade::Stop(stop.clone()),
            seek_to: SeekTo::Stop(stop.clone()),
            pause: Pause::Stop(stop.clone()),
            resume: Resume::Stop(stop),
        });
        for listener in self.listeners.iter().filter_map(WeakSender::upgrade) {
            let _ = listener.try_send(packet.clone());
        }
    }
}
