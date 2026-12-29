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
//! - A `LevelSoundEvent` of a client's own ends its connection, without a warning
//!   (`open-rows-sound`, three of three; [`throw_out`]).
//! - A bite (`ActorEvent` 57) reaches the others and the player itself, whether it eats or
//!   not; hearts and a death do not (`open-rows`, `open-rows-last`).
//!
//! Every relay takes from its sender's budget ([`limits`]) by its size, and
//! has a longest size. What a client asks of the world's
//! settings and permissions is in [`settings`] and [`permissions`].

pub mod limits;
pub mod permissions;
pub mod screens;
pub mod settings;

use std::time::Instant;

use bevy_ecs::prelude::{Entity, QueryState, World};
use glam::IVec3;
use jolyne::valentine::types::{
    DisconnectPacketMessages, EnumsActorEvent, EnumsConnectionDisconnectFailReason,
    EnumsPacketViolationSeverity, EnumsPacketViolationType,
};
use jolyne::valentine::{
    ActorEventPacket, ClientCacheBlobStatusPacket, ClientCacheMissResponsePacket,
    ClientCacheStatusPacket, EmoteListPacket, EmotePacket, McpePacket, McpePacketName,
    PacketViolationWarningPacket, ServerboundDataDrivenScreenClosedPacket,
};
use valentine::bedrock::codec::BedrockSized;

