//! Chunk request domain system.
//!
//! Processes SubchunkRequest and RequestChunkRadius packets.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::Instant;

use bevy_ecs::prelude::*;
use tracing::{debug, trace};

use super::packet_queues::{ChunkAction, ChunkPacketQueue};
use super::types::ServerConfigResource;
use crate::entity::components::{ChunkRadius, PlayerSession};
use crate::world::Chunk;
use crate::world::ecs::streaming::ENTRY_OVERHEAD;
use crate::world::ecs::{
    Blob, BlobCache, ChunkData, ChunkLoader, ChunkManager, ChunkNetCache, ChunkViewers,
    ColumnLoads, EncodedColumn, SendWindow, StreamStats,
};
use jolyne::valentine::types::{
    EnumsSubChunkPacketPayloadHeightMapDataType, EnumsSubChunkPacketPayloadSubChunkRequestResult,
    SubChunkPacketPayloadHeightmapData, SubChunkPacketPayloadHeightmapDataRenderHeightMapType,
    SubChunkPacketPayloadSubChunkPacketData, SubChunkPacketPayloadSubChunkPosOffset, SubChunkPos,
};
use jolyne::valentine::{
    ChunkRadiusUpdatedPacket, McpePacket, SubChunkPacket, SubChunkRequestPacket,
};

/// Sub-chunk payload bytes per `SubChunk` packet. A request naming many
/// columns is answered in several packets (same center, entries in request
/// order) so no packet nears the RakNet reassembly limit (512 split parts,
/// about 700 KB), past which a peer drops the message and the ordered channel
/// stalls.
const SUBCHUNK_ANSWER_BYTES: usize = 128 * 1024;

/// Entries per `SubChunk` packet. An entry takes about 800 bytes in memory
/// until its packet is encoded, whether or not it carries a payload.
const SUBCHUNK_ANSWER_ENTRIES: usize = 1024;

/// The most first answers one player gets in a tick (the rest waits) and,
/// counted apart, the most spare answers (the rest is dropped): repeats of a
/// sub-chunk already named this tick, and refusals outside the view or the
/// world. BDS 1.26.51 answered every entry of the measured floods; where it
/// stops, if it does, is not measured, so the number is ours: over twice the
/// sub-chunks of a full [`SendWindow`] and three times the largest request
/// measured (5000 entries).
const MAX_ANSWERS_PER_TICK: usize = 16 * 1024;
const _: () = assert!(MAX_ANSWERS_PER_TICK >= 2 * SendWindow::MAX * Chunk::SECTIONS);

/// Entries read of every request, also once a player used up its spare
/// answers of the tick. Until then requests are read whole.
const ALWAYS_READ_ENTRIES: usize = 1024;

/// What a request must name to be about the world the player is in.
struct Here {
    dimension: i32,
    /// The sub-chunk heights of the dimension.
    heights: Range<i32>,
}

impl Here {
    fn of(chunks: &ChunkManager) -> Self {
        let build = chunks.build_range();
        Self {
            dimension: chunks.dimension(),
            heights: build.start >> 4..build.end >> 4,
        }
    }
}

/// What one player's requests came to so far this tick.
struct Tally {
    /// The sub-chunks named in the player's view, answered or waiting.
    named: HashSet<[i32; 3]>,
    /// Something of the player's waits, so later requests wait too.
    waits: bool,
    /// The columns something was sent of.
    answered: Vec<(i32, i32)>,
    /// The columns something still waits of.
    waiting: HashSet<(i32, i32)>,
    /// First answers left.
    first_answers: usize,
    /// Answers to repeats and refusals left.
    spare_answers: usize,
}

impl Default for Tally {
    fn default() -> Self {
        Self {
            named: HashSet::new(),
            waits: false,
            answered: Vec::new(),
            waiting: HashSet::new(),
            first_answers: MAX_ANSWERS_PER_TICK,
            spare_answers: MAX_ANSWERS_PER_TICK,
        }
    }
}

impl Tally {
    /// Takes one spare answer, if any is left.
    fn take_spare(&mut self) -> bool {
        let left = self.spare_answers > 0;
        self.spare_answers -= usize::from(left);
        left
    }
}

/// A sub-chunk a request names in the player's view.
struct Wanted {
    offset: SubChunkPacketPayloadSubChunkPosOffset,
    pos: [i32; 3],
    /// Named before in this tick: answered again only if that is possible at
    /// once.
    repeat: bool,
}

impl Wanted {
    fn column(&self) -> (i32, i32) {
        (self.pos[0], self.pos[2])
    }
}

/// ECS system: drain chunk packet queue and process requests.
///
/// Runs in `PacketApplySet`. Parallel with movement and inventory because
/// it writes disjoint components (ChunkRadius, ChunkViewers, ChunkLoader).
#[allow(clippy::too_many_arguments)]
pub fn apply_chunk_requests(
    mut queue: ResMut<ChunkPacketQueue>,
    config: Res<ServerConfigResource>,
    chunk_manager: Res<ChunkManager>,
    mut loads: ResMut<ColumnLoads>,
    stats: Res<StreamStats>,
    sessions: Query<&PlayerSession>,
    mut chunk_radii: Query<&mut ChunkRadius>,
    mut loaders: Query<&mut ChunkLoader>,
    mut chunk_data_q: Query<(&ChunkData, &mut ChunkNetCache)>,
    mut chunk_viewers_q: Query<&mut ChunkViewers>,
    mut blob_caches: Query<&mut BlobCache>,
) {
    let _span = tracing::info_span!("apply_chunk_requests", count = queue.0.len()).entered();
    // Requests that wait (an edited column being encoded again, the player's
    // transport holding its terrain budget, or its outbound queue being full)
    // are retried next tick, before that tick's new ones; once one of a
    // player's requests waits, the later ones wait too, so the player's
    // requests are answered in order.
    //
    // What waits is bounded by what the player can see: sub-chunks outside
    // its view or the world are answered at once, as BDS 1.26.51 answers far
    // columns (sub-chunk flood capture), and a sub-chunk already waiting is
    // not queued twice. The refusals may overtake that player's earlier
    // waiting requests. What one tick costs is bounded by [`Tally`].
    let here = Here::of(&chunk_manager);
    let mut deferred = Vec::new();
    let mut tallies: HashMap<Entity, Tally> = HashMap::new();
    for (entity, action) in queue.0.drain(..) {
        let (mut req, new) = match action {
            ChunkAction::RadiusRequest(req) => {
                handle_chunk_radius_request(entity, &req, &config, &sessions, &mut chunk_radii);
                continue;
            }
            ChunkAction::SubchunkRequest(req) => (req, true),
            ChunkAction::WaitingSubchunks(req) => (req, false),
        };
        // A player that left has nobody to answer.
        if sessions.get(entity).is_err() {
            continue;
        }
        let tally = tallies.entry(entity).or_default();
        let wanted = take_wanted(entity, &here, &mut req, new, tally, &sessions, &mut loaders);
        let rest = if tally.waits {
            first_offsets(&wanted, |_| true)
        } else {
            handle_subchunk_request(
                entity,
                &req,
                &wanted,
                tally,
                config.0.block_network_ids,
                &chunk_manager,
                &mut loads,
                &stats,
                &sessions,
                &mut loaders,
                &mut chunk_data_q,
                &mut chunk_viewers_q,
                &mut blob_caches,
            )
        };
        if !rest.is_empty() {
            tally.waits = true;
            let waiting = rest.iter().map(|offset| absolute(&req.center_pos, offset));
            tally.waiting.extend(waiting.map(|[x, _, z]| (x, z)));
            req.sub_chunk_position_offset_list = rest;
            deferred.push((entity, ChunkAction::WaitingSubchunks(req)));
        }
    }
    queue.0.extend(deferred);
    // A column is acknowledged when nothing of it waits, whichever request asked for it.
    let now = Instant::now();
    for (entity, mut tally) in tallies {
        tally
            .answered
            .retain(|column| !tally.waiting.contains(column));
        if tally.answered.is_empty() {
            continue;
        }
        let Ok(mut loader) = loaders.get_mut(entity) else {
            continue;
        };
        for column in tally.answered {
            if let Some(delay) = loader.window_mut().ack(column, now) {
                stats.acked.record(delay);
            }
        }
    }
}

