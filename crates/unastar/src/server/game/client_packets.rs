//! Client packets BDS 1.26.51 relays to other players or answers on its
//! own, and the ones it ignores.
//!
//! Measured with `tools/bds-sweep/protocol_probe.py` (`relay`, `cache`,
//! `ddui`; fixtures under `crates/bds-extractor/captures/1.26.51/protocol/`):
//!
//! - `Emote` for the sender itself reaches the other players with the
//!   server-side flag (1) added; `EmoteList` reaches them unchanged; neither
//!   is echoed to the sender.
//! - `ClientCacheStatus` says whether the client keeps a blob cache; one that
//!   does is sent chunks by the ids of their blobs ([`BlobCache`]).
//! - `ClientCacheBlobStatus` is answered with a `ClientCacheMissResponse`
//!   holding the missing blobs the server told the client of, in the order
//!   asked for, even when there are none or the client claimed no cache.
//! - `ServerboundDataDrivenScreenClosed` with a close reason BDS does not know
//!   ([`DDUI_CLOSE_REASONS`], any case) is a malformed packet: BDS sends a
//!   terminating `PacketViolationWarning` and closes the connection. A known
//!   reason gets no answer.
//! - `PartyChanged`, `ResourcePacksReadyForValidation`, `ServerboundDataStore`
//!   and `PartyDestinationCookieResponse` get no answer (no packet in any
//!   run); `Interact` mouse-over, leave-vehicle while not riding and NPC-open
//!   on a player get none either.
//!
//! Every relay takes from its sender's budget ([`limits`]) by its size, and
//! has a longest size. A client's `LevelSoundEvent` is not relayed: no capture shows BDS
//! doing it, the server plays the sounds of what it applies itself, and the
//! packet names any sound at any place. What a client asks of the world's
//! settings and permissions is in [`settings`] and [`permissions`].

pub mod limits;
pub mod permissions;
pub mod settings;

use bevy_ecs::prelude::{Entity, World};
use jolyne::valentine::types::{
    EnumsActorEvent, EnumsPacketViolationSeverity, EnumsPacketViolationType,
};
use jolyne::valentine::{
    ActorEventPacket, ClientCacheBlobStatusPacket, ClientCacheMissResponsePacket,
    ClientCacheStatusPacket, EmoteListPacket, EmotePacket, McpePacket, McpePacketName,
    PacketViolationWarningPacket, ServerboundDataDrivenScreenClosedPacket,
};
use valentine::bedrock::codec::BedrockSized;

use super::item_use::{self, ItemUsing, UseKind};
use crate::entity::components::{PlayerSession, RuntimeEntityId};
use crate::entity::player_life::player_viewers;
use crate::server::broadcast::players_seeing;
use crate::world::ecs::BlobCache;

/// The `Emote` flag BDS adds to every emote it relays (server side).
pub const EMOTE_FLAG_SERVER: u8 = 1;

/// Close reasons BDS accepts in `ServerboundDataDrivenScreenClosed`, in any
/// ASCII case (`ProgrammaticClose` is accepted); the first three are the
/// ones its violation message names (2026-11-11 `ddui` run, 15 reasons).
pub const DDUI_CLOSE_REASONS: [&str; 5] = [
    "programmaticclose",
    "programmaticcloseall",
    "clientcanceled",
    "userbusy",
    "invalidform",
];

fn own_runtime_id(world: &World, player: Entity, claimed: u64) -> Option<i64> {
    let runtime_id = world.get::<RuntimeEntityId>(player)?.0;
    (claimed == runtime_id as u64).then_some(runtime_id)
}

fn send_to_viewers(world: &World, player: Entity, packet: McpePacket) {
    for viewer in players_seeing(world, player) {
        if let Some(session) = world.get::<PlayerSession>(viewer) {
            let _ = session.send(packet.clone());
        }
    }
}

/// The longest texts of an emote together, the longest it may last (five
/// minutes) and the most emotes of a list, that are relayed. Ours: an emote
/// names a UUID and two account ids and takes a few seconds, a list a handful
/// of UUIDs.
const MAX_EMOTE_TEXT_BYTES: usize = 256;
const MAX_EMOTE_TICKS: u32 = 6000;
const MAX_LISTED_EMOTES: usize = 64;

/// Relays a player's own emote to the players who see it, with the
/// server-side flag added. Emotes for another actor, without an emote id or
/// over the limits are ignored; an XUID in it is the sender's.
pub fn relay_emote(world: &mut World, player: Entity, emote: &EmotePacket) {
    if own_runtime_id(world, player, emote.actor_runtime_id.actor_runtime_id).is_none() {
        tracing::debug!(?player, "Ignoring Emote for another actor");
        return;
    }
    if emote.emote_id.len() + emote.xuid.len() + emote.platform_id.len() > MAX_EMOTE_TEXT_BYTES
        || uuid::Uuid::try_parse(&emote.emote_id).is_err()
        || emote.emote_length_ticks > MAX_EMOTE_TICKS
    {
        tracing::debug!(?player, "Ignoring a malformed Emote");
        return;
    }
    if !limits::take(world, player, emote.encoded_size()) {
        return;
    }
    let mut relayed = emote.clone();
    relayed.flags |= EMOTE_FLAG_SERVER;
    if !relayed.xuid.is_empty() {
        relayed.xuid = world
            .get::<PlayerSession>(player)
            .and_then(|session| session.xuid.as_deref())
            .unwrap_or_default()
            .into();
    }
    send_to_viewers(world, player, relayed.into());
}

