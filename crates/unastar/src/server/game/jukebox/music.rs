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

use super::Jukebox;
use crate::entity::mob::net::sound::send_to_viewers;

/// The handles count from here, over all those of plugins' sounds (`plugin::manager`),
/// which are 32 bits long.
static NEXT: AtomicU64 = AtomicU64::new(1 << 32);

const fn handle(music: u64) -> ServerSoundHandle {
    ServerSoundHandle {
        server_sound_handle: music,
    }
}

/// Starts the disc of the jukebox at `pos` for whoever sees it; the handle of its music.
pub(super) fn start(world: &World, pos: IVec3, jukebox: &Jukebox) -> Option<u64> {
    let disc = jukebox.record.as_ref()?.item_id();
    let tune = disc.strip_prefix("minecraft:music_disc_")?;
    let music = NEXT.fetch_add(1, Ordering::Relaxed);
    let centre = pos.as_dvec3() + DVec3::splat(0.5);
    let sound = PlaySoundPacket {
        bypass_listener_range_check: true,
        server_sound_handle: Some(handle(music)),
        ..crate::command::exec::play_sound(&format!("record.{tune}"), centre, 1.0, 1.0)
    };
    let started = RecordStartedPacket {
        block_position: BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
        server_sound_handle: handle(music),
    };
    send_to_viewers(world, centre, &McpePacket::from(sound));
    send_to_viewers(world, centre, &McpePacket::from(started));
    Some(music)
}

/// Stops the `music` of the jukebox at `pos`. The packet has seven places for a change,
/// and BDS says it in each.
pub(super) fn stop(world: &World, pos: IVec3, music: u64) {
    let stop = SoundDataEventStop {};
    let packet = ClientboundUpdateSoundDataPacket {
        server_sound_handle: handle(music),
        stop: Stop::Stop(stop.clone()),
        set_volume: SetVolume::Stop(stop.clone()),
        set_pitch: SetPitch::Stop(stop.clone()),
        fade: Fade::Stop(stop.clone()),
        seek_to: SeekTo::Stop(stop.clone()),
        pause: Pause::Stop(stop.clone()),
        resume: Resume::Stop(stop),
    };
    send_to_viewers(world, pos.as_dvec3(), &McpePacket::from(packet));
}