/// The sub-chunk `offset` names from `center`.
fn absolute(center: &SubChunkPos, offset: &SubChunkPacketPayloadSubChunkPosOffset) -> [i32; 3] {
    [
        center
            .subchunk_position_x
            .saturating_add(i32::from(offset.subchunk_offset_x)),
        center
            .subchunk_position_y
            .saturating_add(i32::from(offset.subchunk_offset_y)),
        center
            .subchunk_position_z
            .saturating_add(i32::from(offset.subchunk_offset_z)),
    ]
}

/// Takes the entries of `req` and returns those in the player's view, with
/// repeats marked. The others are answered at once: columns outside the view
/// with `LevelChunkDoesntExist` (BDS 1.26.51 answers a request 1000 columns
/// away so), heights outside the world with `IndexOutOfBounds`, and all of a
/// request about another dimension with `WrongDimension`: Mojang's protocol
/// notes give it to a request that arrives after its player went elsewhere. A
/// player without a [`ChunkLoader`] sees every column.
///
/// Repeats and refusals past the player's spare answers are dropped, as are
/// refusals its full outbound queue has no room for: they carry no terrain, and
/// nothing would bound how many wait. A first
/// entry in the view is kept, unless it stands past [`ALWAYS_READ_ENTRIES`]
/// in a `new` request of a player whose spare answers are used up: such a
/// request is not read further, which bounds the entries read in a tick by
/// the view and the spare answers, however long a flood's requests are.
fn take_wanted(
    entity: Entity,
    here: &Here,
    req: &mut SubChunkRequestPacket,
    new: bool,
    tally: &mut Tally,
    sessions: &Query<&PlayerSession>,
    loaders: &mut Query<&mut ChunkLoader>,
) -> Vec<Wanted> {
    use EnumsSubChunkPacketPayloadSubChunkRequestResult::{
        IndexOutOfBounds, LevelChunkDoesntExist, WrongDimension,
    };
    let elsewhere = req.dimension_type.value != here.dimension;
    let offsets = std::mem::take(&mut req.sub_chunk_position_offset_list);
    let named = offsets.len();
    let mut read = 0;
    let mut wanted = Vec::new();
    let mut refused = Vec::new();
    let loader = loaders.get(entity).ok();
    for offset in offsets {
        if new && read >= ALWAYS_READ_ENTRIES && tally.spare_answers == 0 {
            break;
        }
        read += 1;
        let pos = absolute(&req.center_pos, &offset);
        let refusal = if elsewhere {
            Some(WrongDimension)
        } else if loader.is_some_and(|loader| !loader.in_view((pos[0], pos[2]))) {
            Some(LevelChunkDoesntExist)
        } else if !here.heights.contains(&pos[1]) {
            Some(IndexOutOfBounds)
        } else {
            None
        };
        if let Some(result) = refusal {
            if tally.take_spare() {
                refused.push(empty_entry(offset, result));
            }
            continue;
        }
        let repeat = !tally.named.insert(pos);
        if !repeat || tally.take_spare() {
            wanted.push(Wanted {
                offset,
                pos,
                repeat,
            });
        }
    }
    if read < named {
        debug!(
            ?entity,
            read, named, "Left the rest of a flooding client's sub-chunk request unread"
        );
    }
    if !refused.is_empty()
        && let Ok(session) = sessions.get(entity)
    {
        if let Ok(mut loader) = loaders.get_mut(entity) {
            loader
                .window_mut()
                .answered(refused.len() * ENTRY_OVERHEAD, Instant::now());
        }
        send_answer(session, req, refused, None);
    }
    wanted
}

/// The offsets of `wanted`'s first entries that `keep` accepts: what a later
/// tick still has to answer.
fn first_offsets(
    wanted: &[Wanted],
    keep: impl Fn(&Wanted) -> bool,
) -> Vec<SubChunkPacketPayloadSubChunkPosOffset> {
    wanted
        .iter()
        .filter(|one| !one.repeat && keep(one))
        .map(|one| one.offset.clone())
        .collect()
}

/// Whether `entries`, sub-chunks around `center`, may be sent by the ids of
/// their blobs, which `cache` then remembers. An answer without terrain names
/// none.
fn by_id(
    center: &SubChunkPos,
    entries: &[SubChunkPacketPayloadSubChunkPacketData],
    cache: &mut BlobCache,
) -> bool {
    let blobs: Vec<(Blob, [i32; 3])> = entries
        .iter()
        .filter_map(|entry| {
            let blob = Blob {
                id: entry.blob_id?,
                data: entry.serialized_sub_chunk.clone()?,
            };
            Some((blob, absolute(center, &entry.sub_chunk_pos_offset)))
        })
        .collect();
    !blobs.is_empty() && cache.offer_sub_chunks(&blobs, Instant::now())
}

/// Sends `entries` as answers to `req`: the terrain itself or, to a client
/// with a blob cache that has room for it, its ids. Returns how many of them, from
/// the first, went out before the player's outbound queue was full.
fn send_answer(
    session: &PlayerSession,
    req: &SubChunkRequestPacket,
    entries: Vec<SubChunkPacketPayloadSubChunkPacketData>,
    mut cache: Option<&mut BlobCache>,
) -> usize {
    let mut sent = 0;
    for mut sub_chunk_data in split_answer(entries) {
        // First of all: the blob cache remembers what it offers as sent.
        let Some(room) = session.reserve() else {
            break;
        };
        sent += sub_chunk_data.len();
        let cache_enabled = cache
            .as_deref_mut()
            .is_some_and(|cache| by_id(&req.center_pos, &sub_chunk_data, cache));
        for entry in &mut sub_chunk_data {
            if !cache_enabled {
                entry.blob_id = None;
            } else if entry.blob_id.is_some() {
                entry.serialized_sub_chunk = Some(bytes::Bytes::new());
            }
        }
        let answer = SubChunkPacket {
            cache_enabled,
            dimension_type: req.dimension_type.clone(),
            center_pos: req.center_pos.clone(),
            sub_chunk_data,
        };
        room.send(McpePacket::from(answer).into());
    }
    sent
}