/// Relays a player's own emote list, unchanged, to the players who see it.
pub fn relay_emote_list(world: &mut World, player: Entity, list: &EmoteListPacket) {
    if own_runtime_id(world, player, list.runtimeid.actor_runtime_id).is_none() {
        tracing::debug!(?player, "Ignoring EmoteList for another actor");
        return;
    }
    if list.emotepieceids.len() > MAX_LISTED_EMOTES
        || !limits::take(world, player, list.encoded_size())
    {
        return;
    }
    send_to_viewers(world, player, list.clone().into());
}

/// The bites of an eating or drinking player, for its viewers' particles
/// and sounds. The client says when it bites; that it is eating, and what,
/// is the server's to know: the event is ignored unless the server has the
/// player using up the item in its hand, and it names that item (its network
/// id above 16 bits of data value).
///
/// Every other `ActorEvent` a client sends is ignored. BDS itself sends an
/// eating player no such event (`item_use/testdata/bds-use-items.jsonl`);
/// that it passes a client's on is not measured, and the form of the data is
/// that of public server software.
pub fn relay_eating(world: &mut World, player: Entity, event: &ActorEventPacket) {
    if event.event_id != EnumsActorEvent::Feed
        || own_runtime_id(world, player, event.target_runtime_id.actor_runtime_id).is_none()
    {
        return;
    }
    let Some((slot, stack)) = item_use::held(world, player) else {
        return;
    };
    let Some(item) = stack.item() else {
        return;
    };
    let eating = world
        .get::<ItemUsing>(player)
        .is_some_and(|using| using.slot == slot && using.item == item.id)
        && matches!(
            item_use::use_kind(&stack, world.resource::<super::books::BookItems>()),
            Some(UseKind::Consume(_))
        );
    if !eating || !limits::take(world, player, event.encoded_size()) {
        return;
    }
    let relayed = McpePacket::from(ActorEventPacket {
        target_runtime_id: event.target_runtime_id.clone(),
        event_id: EnumsActorEvent::Feed,
        data: (item.network_id() << 16) | i32::from(stack.damage as u16),
        fire_at_position: None,
    });
    for viewer in player_viewers(world, player) {
        if let Some(session) = world.get::<PlayerSession>(*viewer) {
            let _ = session.send(relayed.clone());
        }
    }
}

/// A client says whether it keeps a blob cache: from then on it is sent
/// chunks by the ids of their blobs, or whole again.
pub fn blob_cache_claimed(world: &mut World, player: Entity, status: &ClientCacheStatusPacket) {
    let Ok(mut player) = world.get_entity_mut(player) else {
        return;
    };
    if !status.iscachesupported {
        player.remove::<BlobCache>();
    } else if !player.contains::<BlobCache>() {
        player.insert(BlobCache::default());
    }
}

/// Blob bytes in one miss response; more go into the next. BDS sent 263 KB in
/// one; a peer drops messages of about 700 KB (see `chunks`).
const MISS_RESPONSE_BYTES: usize = 512 * 1024;

/// Answers a blob status with the blobs the client is missing.
pub fn answer_blob_status(world: &mut World, player: Entity, status: &ClientCacheBlobStatusPacket) {
    let missing = world
        .get_mut::<BlobCache>(player)
        .map_or_else(Vec::new, |mut cache| {
            cache.answered(&status.found_ids, &status.missing_ids)
        });
    let Some(session) = world.get::<PlayerSession>(player) else {
        return;
    };
    let respond = |missing_blobs| {
        let _ = session.send(ClientCacheMissResponsePacket { missing_blobs }.into());
    };
    let (mut packet, mut bytes) = (Vec::new(), 0);
    for blob in missing {
        let len = blob.blob_data.len();
        if bytes > 0 && bytes + len > MISS_RESPONSE_BYTES {
            respond(std::mem::take(&mut packet));
            bytes = 0;
        }
        bytes += len;
        packet.push(blob);
    }
    respond(packet);
}

/// The violation BDS sends for an unknown close reason (without BDS's
/// reader-failure suffix, [`crate::network::violation`]).
pub fn ddui_close_violation(reason: &str) -> PacketViolationWarningPacket {
    let detail = format!(
        "This value is bound to 'DataDrivenScreenClosedReason' and expects one of the following \
         strings: '{}', '{}', '{}', ... ({} others). Found: '{reason}'",
        DDUI_CLOSE_REASONS[0],
        DDUI_CLOSE_REASONS[1],
        DDUI_CLOSE_REASONS[2],
        DDUI_CLOSE_REASONS.len() - 3,
    );
    crate::network::violation::packet_violation(
        EnumsPacketViolationType::Packetmalformed,
        EnumsPacketViolationSeverity::Terminatingconnection,
        McpePacketName::ServerboundDataDrivenScreenClosedPacket as i32,
        Some(&detail),
    )
}

/// A closed data-driven screen: nothing to do for a known reason (unastar
/// opens no such screens); an unknown reason ends the connection as BDS
/// does.
pub fn screen_closed(
    world: &World,
    player: Entity,
    closed: &ServerboundDataDrivenScreenClosedPacket,
) {
    let reason: &str = &closed.close_reason;
    if DDUI_CLOSE_REASONS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(reason))
    {
        return;
    }
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(ddui_close_violation(&closed.close_reason).into());
    }
}

#[cfg(test)]
pub(crate) mod tests;