use super::block_actors;
use super::item_use;
use super::liquids::live::{Change, Repeats, batch_packets};
use super::types::block_network_ids;
use crate::command::exec::kick_player;
use crate::entity::components::{PlayerSession, RuntimeEntityId};
use crate::entity::player_life::send_to_player_and_viewers;
use crate::network::outbound::SharedPacket;
use crate::server::broadcast::players_seeing;
use crate::world::ecs::blob_cache::Late;
use crate::world::ecs::{
    BlobCache, BlockBroadcastEvent, ChunkData, ChunkManager, ChunkNetCache, ChunkViewers,
};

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
    let packet = SharedPacket::new(packet);
    for viewer in players_seeing(world, player) {
        if let Some(session) = world.get::<PlayerSession>(viewer) {
            let _ = session.share(&packet);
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

/// A client says that its player takes a bite. BDS 1.26.51 passes that on to those who see
/// the player and to the player itself, also of one that does not eat, with whatever data
/// the client sent (`open-rows-last`). Here the event names what the player has in its
/// hand (the item's network id above 16 bits of data value, as public server software
/// does it), 0 for nothing: what is bitten is the server's to know. Every other
/// `ActorEvent` a client sends is ignored there and here.
pub fn relay_eating(world: &mut World, player: Entity, event: &ActorEventPacket) {
    if event.event_id != EnumsActorEvent::Feed
        || own_runtime_id(world, player, event.target_runtime_id.actor_runtime_id).is_none()
        || !limits::take(world, player, event.encoded_size())
    {
        return;
    }
    let data = item_use::held(world, player).map_or(0, |(_, stack)| {
        let item = stack.item().map_or(0, |item| item.network_id());
        (item << 16) | i32::from(stack.damage as u16)
    });
    let relayed = McpePacket::from(ActorEventPacket {
        target_runtime_id: event.target_runtime_id.clone(),
        event_id: EnumsActorEvent::Feed,
        data,
        fire_at_position: None,
    });
    send_to_player_and_viewers(world, player, &relayed);
}

/// Ends the session of `player`, which sent what no client may, without a word: BDS
/// 1.26.51's `Disconnect` for it has the reason and no message.
pub fn throw_out(world: &mut World, player: Entity) {
    tracing::debug!(?player, "A client sent what ends its session");
    kick_player(
        world,
        player,
        EnumsConnectionDisconnectFailReason::KickedForExploit,
        DisconnectPacketMessages::default(),
    );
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

/// Answers a blob status with the blobs the client is missing. What does not
/// go out now does in a later tick ([`send_owed_blobs`]).
pub fn answer_blob_status(world: &mut World, player: Entity, status: &ClientCacheBlobStatusPacket) {
    let owes = world
        .get_mut::<BlobCache>(player)
        .is_some_and(|mut cache| cache.answered(&status.found_ids, &status.missing_ids));
    if owes {
        send_owed(world, player);
    } else if let Some(session) = world.get::<PlayerSession>(player) {
        let none = ClientCacheMissResponsePacket {
            missing_blobs: Vec::new(),
        };
        let _ = session.send(none.into());
    }
}

/// System: the blobs clients asked for, and the changes to them, that did not
/// fit their queues before.
pub fn send_owed_blobs(world: &mut World, caches: &mut QueryState<(Entity, &BlobCache)>) {
    let behind: Vec<Entity> = caches
        .iter(world)
        .filter(|(_, cache)| cache.is_behind())
        .map(|(player, _)| player)
        .collect();
    for player in behind {
        send_owed(world, player);
    }
}

/// Send `player` the blobs it is owed, each packet of them followed by what
/// changed in their sub-chunks since they were offered, until its queue has no
/// room for what can wait.
fn send_owed(world: &mut World, player: Entity) {
    while send_changes(world, player) {
        let (Some(cache), Some(session)) = (
            world.get::<BlobCache>(player),
            world.get::<PlayerSession>(player),
        ) else {
            return;
        };
        let Some(room) = session.reserve() else {
            return;
        };
        let missing_blobs = cache.owed(MISS_RESPONSE_BYTES);
        let count = missing_blobs.len();
        if count == 0 {
            return;
        }
        let blobs = ClientCacheMissResponsePacket { missing_blobs };
        room.send(McpePacket::from(blobs).into());
        if let Some(mut cache) = world.get_mut::<BlobCache>(player) {
            cache.sent(count, Instant::now());
        }
    }
}

/// Send `player` what changed in the sub-chunks whose blobs it was just sent.
/// `false` when its queue has no more room before that is done; the next call goes on
/// where this one stopped. What was not sent in time is owed as any changed block is.
fn send_changes(world: &mut World, player: Entity) -> bool {
    while let Some(late) = world
        .get::<BlobCache>(player)
        .and_then(BlobCache::late)
        .cloned()
    {
        let mut packets = changes_since(world, player, &late);
        let Some(session) = world.get::<PlayerSession>(player) else {
            return false;
        };
        let total = packets.len();
        let mut sent = late.sent_of(total);
        let mut unsent = packets.split_off(sent).into_iter();
        while sent < total
            && let Some(room) = session.reserve()
            && let Some(packet) = unsent.next()
        {
            room.send(packet.into());
            sent += 1;
        }
        let over = late.is_over(Instant::now());
        if over {
            unsent.for_each(|packet| session.owe(&packet));
        }
        let done = sent == total || over;
        let Some(mut cache) = world.get_mut::<BlobCache>(player) else {
            return false;
        };
        if !done {
            cache.partly_caught_up(sent, total);
            return false;
        }
        cache.caught_up();
    }
    true
}

/// What `player` is told of the blocks of both layers and the block actors of a sub-chunk
/// that are not as the blob has them, the actors as the senders of their kind tell them.
/// Nothing of a chunk it no longer sees: that comes whole when it sees it again.
fn changes_since(world: &mut World, player: Entity, late: &Late) -> Vec<McpePacket> {
    let [x, y, z] = late.place;
    let seen = |chunk: &Entity| {
        let viewers = world.get::<ChunkViewers>(*chunk);
        viewers.is_some_and(|viewers| viewers.contains(player))
    };
    let Some(chunk) = world
        .get_resource::<ChunkManager>()
        .and_then(|chunks| chunks.get_by_coords(x, z))
        .filter(seen)
    else {
        return Vec::new();
    };
    let Some(data) = world.get::<ChunkData>(chunk) else {
        return Vec::new();
    };
    let unchanged = world
        .get::<ChunkNetCache>(chunk)
        .is_some_and(|encoded| encoded.still_is(&data.inner, y, late.blob.id));
    if unchanged {
        return Vec::new();
    }
    let ids = block_network_ids(world);
    let changes = match data.inner.changes_since(y, ids, &late.blob.data) {
        Ok(changes) => changes,
        Err(error) => {
            tracing::error!(place = ?late.place, %error, "a blob of ours did not decode");
            return Vec::new();
        }
    };
    let blocks: Vec<Change> = changes
        .blocks
        .iter()
        .map(|&(pos, layer, state)| Change {
            pos: IVec3::from_array(pos),
            layer: u32::from(layer),
            state,
            flags: BlockBroadcastEvent::FLAGS,
            sync: None,
        })
        .collect();
    let actors = changes.actors.iter();
    let actors: Vec<IVec3> = actors
        .map(|actor| IVec3::from_array(actor.position()))
        .collect();
    let blocks = batch_packets(&blocks, Repeats::Merged, |state| ids.to_wire(state));
    let mut packets: Vec<McpePacket> = blocks.into_iter().map(|(_, packet)| packet).collect();
    for pos in actors {
        packets.extend(block_actors::shown(world, pos));
    }
    packets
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
        EnumsPacketViolationType::PacketMalformed,
        EnumsPacketViolationSeverity::TerminatingConnection,
        McpePacketName::ServerboundDataDrivenScreenClosedPacket as i32,
        Some(&detail),
    )
}

/// A closed data-driven screen: the plugin that opened it hears of a known
/// reason; an unknown one ends the connection as BDS does.
pub fn screen_closed(
    world: &mut World,
    player: Entity,
    closed: &ServerboundDataDrivenScreenClosedPacket,
) {
    let reason: &str = &closed.close_reason;
    let known = DDUI_CLOSE_REASONS
        .iter()
        .find(|known| known.eq_ignore_ascii_case(reason));
    if let Some(known) = known {
        super::shown::screen_closed(world, player, closed.form_id, known);
        return;
    }
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(ddui_close_violation(&closed.close_reason).into());
    }
}

#[cfg(test)]
pub(crate) mod tests;