fn handle_chunk_radius_request(
    entity: Entity,
    req: &jolyne::valentine::RequestChunkRadiusPacket,
    config: &Res<ServerConfigResource>,
    sessions: &Query<&PlayerSession>,
    chunk_radii: &mut Query<&mut ChunkRadius>,
) {
    let radius = granted_chunk_radius(req.chunk_radius, config.0.max_chunk_radius);

    if let Ok(mut chunk_radius) = chunk_radii.get_mut(entity) {
        chunk_radius.0 = radius;
    }

    if let Ok(session) = sessions.get(entity) {
        let _ = session.send(McpePacket::from(ChunkRadiusUpdatedPacket {
            chunk_radius: radius,
        }));
    }
}

/// The server caps the view as it does at join. The packet's `max_chunk_radius`
/// is a hint for client-side chunk generation, independent of view distance.
fn granted_chunk_radius(requested: i32, server_max: i32) -> i32 {
    requested.clamp(1, server_max.max(1))
}

/// Answers the `wanted` sub-chunks of `req` from the columns' shared
/// encodings, column by column in request order, and notes the columns it sent
/// something of in `tally`. Returns the offsets that must wait for a later tick,
/// each sub-chunk once:
///
/// - all of them while a named column is being encoded again after an edit,
///   so an answer never shows a column as it was before an edit the client
///   was already told about;
/// - the columns whose answers no longer fit the terrain bytes the player's
///   transport may hold (see [`SendWindow`]) or the player's first answers of
///   the tick. One request can name megabytes of dense terrain, so it is
///   split between columns rather than answered whole;
/// - the sub-chunks whose packets the player's outbound queue has no room for.
///
/// Repeats are answered in their place, each charged like a first answer,
/// and left out when they don't fit.
#[allow(clippy::too_many_arguments)]
fn handle_subchunk_request(
    entity: Entity,
    req: &SubChunkRequestPacket,
    wanted: &[Wanted],
    tally: &mut Tally,
    block_ids: crate::registry::block::BlockNetworkIds,
    chunk_manager: &ChunkManager,
    loads: &mut ColumnLoads,
    stats: &StreamStats,
    sessions: &Query<&PlayerSession>,
    loaders: &mut Query<&mut ChunkLoader>,
    chunk_data_q: &mut Query<(&ChunkData, &mut ChunkNetCache)>,
    chunk_viewers_q: &mut Query<&mut ChunkViewers>,
    blob_caches: &mut Query<&mut BlobCache>,
) -> Vec<SubChunkPacketPayloadSubChunkPosOffset> {
    if wanted.is_empty() {
        return Vec::new();
    }
    // Nothing is looked up for a queue that takes nothing.
    if sessions
        .get(entity)
        .is_ok_and(|session| !session.has_room())
    {
        return first_offsets(wanted, |_| true);
    }
    let started = Instant::now();
    trace!(
        ?entity,
        origin = ?req.center_pos,
        request_count = wanted.len(),
        "SubChunkRequest received"
    );

    // Every named column, looked up once, in request order, with what its
    // first answers cost.
    let mut columns: HashMap<(i32, i32), Column> = HashMap::new();
    let mut order = Vec::new();
    for one in wanted {
        let target = one.column();
        let column = match columns.entry(target) {
            Entry::Occupied(column) => column.into_mut(),
            Entry::Vacant(slot) => {
                let lookup = match chunk_manager.get_by_coords(target.0, target.1) {
                    None => ColumnLookup::Absent,
                    Some(chunk_entity) => match chunk_data_q.get_mut(chunk_entity) {
                        Ok((data, mut cache)) => match cache.current(
                            target,
                            &data.inner,
                            loads,
                            chunk_manager.runtime(),
                            block_ids,
                            stats,
                        ) {
                            Some(encoded) => ColumnLookup::Ready(encoded),
                            None => return first_offsets(wanted, |_| true),
                        },
                        Err(_) => ColumnLookup::Loading,
                    },
                };
                order.push(target);
                slot.insert(Column {
                    lookup,
                    answers: 0,
                    bytes: 0,
                })
            }
        };
        if !one.repeat {
            column.answers += 1;
            column.bytes += column.lookup.wire_bytes(one.pos[1]);
        }
    }

    // The columns whose terrain fits what the transport may hold, in order.
    let now = Instant::now();
    let mut loader = loaders.get_mut(entity).ok();
    let transport_queued = sessions
        .get(entity)
        .map_or(0, PlayerSession::transport_queued_bytes);
    // Whether answers of `bytes` fit; if so they are charged.
    let mut charge = |bytes: usize| {
        let Some(loader) = loader.as_mut() else {
            return true;
        };
        let fits = loader.window_mut().may_answer(bytes, transport_queued, now);
        if fits {
            loader.window_mut().answered(bytes, now);
        }
        fits
    };
    let mut answering = HashSet::new();
    for target in &order {
        let column = &columns[target];
        if column.answers > tally.first_answers || !charge(column.bytes) {
            break;
        }
        tally.first_answers -= column.answers;
        answering.insert(*target);
    }
    if answering.is_empty() {
        return first_offsets(wanted, |_| true);
    }

    let mut entries = Vec::new();
    for one in wanted {
        let target = one.column();
        if !answering.contains(&target) {
            continue;
        }
        let lookup = &columns[&target].lookup;
        if !one.repeat || charge(lookup.wire_bytes(one.pos[1])) {
            entries.push(lookup.answer(one));
        }
    }

    let offsets = entries.iter().map(|entry| &entry.sub_chunk_pos_offset);
    let places: Vec<[i32; 3]> = offsets
        .map(|offset| absolute(&req.center_pos, offset))
        .collect();
    let sent = sessions.get(entity).map_or(0, |session| {
        let mut cache = blob_caches.get_mut(entity).ok();
        send_answer(session, req, entries, cache.as_deref_mut())
    });
    let (sent, unsent) = places.split_at(sent);
    let served: HashSet<_> = sent.iter().map(|[x, _, z]| (*x, *z)).collect();
    let unsent: HashSet<_> = unsent.iter().collect();

    // Add player as viewer for the chunks it was sent something of.
    for &(cx, cz) in order.iter().filter(|column| served.contains(column)) {
        if let Some(chunk_entity) = chunk_manager.get_by_coords(cx, cz)
            && let Ok(mut viewers) = chunk_viewers_q.get_mut(chunk_entity)
        {
            viewers.insert(entity);
        }
        tally.answered.push((cx, cz));
    }

    stats.answered.record(started.elapsed());
    first_offsets(wanted, |one| {
        !answering.contains(&one.column()) || unsent.contains(&one.pos)
    })
}

/// Groups a request's answers into packets of about
/// [`SUBCHUNK_ANSWER_BYTES`] of payload or [`SUBCHUNK_ANSWER_ENTRIES`]
/// entries, in request order, ending only between columns so each column's
/// answer arrives whole. A run of one column longer than a column is high
/// holds repeats and may be cut.
fn split_answer(
    entries: Vec<SubChunkPacketPayloadSubChunkPacketData>,
) -> Vec<Vec<SubChunkPacketPayloadSubChunkPacketData>> {
    let column_of = |entry: &SubChunkPacketPayloadSubChunkPacketData| {
        (
            entry.sub_chunk_pos_offset.subchunk_offset_x,
            entry.sub_chunk_pos_offset.subchunk_offset_z,
        )
    };
    let mut packets = Vec::new();
    let mut packet = Vec::new();
    let mut packet_bytes = 0;
    // Entries of the current column at the end of the packet.
    let mut run = 0;
    let mut entries = entries.into_iter().peekable();
    while let Some(entry) = entries.next() {
        packet_bytes += entry.serialized_sub_chunk.as_ref().map_or(0, |p| p.len());
        run += 1;
        let column = column_of(&entry);
        packet.push(entry);
        let (last, whole) = match entries.peek() {
            None => (true, true),
            Some(next) => (
                packet_bytes >= SUBCHUNK_ANSWER_BYTES || packet.len() >= SUBCHUNK_ANSWER_ENTRIES,
                column_of(next) != column,
            ),
        };
        if last && (whole || run >= Chunk::SECTIONS) {
            packets.push(std::mem::take(&mut packet));
            packet_bytes = 0;
            run = 0;
        } else if whole {
            run = 0;
        }
    }
    packets
}

/// A requested column and what its first answers come to.
struct Column {
    lookup: ColumnLookup,
    answers: usize,
    /// Estimated bytes on the wire.
    bytes: usize,
}

/// One requested column, looked up once per request.
enum ColumnLookup {
    Absent,
    /// Spawned this tick, its data not applied yet.
    Loading,
    Ready(std::sync::Arc<EncodedColumn>),
}

impl ColumnLookup {
    /// Estimated bytes on the wire of the answer for sub-chunk `sub_y`.
    fn wire_bytes(&self, sub_y: i32) -> usize {
        match self {
            Self::Ready(encoded) => encoded.subchunk_wire_bytes(sub_y),
            Self::Absent | Self::Loading => ENTRY_OVERHEAD,
        }
    }

    /// The answer for `one`, a sub-chunk of this column.
    fn answer(&self, one: &Wanted) -> SubChunkPacketPayloadSubChunkPacketData {
        use EnumsSubChunkPacketPayloadSubChunkRequestResult as Result;
        let offset = one.offset.clone();
        match self {
            // The height was checked before, so the column always has the
            // entry; outside it, the answer is the out-of-range one.
            Self::Ready(encoded) => encoded
                .subchunk_entry(one.pos[1], offset.clone())
                .unwrap_or_else(|| empty_entry(offset, Result::IndexOutOfBounds)),
            Self::Loading => {
                trace!(chunk = ?one.column(), "SubChunkRequest for loading chunk");
                empty_entry(offset, Result::LevelChunkDoesntExist)
            }
            // Not in memory: an empty column.
            Self::Absent => empty_entry(offset, Result::SuccessAllAir),
        }
    }
}

fn empty_entry(
    offset: jolyne::valentine::types::SubChunkPacketPayloadSubChunkPosOffset,
    result: EnumsSubChunkPacketPayloadSubChunkRequestResult,
) -> SubChunkPacketPayloadSubChunkPacketData {
    SubChunkPacketPayloadSubChunkPacketData {
        sub_chunk_pos_offset: offset,
        sub_chunk_request_result: result,
        serialized_sub_chunk: None,
        height_map_data: SubChunkPacketPayloadHeightmapData {
            height_map_type: EnumsSubChunkPacketPayloadHeightMapDataType::AllTooLow,
            subchunk_height_map: None,
            render_height_map_type:
                SubChunkPacketPayloadHeightmapDataRenderHeightMapType::AllTooLow,
            subchunk_render_height_map: None,
        },
        blob_id: None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn chunk_radius_requests_are_clamped() {
        use super::granted_chunk_radius;
        for (requested, server_max, granted) in
            [(8, 12, 8), (64, 12, 12), (0, 12, 1), (-4, 12, 1), (8, 0, 1)]
        {
            assert_eq!(
                granted_chunk_radius(requested, server_max),
                granted,
                "request {requested}, server max {server_max}"
            );
        }
    }

    use super::*;
    use crate::world::chunk::blocks;
    use crate::world::ecs::ChunkManagerWorldExt;
    use crate::world::{WorldConfig, WorldGenerator};
    use bevy_ecs::system::RunSystemOnce;
    use jolyne::stream::transport::SendQueueProbe;
    use jolyne::valentine::McpePacketData;
    use jolyne::valentine::types::DimensionType;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::EnumsSubChunkPacketPayloadSubChunkRequestResult as RequestResult;

    /// Check the first tick after a live request, starting from a published radius of two.
    fn check_live_chunk_radius(request: i32, radius: i32, chunk_x: i32) {
        use crate::entity::components::Position;
        use crate::server::game::{
            GameServer, capture_replay::Replay, test_support::tick_until_viewed,
        };
        use glam::IVec3;
        use jolyne::valentine::RequestChunkRadiusPacket;

        let mut client = Replay::new();
        let player = client.player;
        let edge = IVec3::new(-32, -60, 0);
        tick_until_viewed(
            &mut client.server,
            player,
            &[edge, IVec3::ZERO],
            GameServer::tick,
        );
        client.drain();
        let world = client.world();
        world
            .resource_mut::<ServerConfigResource>()
            .0
            .max_chunk_radius = 255;
        let outer = world
            .resource::<ChunkManager>()
            .get_by_coords(-2, 0)
            .unwrap();
        world.get_mut::<Position>(player).unwrap().0.x += f64::from(chunk_x * 16);
        client.route(
            RequestChunkRadiusPacket {
                chunk_radius: request,
                max_chunk_radius: 28,
            }
            .into(),
        );
        client.tick();

        let packets = client.drain();
        let mut updates = packets.iter().filter(|packet| {
            matches!(
                packet,
                McpePacketData::ChunkRadiusUpdatedPacket(_)
                    | McpePacketData::NetworkChunkPublisherUpdatePacket(_)
            )
        });
        let Some(McpePacketData::ChunkRadiusUpdatedPacket(grant)) = updates.next() else {
            panic!("missing radius grant");
        };
        assert_eq!(grant.chunk_radius, radius);
        let Some(McpePacketData::NetworkChunkPublisherUpdatePacket(view)) = updates.next() else {
            panic!("the new view was not published in the request tick");
        };
        assert_eq!(view.newradiusforview, radius as u32 * 16);
        assert_eq!(view.newpositionforview.x, chunk_x * 16);
        assert!(updates.next().is_none());

        let world = client.world();
        let loader = world.get::<ChunkLoader>(player).unwrap();
        assert_eq!(loader.position(), (chunk_x, 0));
        assert_eq!(loader.radius(), radius);
        assert!(loader.is_loaded(0, 0));
        assert!(!loader.wants((0, 0)));
        let viewers = world.get::<ChunkViewers>(outer).unwrap();
        if radius > 2 {
            assert!(loader.wants((chunk_x + radius, 0)));
            assert!(viewers.contains(player), "the old edge is still in view");
            assert!(loader.is_loaded(-2, 0));
            assert!(!loader.wants((-2, 0)));
        } else {
            assert!(!viewers.contains(player));
            assert!(!loader.is_loaded(-2, 0));
            assert!(!loader.wants((-2, 0)));
        }

        client.tick();
        assert!(
            !client
                .drain()
                .iter()
                .any(|p| matches!(p, McpePacketData::NetworkChunkPublisherUpdatePacket(_)))
        );
    }

    #[test]
    fn live_chunk_radius_grows_without_moving() {
        check_live_chunk_radius(8, 8, 0);
    }

    #[test]
    fn live_chunk_radius_shrinks_without_moving() {
        check_live_chunk_radius(1, 1, 0);
    }

    #[test]
    fn live_chunk_radius_changes_while_crossing_a_chunk_boundary() {
        check_live_chunk_radius(8, 8, 1);
        check_live_chunk_radius(1, 1, 1);
    }

    #[test]
    fn live_chunk_radius_exceeds_the_generation_hint() {
        check_live_chunk_radius(120, 120, 0);
    }

    #[test]
    fn live_chunk_radius_respects_the_server_limit() {
        check_live_chunk_radius(300, 255, 0);
    }

    /// An edited superflat chunk must be served as edited, not as the generator template.
    #[test]
    fn edited_superflat_subchunk_is_served_live() {
        let mut world = World::new();
        world.insert_resource(ChunkManager::new(WorldConfig {
            generator: WorldGenerator::SuperFlat,
            ..WorldConfig::default()
        }));
        world.insert_resource(ServerConfigResource(Default::default()));
        world.init_resource::<ChunkPacketQueue>();
        world.init_resource::<StreamStats>();
        world.init_resource::<ColumnLoads>();
        let chunk = world.get_or_create_chunk(0, 0).unwrap();
        // Replace the grass at y=-61 with stone.
        let edited = {
            let mut data = world.get_mut::<ChunkData>(chunk).unwrap();
            data.inner.set_block(1, -61, 1, *blocks::STONE);
            data.inner
                .encode_subchunk(-4, crate::registry::block::BlockNetworkIds::Hashed)
                .unwrap()
        };

        let (tx, mut rx) = crate::network::outbound::channel(8);
        let player = world
            .spawn(PlayerSession::new(1, "test".into(), None, None, tx))
            .id();
        world.resource_mut::<ChunkPacketQueue>().0.push((
            player,
            ChunkAction::SubchunkRequest(SubChunkRequestPacket {
                dimension_type: DimensionType { value: 0 },
                sub_chunk_position_offset_list: vec![SubChunkPacketPayloadSubChunkPosOffset {
                    subchunk_offset_x: 0,
                    subchunk_offset_y: 0,
                    subchunk_offset_z: 0,
                }],
                center_pos: SubChunkPos {
                    subchunk_position_x: 0,
                    subchunk_position_y: -4,
                    subchunk_position_z: 0,
                },
            }),
        ));
        // The edited chunk is encoded again in the background; the request is
        // answered once that finished, never from the old encoding.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let answer = loop {
            world.run_system_once(apply_chunk_requests).unwrap();
            if let Ok(answer) = rx.try_recv() {
                break answer;
            }
            assert!(std::time::Instant::now() < deadline, "never answered");
            std::thread::sleep(std::time::Duration::from_millis(2));
            world
                .run_system_once(crate::world::ecs::systems::apply_loaded_columns)
                .unwrap();
        };
        let McpePacketData::SubChunkPacket(packet) = answer.data else {
            panic!("expected a SubChunk packet");
        };
        let served = packet.sub_chunk_data[0]
            .serialized_sub_chunk
            .as_ref()
            .expect("non-empty sub-chunk");
        assert_eq!(served.as_ref(), edited.as_slice());
        // The generator template differs, so a template cache would fail this test.
        let template = crate::world::generator::Generator::generate_proto(
            &crate::world::generator::FlatGenerator::BDS,
            crate::world::ChunkPos::new(0, 0),
        );
        assert_ne!(
            template
                .chunk
                .encode_subchunk(-4, crate::registry::block::BlockNetworkIds::Hashed)
                .unwrap(),
            edited
        );
    }

    /// A request for many heavy columns is answered in several packets that
    /// keep request order, each under the size bound plus one column, and
    /// never cut a column in two.
    #[test]
    fn large_answers_split_between_columns() {
        let entry = |x: i8, y: i8, bytes: usize| SubChunkPacketPayloadSubChunkPacketData {
            sub_chunk_pos_offset: SubChunkPacketPayloadSubChunkPosOffset {
                subchunk_offset_x: x,
                subchunk_offset_y: y,
                subchunk_offset_z: 0,
            },
            sub_chunk_request_result: EnumsSubChunkPacketPayloadSubChunkRequestResult::Success,
            serialized_sub_chunk: Some(vec![0u8; bytes].into()),
            height_map_data: Default::default(),
            blob_id: None,
        };
        // 10 columns of 24 sub-chunks of 2 KiB: 48 KiB per column.
        let entries: Vec<_> = (0..10)
            .flat_map(|x| (0..24).map(move |y| entry(x, y, 2048)))
            .collect();
        let order: Vec<_> = entries
            .iter()
            .map(|e| e.sub_chunk_pos_offset.clone())
            .collect();
        let packets = split_answer(entries);
        assert!(packets.len() > 1);
        let column_bytes = 24 * 2048;
        for packet in &packets {
            let bytes: usize = packet
                .iter()
                .map(|e| e.serialized_sub_chunk.as_ref().unwrap().len())
                .sum();
            assert!(bytes < SUBCHUNK_ANSWER_BYTES + column_bytes, "{bytes}");
            assert_eq!(packet.len() % 24, 0, "a column was cut");
        }
        let flattened: Vec<_> = packets
            .into_iter()
            .flatten()
            .map(|e| e.sub_chunk_pos_offset)
            .collect();
        assert_eq!(flattened, order);

        // A small answer stays one packet.
        assert_eq!(
            split_answer(vec![entry(0, 0, 10), entry(1, 0, 10)]).len(),
            1
        );

        // Entries without payload count too, and copies of one column are cut.
        for columns in [100, 1] {
            let entries: Vec<_> = (0..5000)
                .map(|i| entry((i % columns) as i8, 0, 0))
                .collect();
            let packets = split_answer(entries);
            assert_eq!(packets.iter().map(Vec::len).sum::<usize>(), 5000);
            for packet in &packets {
                let most = SUBCHUNK_ANSWER_ENTRIES + Chunk::SECTIONS;
                assert!(packet.len() < most, "{} of {columns} columns", packet.len());
            }
        }
    }

    /// A request naming `entries` sub-chunks around sub-chunk `center`, in
    /// the flood order of the BDS capture (`scripts/subchunk-flood.txt`):
    /// columns -8..7 in x, then z, then the next sub-chunk up.
    fn flood(center: [i32; 3], entries: u32) -> SubChunkRequestPacket {
        SubChunkRequestPacket {
            dimension_type: DimensionType { value: 0 },
            center_pos: SubChunkPos {
                subchunk_position_x: center[0],
                subchunk_position_y: center[1],
                subchunk_position_z: center[2],
            },
            sub_chunk_position_offset_list: (0..entries)
                .map(|i| SubChunkPacketPayloadSubChunkPosOffset {
                    subchunk_offset_x: (i % 16) as i8 - 8,
                    subchunk_offset_y: ((i / 256) % 128) as i8,
                    subchunk_offset_z: ((i / 16) % 16) as i8 - 8,
                })
                .collect(),
        }
    }

    fn positions(req: &SubChunkRequestPacket) -> Vec<[i32; 3]> {
        req.sub_chunk_position_offset_list
            .iter()
            .map(|offset| absolute(&req.center_pos, offset))
            .collect()
    }

    /// One player at column (0, 0) of a world with nothing loaded, whose
    /// transport reports `queued` bytes.
    struct Flooded {
        world: World,
        player: Entity,
        rx: crate::network::outbound::Receiver,
        queued: Arc<AtomicUsize>,
    }

    impl Flooded {
        fn new(radius: i32) -> Self {
            Self::with_queue(radius, 1 << 16)
        }

        /// With an outbound queue of `packets`.
        fn with_queue(radius: i32, packets: usize) -> Self {
            let mut world = World::new();
            world.insert_resource(ChunkManager::new(WorldConfig::void_spawn_platform(1)));
            world.insert_resource(ServerConfigResource(Default::default()));
            world.init_resource::<ChunkPacketQueue>();
            world.init_resource::<StreamStats>();
            world.init_resource::<ColumnLoads>();
            let (tx, rx) = crate::network::outbound::channel(packets);
            let queued = Arc::new(AtomicUsize::new(0));
            let probe = Arc::clone(&queued);
            let mut session = PlayerSession::new(1, "flood".into(), None, None, tx);
            session.set_send_queue(SendQueueProbe::new(move || probe.load(Ordering::Relaxed)));
            let player = world.spawn((session, ChunkLoader::new(radius))).id();
            Self {
                world,
                player,
                rx,
                queued,
            }
        }

        /// The transport holds all the terrain it may (or nothing).
        fn stall(&mut self, stalled: bool) {
            let bytes = if stalled { SendWindow::BYTE_BUDGET } else { 0 };
            self.queued.store(bytes, Ordering::Relaxed);
        }

        fn ask(&mut self, requests: impl IntoIterator<Item = SubChunkRequestPacket>) {
            let player = self.player;
            self.world.resource_mut::<ChunkPacketQueue>().0.extend(
                requests
                    .into_iter()
                    .map(|req| (player, ChunkAction::SubchunkRequest(req))),
            );
        }

        /// One tick; returns what it answered.
        fn tick(&mut self) -> Vec<([i32; 3], RequestResult)> {
            self.world.run_system_once(apply_chunk_requests).unwrap();
            let mut answers = Vec::new();
            while let Ok(packet) = self.rx.try_recv() {
                let McpePacketData::SubChunkPacket(answer) = packet.data else {
                    panic!("only sub-chunk answers are sent");
                };
                let entries = answer.sub_chunk_data.len();
                assert!(
                    entries < SUBCHUNK_ANSWER_ENTRIES + Chunk::SECTIONS,
                    "{entries} entries in one packet"
                );
                answers.extend(answer.sub_chunk_data.iter().map(|entry| {
                    (
                        absolute(&answer.center_pos, &entry.sub_chunk_pos_offset),
                        entry.sub_chunk_request_result,
                    )
                }));
            }
            answers
        }

        /// The sub-chunks waiting for a later tick.
        fn waiting(&self) -> Vec<[i32; 3]> {
            let queue = &self.world.resource::<ChunkPacketQueue>().0;
            queue
                .iter()
                .flat_map(|(_, action)| match action {
                    ChunkAction::WaitingSubchunks(req) => positions(req),
                    _ => panic!("a request was left unprocessed"),
                })
                .collect()
        }

        /// Ticks until nothing waits; returns what was answered.
        fn settle(&mut self) -> Vec<([i32; 3], RequestResult)> {
            let deadline = Instant::now() + std::time::Duration::from_secs(30);
            let mut answers = self.tick();
            while !self.waiting().is_empty() {
                assert!(Instant::now() < deadline, "requests wait forever");
                std::thread::sleep(std::time::Duration::from_millis(5));
                answers.extend(self.tick());
            }
            answers
        }
    }

    /// The floods of the BDS capture (copies of 256 columns around the
    /// player, requests 1000 columns away, one request of 5000) while the
    /// player's transport is full: what is outside the view is refused at
    /// once, every sub-chunk in it waits, once, and no entry is lost. When
    /// the transport drains, each is answered.
    #[test]
    fn a_flooding_client_is_answered_and_its_queue_stays_within_its_view() {
        let mut client = Flooded::new(4);
        client.stall(true);
        let mut requests = vec![flood([0, -4, 0], 256); 20];
        requests.extend(vec![flood([1000, -4, 1000], 1024); 4]);
        requests.push(flood([0, -4, 0], 5000));
        let named: Vec<[i32; 3]> = requests.iter().flat_map(positions).collect();
        let seen: Vec<_> = named
            .iter()
            .copied()
            .filter(|[x, _, z]| ChunkLoader::is_in_view_range(*x, *z, 4))
            .collect();
        let in_view: HashSet<_> = seen.iter().copied().collect();
        let deduped = seen.len() - in_view.len();
        assert!(!in_view.is_empty() && deduped > 0);

        client.ask(requests);
        let refused = client.tick();
        assert!(
            refused
                .iter()
                .all(|(_, result)| *result == RequestResult::LevelChunkDoesntExist)
        );
        let waiting = client.waiting();
        assert_eq!(waiting.len(), in_view.len(), "each waits once");
        assert_eq!(waiting.iter().copied().collect::<HashSet<_>>(), in_view);
        assert_eq!(refused.len() + waiting.len() + deduped, named.len());

        client.stall(false);
        let answered = client.settle();
        assert_eq!(answered.len(), in_view.len(), "each is answered once");
        let answered: HashSet<_> = answered.into_iter().map(|(pos, _)| pos).collect();
        assert_eq!(answered, in_view);
    }

    /// Sub-chunks already waiting for a player are not queued again, from
    /// whatever centre they are named.
    #[test]
    fn a_waiting_sub_chunk_is_queued_once() {
        let mut client = Flooded::new(4);
        client.stall(true);
        client.ask([flood([0, -4, 0], 256)]);
        client.tick();
        let waiting = client.waiting();
        assert!(!waiting.is_empty());
        for center in [[0, -4, 0], [1, -4, 0], [0, -4, 1]] {
            client.ask([flood(center, 256)]);
            client.tick();
            assert_eq!(client.waiting(), waiting, "{center:?}");
        }
    }

    /// With room, every entry is answered, copies too, as BDS answers the
    /// measured floods.
    #[test]
    fn every_copy_is_answered_while_there_is_room() {
        for requests in [
            vec![flood([0, -4, 0], 256); 20],
            vec![flood([0, -4, 0], 5000)],
        ] {
            let named: usize = requests.iter().map(|req| positions(req).len()).sum();
            let mut client = Flooded::new(4);
            client.ask(requests);
            assert_eq!(client.tick().len(), named);
            assert!(client.waiting().is_empty());
        }
    }

    /// However many entries a request names, in the view or outside it, a
    /// tick answers a bounded number, and the player's other request is
    /// still answered.
    #[test]
    fn one_request_cannot_ask_for_more_than_a_tick_answers() {
        for center in [[0, -4, 0], [1000, -4, 1000], [0, 1000, 0]] {
            let mut huge = flood(center, 1);
            huge.sub_chunk_position_offset_list =
                vec![SubChunkPacketPayloadSubChunkPosOffset::default(); 1 << 17];
            let honest = flood([0, -4, 0], ALWAYS_READ_ENTRIES as u32);
            let owed: HashSet<_> = positions(&honest)
                .into_iter()
                .filter(|[x, _, z]| ChunkLoader::is_in_view_range(*x, *z, 4))
                .collect();
            let mut client = Flooded::new(4);
            client.ask([huge, honest]);
            let answers = client.settle();
            assert!(
                answers.len() <= MAX_ANSWERS_PER_TICK + ALWAYS_READ_ENTRIES,
                "{} answers for {center:?}",
                answers.len()
            );
            let answered: HashSet<_> = answers.into_iter().map(|(pos, _)| pos).collect();
            assert!(owed.is_subset(&answered), "{center:?}");
        }
    }

    /// Every copy of a sub-chunk with terrain is charged against the byte
    /// budget, not its column once.
    #[test]
    fn copies_of_terrain_stay_within_the_byte_budget() {
        let mut client = Flooded::new(4);
        // Noise of four blocks: about 1 KiB that does not compress.
        let palette = [
            *blocks::STONE,
            *blocks::DIRT,
            *blocks::SAND,
            *blocks::GRAVEL,
        ];
        let mut noise = 1u32;
        let mut chunk = crate::world::Chunk::new(0, 0);
        for x in 0..16 {
            for y in -64..-48 {
                for z in 0..16 {
                    noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    chunk.set_block(x, y, z, palette[(noise >> 30) as usize]);
                }
            }
        }
        let ids = client
            .world
            .resource::<ServerConfigResource>()
            .0
            .block_network_ids;
        let encoded = Arc::new(EncodedColumn::encode(&chunk, ids));
        let cost = encoded.subchunk_wire_bytes(-4);
        assert!(cost > 512, "{cost}");
        let chunk = client
            .world
            .spawn((ChunkData::new(chunk), ChunkNetCache::new(encoded)))
            .id();
        client
            .world
            .resource_mut::<ChunkManager>()
            .insert(crate::world::ecs::ChunkPosition::new(0, 0), chunk);

        let mut copies = flood([0, -4, 0], 1);
        copies.sub_chunk_position_offset_list =
            vec![SubChunkPacketPayloadSubChunkPosOffset::default(); MAX_ANSWERS_PER_TICK];
        client.ask([copies]);
        let answers = client.tick();
        assert_eq!(answers.len(), SendWindow::BYTE_BUDGET / cost);
        assert!(
            answers
                .iter()
                .all(|(_, result)| *result == RequestResult::Success)
        );
        assert!(client.waiting().is_empty(), "the copies are not queued");
    }

    /// Heights outside the world are answered at once, so naming them does
    /// not fill the queue of a player whose terrain waits.
    #[test]
    fn heights_outside_the_world_are_answered_at_once() {
        let mut client = Flooded::new(4);
        client.stall(true);
        let requests: Vec<_> = [-1_000_000, -100, -8, 20, 300, i32::MAX - 200]
            .map(|y| flood([0, y, 0], 1024))
            .into();
        let named: Vec<[i32; 3]> = requests.iter().flat_map(positions).collect();
        client.ask(requests);
        let answers = client.tick();
        assert_eq!(answers.len(), named.len());
        assert!(client.waiting().is_empty());
        for ([x, y, z], result) in answers {
            let expected = if ChunkLoader::is_in_view_range(x, z, 4) {
                RequestResult::IndexOutOfBounds
            } else {
                RequestResult::LevelChunkDoesntExist
            };
            assert_eq!(result, expected, "({x}, {y}, {z})");
        }
    }

    /// What is asked about a dimension the player is not in is refused as
    /// that, whatever it names, and waits for nothing.
    #[test]
    fn requests_about_another_dimension_are_refused_whole() {
        let mut client = Flooded::new(4);
        client.stall(true);
        let mut request = flood([0, -4, 0], 1024);
        for dimension in [1, 2, -1, i32::MAX] {
            request.dimension_type.value = dimension;
            client.ask([request.clone()]);
            let answers = client.tick();
            assert_eq!(answers.len(), 1024, "{dimension}");
            assert!(
                answers
                    .iter()
                    .all(|(_, result)| *result == RequestResult::WrongDimension),
                "{dimension}"
            );
            assert!(client.waiting().is_empty(), "{dimension}");
        }
        request.dimension_type.value = 0;
        client.ask([request]);
        client.tick();
        assert!(!client.waiting().is_empty(), "its own dimension's terrain");
    }

    /// Columns at distances whose square wraps or overflows an `i32` are far
    /// away, not in view.
    #[test]
    fn columns_at_any_distance_are_refused() {
        let mut client = Flooded::new(4);
        client.stall(true);
        for center in [
            [46_360, -4, 0],
            [65_536, -4, 0],
            [0, -4, -65_536],
            [i32::MAX, -4, i32::MIN],
        ] {
            client.ask([flood(center, 256)]);
            let answers = client.tick();
            assert_eq!(answers.len(), 256, "{center:?}");
            assert!(
                answers
                    .iter()
                    .all(|(_, result)| *result == RequestResult::LevelChunkDoesntExist),
                "{center:?}"
            );
            assert!(client.waiting().is_empty(), "{center:?}");
        }
    }

    /// A client that asks for a whole radius-32 view at once, more than a
    /// tick answers, gets every sub-chunk of it, once.
    #[test]
    fn a_large_view_is_answered_whole_over_several_ticks() {
        let radius = 32;
        let mut client = Flooded::new(radius);
        let mut view = HashSet::new();
        for x in -radius..=radius {
            let mut row = flood([0, -4, 0], 0);
            for z in (-radius..=radius).filter(|z| ChunkLoader::is_in_view_range(x, *z, radius)) {
                for y in 0..Chunk::SECTIONS as i32 {
                    row.sub_chunk_position_offset_list.push(
                        SubChunkPacketPayloadSubChunkPosOffset {
                            subchunk_offset_x: x as i8,
                            subchunk_offset_y: y as i8,
                            subchunk_offset_z: z as i8,
                        },
                    );
                }
            }
            view.extend(positions(&row));
            client.ask([row]);
        }
        assert!(view.len() > 4 * MAX_ANSWERS_PER_TICK);
        let answers = client.settle();
        assert_eq!(answers.len(), view.len(), "each is answered once");
        assert!(
            answers
                .iter()
                .all(|(_, result)| *result == RequestResult::SuccessAllAir)
        );
        let answered: HashSet<_> = answers.into_iter().map(|(pos, _)| pos).collect();
        assert_eq!(answered, view);
    }
    /// An answer the player's outbound queue has no room for was not given: its sub-chunks
    /// wait and their column is not acknowledged, until there is room. With room for one
    /// packet a tick, an answer of two gets there as well.
    #[test]
    fn answers_a_full_queue_refused_are_given_later() {
        let mut client = Flooded::with_queue(4, 1);
        let request = flood([0, -4, 0], 5000);
        let in_view: HashSet<_> = positions(&request)
            .into_iter()
            .filter(|[x, _, z]| ChunkLoader::is_in_view_range(*x, *z, 4))
            .collect();
        assert!(in_view.len() > SUBCHUNK_ANSWER_ENTRIES, "two packets");
        let player = client.player;
        let in_flight = |client: &mut Flooded| {
            let mut loader = client.world.get_mut::<ChunkLoader>(player).unwrap();
            loader.window_mut().in_flight()
        };
        let mut loader = client.world.get_mut::<ChunkLoader>(player).unwrap();
        loader.window_mut().sent((0, 0), true, Instant::now());
        let session = client.world.get::<PlayerSession>(player).unwrap();
        let filler = ChunkRadiusUpdatedPacket { chunk_radius: 4 };
        assert!(session.send(McpePacket::from(filler)));

        client.ask([request]);
        client.world.run_system_once(apply_chunk_requests).unwrap();
        let waiting = client.waiting();
        assert_eq!(waiting.len(), in_view.len(), "each waits once");
        assert_eq!(waiting.into_iter().collect::<HashSet<_>>(), in_view);
        assert_eq!(in_flight(&mut client), 1, "nothing arrived");

        client.rx.try_recv().expect("the filler");
        let first = client.tick();
        assert!(!first.is_empty() && !client.waiting().is_empty());
        assert_eq!(in_flight(&mut client), 1, "a part of the column waits");
        let mut answered = first;
        answered.extend(client.settle());
        assert_eq!(in_flight(&mut client), 0);
        assert_eq!(answered.len(), in_view.len(), "each is answered once");
        let answered: HashSet<_> = answered.into_iter().map(|(pos, _)| pos).collect();
        assert_eq!(answered, in_view);
    }
    /// A request for the sub-chunks at `heights` of `columns`, one column after the other.
    fn columns(
        columns: impl IntoIterator<Item = (i32, i32)>,
        heights: Range<i32>,
    ) -> SubChunkRequestPacket {
        let mut request = flood([0, 0, 0], 0);
        for (x, z) in columns {
            let offsets = heights
                .clone()
                .map(|y| SubChunkPacketPayloadSubChunkPosOffset {
                    subchunk_offset_x: x as i8,
                    subchunk_offset_y: y as i8,
                    subchunk_offset_z: z as i8,
                });
            request.sub_chunk_position_offset_list.extend(offsets);
        }
        request
    }

    /// A LevelChunk sent on the last grace tick must still have its terrain next tick.
    #[tokio::test]
    async fn returning_viewer_gets_terrain_after_the_last_grace_tick() {
        use crate::entity::components::Player;
        use crate::world::ecs::{ChunkLoadConfig, ChunkPendingUnload, LastPublisherState, systems};

        let mut client = Flooded::with_queue(1, 1);
        let world = &mut client.world;
        world.init_resource::<ChunkLoadConfig>();
        let entity = world.get_or_create_chunk(0, 0).unwrap();
        let ids = world.resource::<ChunkLoadConfig>().block_network_ids;
        let encoded = {
            let mut data = world.get_mut::<ChunkData>(entity).unwrap();
            data.inner.set_block(1, -61, 1, *blocks::STONE);
            EncodedColumn::encode(&data.inner, ids)
        };
        world.entity_mut(entity).insert((
            ChunkNetCache::new(Arc::new(encoded)),
            ChunkPendingUnload::new(2),
        ));
        world
            .run_system_cached(systems::schedule_chunk_unloads)
            .unwrap();
        let mut loader = ChunkLoader::new_at(1, (0, 0));
        for x in -1..=1 {
            for z in -1..=1 {
                if (x, z) != (0, 0) {
                    loader.mark_loaded(x, z);
                }
            }
        }
        world.entity_mut(client.player).insert((
            Player,
            loader,
            LastPublisherState {
                radius: 16,
                ..Default::default()
            },
        ));
        for _ in 0..2 {
            world
                .run_system_cached(systems::flush_pending_viewers)
                .unwrap();
            world
                .run_system_cached(systems::apply_loaded_columns)
                .unwrap();
            world.run_system_cached(systems::stream_chunks).unwrap();
            world
                .run_system_cached(systems::schedule_chunk_unloads)
                .unwrap();
            world
                .run_system_cached(systems::cancel_chunk_unloads)
                .unwrap();
            systems::process_chunk_unloads(world);
        }
        assert_eq!(world.resource::<StreamStats>().reencoded.count(), 1);
        assert!(matches!(
            client.rx.try_recv().unwrap().data,
            McpePacketData::LevelChunkPacket(_)
        ));
        world
            .run_system_cached(systems::flush_pending_viewers)
            .unwrap();
        client.ask([columns([(0, 0)], -4..-3)]);
        assert_eq!(client.tick(), [([0, -4, 0], RequestResult::Success)]);
    }

    /// A column is acknowledged when all that was asked of it is answered, also when its
    /// heights come in two requests and there was only room for the first.
    #[test]
    fn a_column_is_not_acknowledged_while_a_part_of_it_waits() {
        let mut client = Flooded::with_queue(4, 1);
        let player = client.player;
        let window = |client: &mut Flooded| {
            let mut loader = client.world.get_mut::<ChunkLoader>(player).unwrap();
            loader.window_mut().in_flight()
        };
        let mut loader = client.world.get_mut::<ChunkLoader>(player).unwrap();
        loader.window_mut().sent((0, 0), true, Instant::now());
        client.ask([columns([(0, 0)], -4..2), columns([(0, 0)], 2..8)]);
        assert_eq!(client.tick().len(), 6);
        assert_eq!(client.waiting().len(), 6);
        assert_eq!(window(&mut client), 1);
        assert_eq!(client.tick().len(), 6);
        assert!(client.waiting().is_empty());
        assert_eq!(window(&mut client), 0);
    }

    /// The player is a viewer of the columns it was sent something of, not of those that
    /// still wait whole.
    #[test]
    fn a_column_nothing_was_sent_of_has_no_viewer() {
        let mut client = Flooded::with_queue(4, 1);
        let in_view: Vec<(i32, i32)> = (-4..=4)
            .flat_map(|x| (-4..=4).map(move |z| (x, z)))
            .filter(|(x, z)| ChunkLoader::is_in_view_range(*x, *z, 4))
            .collect();
        let mut load = |(x, z): (i32, i32)| {
            let chunk = Chunk::new(x, z);
            let ids = client
                .world
                .resource::<ServerConfigResource>()
                .0
                .block_network_ids;
            let cache = ChunkNetCache::new(Arc::new(EncodedColumn::encode(&chunk, ids)));
            let chunk = (ChunkData::new(chunk), ChunkViewers::default(), cache);
            let chunk = client.world.spawn(chunk).id();
            let position = crate::world::ecs::ChunkPosition::new(x, z);
            let mut chunks = client.world.resource_mut::<ChunkManager>();
            chunks.insert(position, chunk);
            chunk
        };
        let (first, last) = (load(in_view[0]), load(in_view[in_view.len() - 1]));
        client.ask([columns(in_view, -4..20)]);
        let player = client.player;
        let viewed = |client: &Flooded, chunk| {
            let viewers = client.world.get::<ChunkViewers>(chunk).unwrap();
            viewers.contains(player)
        };
        assert!(!client.tick().is_empty() && !client.waiting().is_empty());
        assert_eq!(
            (viewed(&client, first), viewed(&client, last)),
            (true, false)
        );
        client.settle();
        assert!(viewed(&client, last));
    }
}
