//! The client packets against the BDS 1.26.51 protocol probe fixtures
//! (`crates/bds-extractor/captures/1.26.51/protocol/`, README there): what
//! the other players received, what the sender received, and the timeline
//! showing what BDS did not send.

use super::*;
use crate::entity::components::{Position, SpatialChunk};
use crate::network::outbound;
use crate::registry::BlockRegistry;
use crate::server::broadcast::EntityGrid;
use crate::server::game::capture_replay::{FEET, Replay};
use crate::server::game::packet_queues::{ChunkAction, ChunkPacketQueue};
use crate::server::game::{GameServer, PlayerSpawnData};
use crate::world::ecs::{Blob, ChunkData, ChunkManager, ChunkViewers};
use glam::DVec3;
use jolyne::valentine::types::{DimensionType, EnumsAnimatePacketPayloadAction, SubChunkPos};
use jolyne::valentine::{AnimatePacket, McpePacketData, SubChunkRequestPacket};
use valentine::bedrock::codec::BedrockCodec;

pub(crate) const PROTOCOL: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../bds-extractor/captures/1.26.51/protocol"
);

/// Server packets that arrive whatever the client does: world and actor
/// traffic, clock and chunk updates.
const AMBIENT: [&str; 21] = [
    "ActorEventPacket",
    "AddActorPacket",
    "AddItemActorPacket",
    "CurrentStructureFeaturePacket",
    "LevelChunkPacket",
    "LevelEventPacket",
    "LevelSoundEventPacket",
    "MobArmorEquipmentPacket",
    "MobEquipmentPacket",
    "MoveActorAbsolutePacket",
    "MoveActorDeltaPacket",
    "NetworkChunkPublisherUpdatePacket",
    "NetworkStackLatencyPacket",
    "RemoveActorPacket",
    "SetActorDataPacket",
    "SetActorMotionPacket",
    "SubChunkPacket",
    "SyncWorldClocksPacket",
    "UpdateAttributesPacket",
    "UpdateBlockPacket",
    "UpdateSubChunkBlocksPacket",
];

/// The runs whose guest sent the relay script (two trials).
const RELAY_RUNS: [&str; 2] = ["relay", "relay-first"];

pub(crate) fn read(relative: &str) -> Vec<u8> {
    let path = format!("{PROTOCOL}/{relative}");
    std::fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// A fixture's payload, without its varuint packet ID header.
pub(crate) fn payload(relative: &str) -> Vec<u8> {
    let bytes = read(relative);
    let bytes = bedrock_recordings::upgrade(&bytes).unwrap();
    let header = bytes.iter().position(|byte| byte & 0x80 == 0).unwrap() + 1;
    bytes[header..].to_vec()
}

pub(crate) fn decode<T: BedrockCodec<Args = ()>>(relative: &str) -> T {
    let payload = payload(relative);
    let mut input = payload.as_slice();
    let packet = T::decode(&mut input, ()).unwrap();
    assert!(input.is_empty(), "{relative} has trailing bytes");
    packet
}

pub(crate) fn encode<T: BedrockCodec>(packet: &T) -> Vec<u8> {
    let mut out = Vec::new();
    packet.encode(&mut out).unwrap();
    out
}

/// The fixtures of one packet in a directory, in recording order.
pub(crate) fn files(directory: &str, packet: &str) -> Vec<String> {
    let path = format!("{PROTOCOL}/{directory}");
    let mut found: Vec<String> = std::fs::read_dir(&path)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(&format!("-{packet}.bin")))
        .map(|name| format!("{directory}/{name}"))
        .collect();
    found.sort();
    found
}

/// The recording sequence number of a fixture (`<seq>-<Packet>.bin`).
pub(crate) fn seq(file: &str) -> u64 {
    let name = file.rsplit('/').next().unwrap();
    name.split('-').next().unwrap().parse().unwrap()
}

/// The server packets BDS sent after the client packet `seq`, up to the
/// client's next scripted packet, other than [`AMBIENT`] traffic.
fn answers(run: &str, session: &str, sent: u64) -> Vec<String> {
    let text = String::from_utf8(read(&format!("{run}/{session}/timeline.json"))).unwrap();
    let timeline: Vec<(u64, f64, String, String)> = serde_json::from_str(&text).unwrap();
    timeline
        .into_iter()
        .skip_while(|(seq, ..)| *seq <= sent)
        .take_while(|(_, _, dir, name)| {
            dir == "s2c" || name == "NetworkStackLatencyPacket" || name == "PlayerAuthInputPacket"
        })
        .map(|(_, _, _, name)| name)
        .filter(|name| !AMBIENT.contains(&name.as_str()))
        .collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn player(world: &mut World, runtime_id: i64, x: f64) -> (Entity, outbound::Receiver) {
    let (tx, rx) = outbound::channel(8);
    let position = Position(DVec3::new(x, 64.0, 0.0));
    let entity = world
        .spawn((
            RuntimeEntityId(runtime_id),
            position,
            SpatialChunk::from_position(&position),
            PlayerSession::new(runtime_id as u64, "p".into(), None, None, tx),
        ))
        .id();
    (entity, rx)
}

/// A world with the sender (`runtime_id`) and one other player beside it.
fn pair(runtime_id: u64) -> (World, Entity, outbound::Receiver, outbound::Receiver) {
    let mut world = World::new();
    world.insert_resource(EntityGrid::default());
    let (sender, own) = player(&mut world, runtime_id as i64, 0.5);
    let (_other, other) = player(&mut world, 1000, 2.5);
    (world, sender, own, other)
}

fn sent_payload(packet: &McpePacket) -> Vec<u8> {
    match &packet.data {
        McpePacketData::EmotePacket(p) => encode(p),
        McpePacketData::EmoteListPacket(p) => encode(p),
        McpePacketData::AnimatePacket(p) => encode(p),
        McpePacketData::ClientCacheMissResponsePacket(p) => encode(p),
        McpePacketData::PacketViolationWarningPacket(p) => encode(p),
        other => panic!("unexpected {:?}", other.packet_id()),
    }
}

#[test]
fn emotes_reach_the_other_players_with_the_server_flag_like_bds() {
    for run in RELAY_RUNS {
        let sent = files(&format!("{run}/guest/sent"), "EmotePacket");
        let received = files(&format!("{run}/host"), "EmotePacket");
        assert_eq!(sent.len(), 2, "{run}");
        assert_eq!(
            received.len(),
            sent.len(),
            "{run}: every emote reached the host"
        );
        for (sent, received) in sent.iter().zip(&received) {
            let emote: EmotePacket = decode(sent);
            let (mut world, sender, mut own, mut other) =
                pair(emote.actor_runtime_id.actor_runtime_id);
            relay_emote(&mut world, sender, &emote);
            assert_eq!(
                sent_payload(&other.try_recv().unwrap()),
                payload(received),
                "{received}"
            );
            assert!(own.try_recv().is_err(), "not echoed to the sender");
            assert_eq!(
                answers(run, "guest", seq(sent)),
                Vec::<String>::new(),
                "{sent}"
            );
        }
    }
}

#[test]
fn emote_lists_reach_the_other_players_unchanged_like_bds() {
    for run in RELAY_RUNS {
        let [sent] = &files(&format!("{run}/guest/sent"), "EmoteListPacket")[..] else {
            panic!("{run}: one emote list");
        };
        let [received] = &files(&format!("{run}/host"), "EmoteListPacket")[..] else {
            panic!("{run}: the host got the emote list");
        };
        let list: EmoteListPacket = decode(sent);
        let (mut world, sender, mut own, mut other) = pair(list.runtimeid.actor_runtime_id);
        relay_emote_list(&mut world, sender, &list);
        assert_eq!(sent_payload(&other.try_recv().unwrap()), payload(received));
        assert!(own.try_recv().is_err());
        assert_eq!(answers(run, "guest", seq(sent)), Vec::<String>::new());
    }
}

/// Emotes a client could not have made, or that claim another account, and
/// lists long enough to matter are not passed on; a client that repeats its
/// emote is heard no more than its relays allow, then again once they refill.
#[test]
fn hostile_emotes_are_bounded() {
    let emote = EmotePacket {
        actor_runtime_id: jolyne::valentine::types::ActorRuntimeId {
            actor_runtime_id: 5,
        },
        emote_id: "4c8ae710-df2e-47cd-814d-cc7bf21a3d67".into(),
        xuid: "someone else".into(),
        ..Default::default()
    };
    let (mut world, sender, _own, mut other) = pair(5);
    world.insert_resource(crate::ecs::resources::TickCounter::default());
    relay_emote(&mut world, sender, &emote);
    let McpePacketData::EmotePacket(relayed) = other.try_recv().unwrap().data else {
        panic!("an emote");
    };
    assert_eq!(&*relayed.xuid, "", "the sender has no XUID");

    let changes: [fn(&mut EmotePacket); 4] = [
        |emote| emote.emote_id = "x".repeat(1 << 16).into(),
        |emote| emote.emote_length_ticks = u32::MAX,
        |emote| emote.platform_id = "x".repeat(1 << 16).into(),
        |emote| emote.actor_runtime_id.actor_runtime_id = 1000,
    ];
    for change in changes {
        let mut hostile = emote.clone();
        change(&mut hostile);
        relay_emote(&mut world, sender, &hostile);
        assert!(other.try_recv().is_err());
    }
    let list = EmoteListPacket {
        runtimeid: emote.actor_runtime_id.clone(),
        emotepieceids: vec![uuid::Uuid::nil(); MAX_LISTED_EMOTES + 1],
    };
    relay_emote_list(&mut world, sender, &list);
    assert!(other.try_recv().is_err());

    // One relay is spent above.
    let flood = |world: &mut World, other: &mut outbound::Receiver| {
        (0..10 * limits::RELAY_BURST)
            .filter(|_| {
                relay_emote(world, sender, &emote);
                other.try_recv().is_ok()
            })
            .count() as i64
    };
    assert_eq!(flood(&mut world, &mut other), limits::RELAY_BURST - 1);
    world
        .resource_mut::<crate::ecs::resources::TickCounter>()
        .current += 3;
    assert_eq!(flood(&mut world, &mut other), 3 * limits::RELAY_PER_TICK);
}

#[test]
fn only_client_swings_are_relayed_like_bds() {
    for run in RELAY_RUNS {
        let sent = files(&format!("{run}/guest/sent"), "AnimatePacket");
        let [received] = &files(&format!("{run}/host"), "AnimatePacket")[..] else {
            panic!("{run}: the host got exactly one Animate");
        };
        // swing, wake-up, critical hit, magic critical hit
        assert_eq!(sent.len(), 4, "{run}");
        for file in &sent {
            let animate: AnimatePacket = decode(file);
            let (mut world, sender, mut own, mut other) =
                pair(animate.target_actor_runtime_id.actor_runtime_id);
            crate::server::broadcast::relay_player_swing(&mut world, sender, &animate);
            if animate.action == EnumsAnimatePacketPayloadAction::Swing {
                assert_eq!(sent_payload(&other.try_recv().unwrap()), payload(received));
            } else {
                assert!(other.try_recv().is_err(), "{file}: {:?}", animate.action);
            }
            assert!(own.try_recv().is_err());
            assert_eq!(
                answers(run, "guest", seq(file)),
                Vec::<String>::new(),
                "{file}"
            );
        }
    }
}

#[test]
fn blob_status_gets_an_empty_miss_response_like_bds() {
    for run in [RELAY_RUNS[0], RELAY_RUNS[1], "cache"] {
        let session = if run == "cache" { "host" } else { "guest" };
        let [sent] = &files(
            &format!("{run}/{session}/sent"),
            "ClientCacheBlobStatusPacket",
        )[..] else {
            panic!("{run}: one blob status");
        };
        let [received] = &files(&format!("{run}/{session}"), "ClientCacheMissResponsePacket")[..]
        else {
            panic!("{run}: one miss response");
        };
        assert!(seq(received) > seq(sent));
        let status: ClientCacheBlobStatusPacket = decode(sent);
        let (mut world, sender, mut own, _) = pair(1);
        answer_blob_status(&mut world, sender, &status);
        assert_eq!(sent_payload(&own.try_recv().unwrap()), payload(received));
        assert_eq!(
            answers(run, session, seq(sent)),
            ["ClientCacheMissResponsePacket"]
        );
    }
}

/// BDS named 101 chunks to a client with a cache, which then asked for every
/// blob (`cache-miss`): the ids are ours for the same data, and the answer is
/// BDS's byte for byte. What the client has is not sent again.
#[test]
fn missing_blobs_are_sent_like_bds() {
    let [asked] = &files("cache-miss/host/sent", "ClientCacheBlobStatusPacket")[..] else {
        panic!("one blob status");
    };
    let [answered] = &files("cache-miss/host", "ClientCacheMissResponsePacket")[..] else {
        panic!("one miss response");
    };
    let asked: ClientCacheBlobStatusPacket = decode(asked);
    let bds: ClientCacheMissResponsePacket = decode(answered);
    assert_eq!(bds.missing_blobs.len(), 101);
    let blobs: Vec<Blob> = bds
        .missing_blobs
        .iter()
        .map(|blob| Blob::new(blob.blob_data.clone()))
        .collect();
    for (ours, bds) in blobs.iter().zip(&bds.missing_blobs) {
        assert_eq!(ours.id, bds.blob_id);
    }

    let (mut world, sender, mut own, _) = pair(1);
    let claim = |iscachesupported| ClientCacheStatusPacket { iscachesupported };
    blob_cache_claimed(&mut world, sender, &claim(true));
    let offer = |world: &mut World| {
        let mut cache = world.get_mut::<BlobCache>(sender).unwrap();
        for blob in &blobs {
            assert!(cache.offer(blob, std::time::Instant::now()));
        }
    };
    offer(&mut world);
    // Claiming again forgets nothing.
    blob_cache_claimed(&mut world, sender, &claim(true));
    answer_blob_status(&mut world, sender, &asked);
    assert_eq!(sent_payload(&own.try_recv().unwrap()), payload(answered));
    assert!(own.try_recv().is_err());

    offer(&mut world);
    let status = ClientCacheBlobStatusPacket {
        missing_ids: vec![blobs[3].id, 5],
        found_ids: blobs[..3].iter().map(|blob| blob.id).collect(),
    };
    for left in [vec![blobs[3].id], Vec::new()] {
        answer_blob_status(&mut world, sender, &status);
        let McpePacketData::ClientCacheMissResponsePacket(sent) = own.try_recv().unwrap().data
        else {
            panic!("a miss response");
        };
        let ids: Vec<u64> = sent.missing_blobs.iter().map(|blob| blob.blob_id).collect();
        assert_eq!(ids, left);
    }
    blob_cache_claimed(&mut world, sender, &claim(false));
    assert!(world.get::<BlobCache>(sender).is_none());
}

/// More than a message may carry comes in several.
#[test]
fn many_missing_blobs_are_split_between_packets() {
    let (mut world, sender, mut own, _) = pair(1);
    let blobs: Vec<Blob> = (0..4u8)
        .map(|fill| Blob::new(vec![fill; MISS_RESPONSE_BYTES / 2].into()))
        .collect();
    let claim = ClientCacheStatusPacket {
        iscachesupported: true,
    };
    blob_cache_claimed(&mut world, sender, &claim);
    let mut cache = world.get_mut::<BlobCache>(sender).unwrap();
    for blob in &blobs {
        assert!(cache.offer(blob, std::time::Instant::now()));
    }
    let status = ClientCacheBlobStatusPacket {
        missing_ids: blobs.iter().map(|blob| blob.id).collect(),
        found_ids: Vec::new(),
    };
    answer_blob_status(&mut world, sender, &status);
    let mut sizes = Vec::new();
    while let Ok(packet) = own.try_recv() {
        let McpePacketData::ClientCacheMissResponsePacket(sent) = packet.data else {
            panic!("a miss response");
        };
        sizes.push(sent.missing_blobs.len());
    }
    assert_eq!(sizes, [2, 2]);
}

/// Ticks until `find` finds what it looks for among the packets of `rx`.
fn tick_until<T>(
    server: &mut GameServer,
    rx: &mut outbound::Receiver,
    find: impl Fn(McpePacketData) -> Option<T>,
) -> T {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        while let Ok(packet) = rx.try_recv() {
            if let Some(found) = find(packet.data) {
                return found;
            }
        }
        assert!(std::time::Instant::now() < deadline, "never sent");
        server.tick();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// A client that claims a cache is told the ids of its chunks and sub-chunks;
/// the blobs it then asks for are what a client without one is sent.
#[test]
fn a_client_with_a_cache_is_sent_ids_and_then_what_it_lacks() {
    let mut h = Replay::new();
    let (tx, mut rx) = outbound::channel(1 << 12);
    let player = h
        .server
        .spawn_player(PlayerSpawnData {
            session_id: 8,
            display_name: "Cached".into(),
            xuid: None,
            uuid: Some(uuid::Uuid::from_u128(8).to_string()),
            runtime_id: 8,
            position: FEET + DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT,
            outbound_tx: tx,
            saved_data: None,
            chunk_radius: 1,
        })
        .unwrap();
    let claim = |iscachesupported| ClientCacheStatusPacket { iscachesupported };
    blob_cache_claimed(h.world(), player, &claim(true));
    let missing = |id| ClientCacheBlobStatusPacket {
        missing_ids: vec![id],
        found_ids: Vec::new(),
    };
    let blob = |packet| match packet {
        McpePacketData::ClientCacheMissResponsePacket(sent) => Some(sent.missing_blobs),
        _ => None,
    };

    let column = tick_until(&mut h.server, &mut rx, |packet| match packet {
        McpePacketData::LevelChunkPacket(chunk) => Some(chunk),
        _ => None,
    });
    assert!(column.cache_enabled);
    assert_eq!(column.cache_metadata.len(), 1);
    assert_eq!(&column.serialized_chunk_data[..], [0]);
    let id = column.cache_metadata[0].blob_id;
    answer_blob_status(h.world(), player, &missing(id));
    let sent = tick_until(&mut h.server, &mut rx, blob);
    let (x, z) = (column.chunk_position.x, column.chunk_position.z);
    let world = h.world();
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(x, z)
        .unwrap();
    let whole = world.get::<ChunkData>(chunk).unwrap().inner.encode_biomes();
    assert_eq!((sent.len(), sent[0].blob_id), (1, id));
    assert_eq!(&sent[0].blob_data[..], &whole[..whole.len() - 1]);

    // The sub-chunk with the floor, asked for with and without the cache.
    let request = SubChunkRequestPacket {
        dimension_type: DimensionType { value: 0 },
        center_pos: SubChunkPos {
            subchunk_position_x: 0,
            subchunk_position_y: -4,
            subchunk_position_z: 0,
        },
        sub_chunk_position_offset_list: vec![Default::default()],
    };
    let mut asked = |h: &mut Replay, cached: bool| {
        blob_cache_claimed(h.world(), player, &claim(cached));
        h.world()
            .resource_mut::<ChunkPacketQueue>()
            .0
            .push((player, ChunkAction::SubchunkRequest(request.clone())));
        let answer = tick_until(&mut h.server, &mut rx, |packet| match packet {
            McpePacketData::SubChunkPacket(answer) => Some(answer),
            _ => None,
        });
        assert_eq!(answer.cache_enabled, cached);
        answer.sub_chunk_data[0].clone()
    };
    let plain = asked(&mut h, false);
    let by_id = asked(&mut h, true);
    assert!(plain.blob_id.is_none());
    assert!(by_id.serialized_sub_chunk.unwrap().is_empty());
    assert_eq!(by_id.height_map_data, plain.height_map_data);
    let id = by_id.blob_id.unwrap();
    answer_blob_status(h.world(), player, &missing(id));
    let sent = tick_until(&mut h.server, &mut rx, blob);
    assert_eq!(
        Some(&sent[0].blob_data),
        plain.serialized_sub_chunk.as_ref()
    );
}

/// A block that changes after its sub-chunk was offered and before the client
/// asks for the blob: the client is sent the old terrain and then what became
/// of it, both layers and the block actors.
#[test]
fn what_changed_since_the_offer_follows_the_blob() {
    use crate::server::game::blocks::{set_block, store_layer};
    let (later, breaks, wets, barrel) = (
        IVec3::new(1, -61, 1),
        IVec3::new(1, -61, 0),
        IVec3::new(2, -61, 0),
        IVec3::new(3, -61, 0),
    );
    let mut h = Replay::new();
    let player = h.player;
    let claim = ClientCacheStatusPacket {
        iscachesupported: true,
    };
    blob_cache_claimed(h.world(), player, &claim);
    let state = |name: &str| {
        BlockRegistry::vanilla()
            .default_state_id_by_name(name)
            .unwrap()
    };
    let offer = |world: &mut World| {
        let chunk = world
            .resource::<ChunkManager>()
            .get_by_coords(0, 0)
            .unwrap();
        let ids = block_network_ids(world);
        let chunk = &world.get::<ChunkData>(chunk).unwrap().inner;
        let blob = Blob::new(chunk.encode_subchunk(-4, ids).unwrap().into());
        let id = blob.id;
        let mut cache = world.get_mut::<BlobCache>(player).unwrap();
        assert!(cache.offer_sub_chunks(&[(blob, [0, -4, 0])], Instant::now()));
        id
    };
    let missing = |id| ClientCacheBlobStatusPacket {
        missing_ids: vec![id],
        found_ids: Vec::new(),
    };

    let id = offer(h.world());
    set_block(h.world(), breaks, state("minecraft:air"), false);
    store_layer(h.world(), wets, state("minecraft:water")).unwrap();
    let fields = crate::server::game::block_actors::header("Barrel", barrel);
    crate::server::game::block_actors::write(h.world(), barrel, zuri_nbt::tag::Compound(fields))
        .unwrap();
    h.tick();
    h.drain();
    answer_blob_status(h.world(), player, &missing(id));
    let ids = block_network_ids(h.world());
    let sent = h.drain();
    let [
        McpePacketData::ClientCacheMissResponsePacket(blobs),
        McpePacketData::UpdateSubChunkBlocksPacket(changes),
        McpePacketData::BlockActorDataPacket(actor),
    ] = &sent[..]
    else {
        panic!("the blob, the blocks and the actor: {sent:?}");
    };
    assert_eq!(blobs.missing_blobs[0].blob_id, id);
    let places = |list: &[jolyne::valentine::types::UpdateSubChunkNetworkBlockInfo]| {
        list.iter()
            .map(|block| {
                let pos = &block.pos;
                (IVec3::new(pos.x, pos.y, pos.z), block.runtime_id)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        places(&changes.blocks_changed.blocks_changed_standards),
        [(breaks, ids.to_wire(state("minecraft:air")))]
    );
    assert_eq!(
        places(&changes.blocks_changed.blocks_changed_extras),
        [(wets, ids.to_wire(state("minecraft:water")))]
    );
    let at = &actor.block_position;
    assert_eq!(IVec3::new(at.x, at.y, at.z), barrel);

    // Nothing changed: nothing follows. Only the asked-for terrain does.
    let id = offer(h.world());
    answer_blob_status(h.world(), player, &missing(id));
    assert_eq!(h.drain().len(), 1);

    // A client that had the blob saw the changes in their order.
    let id = offer(h.world());
    set_block(h.world(), later, state("minecraft:dirt"), false);
    h.tick();
    h.drain();
    let found = ClientCacheBlobStatusPacket {
        missing_ids: Vec::new(),
        found_ids: vec![id],
    };
    answer_blob_status(h.world(), player, &found);
    assert_eq!(h.drain().len(), 1);
}

/// A full queue takes no blob: it stays owed and goes out later, once.
#[test]
fn a_blob_that_did_not_fit_the_queue_is_sent_later() {
    use bevy_ecs::system::RunSystemOnce;
    let (mut world, player, _own, _) = pair(1);
    let (tx, mut own) = outbound::channel(1);
    world.get_mut::<PlayerSession>(player).unwrap().outbound_tx = tx;
    let claim = ClientCacheStatusPacket {
        iscachesupported: true,
    };
    blob_cache_claimed(&mut world, player, &claim);
    let blob = Blob::new(vec![7; 100].into());
    let mut cache = world.get_mut::<BlobCache>(player).unwrap();
    assert!(cache.offer(&blob, Instant::now()));
    let filler = || McpePacket::from(claim.clone());
    assert!(world.get::<PlayerSession>(player).unwrap().send(filler()));
    let status = ClientCacheBlobStatusPacket {
        missing_ids: vec![blob.id],
        found_ids: Vec::new(),
    };
    answer_blob_status(&mut world, player, &status);
    world.run_system_once(send_owed_blobs).unwrap();
    assert!(matches!(
        own.try_recv().unwrap().data,
        McpePacketData::ClientCacheStatusPacket(_)
    ));
    assert!(own.try_recv().is_err());

    world.run_system_once(send_owed_blobs).unwrap();
    let McpePacketData::ClientCacheMissResponsePacket(sent) = own.try_recv().unwrap().data else {
        panic!("a miss response");
    };
    assert_eq!(sent.missing_blobs[0].blob_data, blob.data);
    world.run_system_once(send_owed_blobs).unwrap();
    assert!(own.try_recv().is_err());
}

/// Blobs, and what changed since they were offered, take none of the room of what cannot
/// wait. Changes that found no room in time are not lost: they are owed as any block is.
#[test]
fn blobs_leave_room_for_what_cannot_wait() {
    use bevy_ecs::system::RunSystemOnce;
    use outbound::{DEFERRABLE_PACKETS, PACKETS};
    let mut h = Replay::new();
    let player = h.player;
    let world = h.world();
    let claim = ClientCacheStatusPacket {
        iscachesupported: true,
    };
    blob_cache_claimed(world, player, &claim);
    let (tx, mut own) = outbound::channel(PACKETS);
    world.get_mut::<PlayerSession>(player).unwrap().outbound_tx = tx;
    let waiting = |world: &World| {
        let session = world.get::<PlayerSession>(player).unwrap();
        PACKETS - session.outbound_tx.capacity()
    };
    let fill = |world: &World| {
        while waiting(world) < DEFERRABLE_PACKETS {
            let session = world.get::<PlayerSession>(player).unwrap();
            assert!(session.send(McpePacket::from(claim.clone())));
        }
    };
    let mut drain = || -> Vec<McpePacketData> {
        std::iter::from_fn(|| Some(own.try_recv().ok()?.data))
            .filter(|packet| !matches!(packet, McpePacketData::ClientCacheStatusPacket(_)))
            .collect()
    };

    // The blob a client asks for.
    fill(world);
    let blob = Blob::new(vec![7; 100].into());
    let status = ClientCacheBlobStatusPacket {
        missing_ids: vec![blob.id],
        found_ids: Vec::new(),
    };
    let mut cache = world.get_mut::<BlobCache>(player).unwrap();
    assert!(cache.offer(&blob, Instant::now()));
    answer_blob_status(world, player, &status);
    assert_eq!(waiting(world), DEFERRABLE_PACKETS);
    assert!(drain().is_empty());
    world.run_system_once(send_owed_blobs).unwrap();
    assert!(matches!(
        drain().as_slice(),
        [McpePacketData::ClientCacheMissResponsePacket(_)]
    ));

    // What changed under one it was sent so long ago that nobody waits any more.
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .unwrap();
    let ids = block_network_ids(world);
    let data = &world.get::<ChunkData>(chunk).unwrap().inner;
    let blob = Blob::new(data.encode_subchunk(-4, ids).unwrap().into());
    let long_ago = Instant::now().checked_sub(std::time::Duration::from_secs(120));
    let long_ago = long_ago.expect("the machine runs for two minutes");
    let mut cache = world.get_mut::<BlobCache>(player).unwrap();
    assert!(cache.offer_sub_chunks(&[(blob.clone(), [0, -4, 0])], long_ago));
    assert!(cache.answered(&[], &[blob.id]));
    cache.sent(1, long_ago);
    let at = IVec3::new(3, -61, 0);
    let fields = crate::server::game::block_actors::header("Sign", at);
    crate::server::game::block_actors::write(world, at, zuri_nbt::tag::Compound(fields)).unwrap();
    fill(world);
    world.run_system_once(send_owed_blobs).unwrap();
    assert_eq!(waiting(world), DEFERRABLE_PACKETS);
    assert!(!world.get::<BlobCache>(player).unwrap().is_behind());
    assert!(drain().is_empty());
    world
        .run_system_once(crate::server::broadcast::send_owed_blocks)
        .unwrap();
    assert!(drain().iter().any(|packet| matches!(packet,
        McpePacketData::BlockActorDataPacket(actor) if actor.block_position.x == at.x)));
}

/// What a client was told of block actors: their place along x, and their data.
type ToldActors = Vec<(i32, zuri_nbt::NBTTag)>;

/// The client asks for a blob under which an empty chest was placed since; the chest has to
/// wait for room and is filled meanwhile, and the client stops seeing it unless it stays
/// `in_view`. What it is told of the chest once there is room, and what others are told now.
fn told_of_a_chest_filled_under_a_blob(in_view: bool) -> (ToldActors, ToldActors) {
    use bevy_ecs::system::RunSystemOnce;
    use outbound::{DEFERRABLE_PACKETS, PACKETS};
    use zuri_nbt::{NBTTag, tag};

    use crate::server::game::{block_actors, blocks, containers};
    use crate::world::block_entity::NetworkReader;
    let mut h = Replay::new();
    let player = h.player;
    let world = h.world();
    let claim = ClientCacheStatusPacket {
        iscachesupported: true,
    };
    blob_cache_claimed(world, player, &claim);
    let (tx, mut own) = outbound::channel(PACKETS);
    world.get_mut::<PlayerSession>(player).unwrap().outbound_tx = tx;
    let mut told = || -> ToldActors {
        std::iter::from_fn(|| Some(own.try_recv().ok()?.data))
            .filter_map(|packet| match packet {
                McpePacketData::BlockActorDataPacket(actor) => Some(actor),
                _ => None,
            })
            .map(|actor| {
                let data = NBTTag::read(&mut actor.actor_data_tags.0.as_ref(), NetworkReader);
                (actor.block_position.x, data.unwrap())
            })
            .collect()
    };

    // The client is told of the terrain, then somebody places an empty chest.
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .unwrap();
    let ids = block_network_ids(world);
    let data = &world.get::<ChunkData>(chunk).unwrap().inner;
    let blob = Blob::new(data.encode_subchunk(-4, ids).unwrap().into());
    let status = ClientCacheBlobStatusPacket {
        missing_ids: vec![blob.id],
        found_ids: Vec::new(),
    };
    let mut cache = world.get_mut::<BlobCache>(player).unwrap();
    assert!(cache.offer_sub_chunks(&[(blob, [0, -4, 0])], Instant::now()));
    let at = IVec3::new(3, -61, 0);
    let blocks = BlockRegistry::vanilla();
    let chest = blocks.get_by_name("minecraft:chest").unwrap();
    blocks::set_block(world, at, chest.default_state_id, false);
    containers::placed(world, at, None);
    told();

    // It asks for the blob, which takes the last room: the chest waits.
    let session = world.get::<PlayerSession>(player).unwrap();
    for _ in 0..DEFERRABLE_PACKETS - 1 {
        assert!(session.send(McpePacket::from(claim.clone())));
    }
    answer_blob_status(world, player, &status);
    assert!(world.get::<BlobCache>(player).unwrap().is_behind());
    assert_eq!(told(), []);

    let diamonds = crate::item::test_support::stack("minecraft:diamond", 3);
    let mut diamonds = crate::block_entity::item_to_nbt(&diamonds);
    diamonds.0.insert("Slot".into(), block_actors::byte(0));
    let items = tag::List(vec![NBTTag::Compound(diamonds)]);
    let mut full = tag::Compound(block_actors::header("Chest", at));
    full.0.insert("Items".into(), NBTTag::List(items));
    block_actors::write(world, at, full).unwrap();
    containers::reload(world, at);
    if !in_view {
        let mut viewers = world.get_mut::<ChunkViewers>(chunk).unwrap();
        assert!(viewers.remove(player));
    }
    world.run_system_once(send_owed_blobs).unwrap();
    let later = told();
    assert!(!world.get::<BlobCache>(player).unwrap().is_behind());
    assert!(containers::show_state(world, at));
    (later, told())
}

/// The client is told what everybody is told of a chest, not what is in it.
#[test]
fn a_blob_tells_nobody_what_a_chest_holds() {
    let (later, live) = told_of_a_chest_filled_under_a_blob(true);
    assert_eq!(live.len(), 1);
    assert_eq!(later, live);
}

#[test]
fn a_blob_brings_no_news_of_a_chunk_out_of_view() {
    let (later, _) = told_of_a_chest_filled_under_a_blob(false);
    assert_eq!(later, []);
}

/// More changes than a queue takes go out over several ticks, each once.
#[test]
fn many_changes_after_a_blob_are_sent_once_each() {
    use bevy_ecs::system::RunSystemOnce;
    let mut h = Replay::new();
    let player = h.player;
    let world = h.world();
    let claim = ClientCacheStatusPacket {
        iscachesupported: true,
    };
    blob_cache_claimed(world, player, &claim);
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .unwrap();
    let ids = block_network_ids(world);
    let encoded = &world.get::<ChunkData>(chunk).unwrap().inner;
    let blob = Blob::new(encoded.encode_subchunk(-4, ids).unwrap().into());
    let status = ClientCacheBlobStatusPacket {
        missing_ids: vec![blob.id],
        found_ids: Vec::new(),
    };
    let mut cache = world.get_mut::<BlobCache>(player).unwrap();
    assert!(cache.offer_sub_chunks(&[(blob, [0, -4, 0])], Instant::now()));
    let places: Vec<IVec3> = (0..5).map(|x| IVec3::new(x, -61, 0)).collect();
    for &at in &places {
        let fields = crate::server::game::block_actors::header("Barrel", at);
        crate::server::game::block_actors::write(world, at, zuri_nbt::tag::Compound(fields))
            .unwrap();
    }
    let (tx, mut own) = outbound::channel(2);
    world.get_mut::<PlayerSession>(player).unwrap().outbound_tx = tx;
    answer_blob_status(world, player, &status);
    let mut told = Vec::new();
    for _ in 0..5 {
        while let Ok(packet) = own.try_recv() {
            if let McpePacketData::BlockActorDataPacket(actor) = packet.data {
                let at = &actor.block_position;
                told.push(IVec3::new(at.x, at.y, at.z));
            }
        }
        world.run_system_once(send_owed_blobs).unwrap();
    }
    told.sort_by_key(|at| at.x);
    assert_eq!(told, places);
    assert!(!world.get::<BlobCache>(player).unwrap().is_behind());
}

#[test]
fn unknown_screen_close_reasons_end_the_connection_like_bds() {
    let [sent] = &files(
        "relay-refused/guest/sent",
        "ServerboundDataDrivenScreenClosedPacket",
    )[..] else {
        panic!("one refused close");
    };
    let [violation] = &files("relay-refused/guest", "PacketViolationWarningPacket")[..] else {
        panic!("one violation");
    };
    let closed: ServerboundDataDrivenScreenClosedPacket = decode(sent);
    let (mut world, sender, mut own, mut other) = pair(1);
    screen_closed(&mut world, sender, &closed);
    let McpePacket {
        data: McpePacketData::PacketViolationWarningPacket(warning),
        ..
    } = own.try_recv().unwrap()
    else {
        panic!("a violation");
    };
    assert_eq!(
        warning.violation_severity,
        EnumsPacketViolationSeverity::TerminatingConnection
    );
    // The captures are stored without BDS's reader-failure line.
    assert!(!crate::network::violation::has_reader_failure(
        &warning.violation_context
    ));
    assert_eq!(encode(&warning), payload(violation));
    assert!(other.try_recv().is_err());

    // One session per reason: BDS refused exactly the reasons unastar does,
    // with the same violation.
    let text = String::from_utf8(read("ddui/ddui.json")).unwrap();
    let runs: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
    assert_eq!(runs.len(), 15);
    for run in runs {
        let reason = run["reason"].as_str().unwrap();
        let (mut world, sender, mut own, _) = pair(1);
        screen_closed(
            &mut world,
            sender,
            &ServerboundDataDrivenScreenClosedPacket {
                form_id: 7,
                close_reason: reason.into(),
            },
        );
        match run["violation_hex"].as_str() {
            None => assert!(own.try_recv().is_err(), "{reason:?} is accepted"),
            Some(hex) => {
                let bds = unhex(hex);
                let header = bds.iter().position(|byte| byte & 0x80 == 0).unwrap() + 1;
                assert_eq!(
                    sent_payload(&own.try_recv().unwrap()),
                    bds[header..],
                    "{reason:?}"
                );
            }
        }
    }
}

/// Client packets BDS answers with nothing, in both relay runs: the
/// interactions, the party and pack packets, a known screen close reason,
/// and the destination cookie (the data store too, whose packet of 1.26.51 protocol 2259
/// has no form for). unastar routes them to no
/// answer either.
#[test]
fn packets_bds_ignores_get_no_answer() {
    use jolyne::valentine::McpePacketArgs;
    const IGNORED: [&str; 6] = [
        "InteractPacket",
        "PartyChangedPacket",
        "ResourcePacksReadyForValidationPacket",
        "ServerboundDataDrivenScreenClosedPacket",
        "PartyDestinationCookieResponsePacket",
        "BookEditPacket",
    ];
    let mut checked = 0;
    for run in RELAY_RUNS {
        for packet in IGNORED {
            for file in files(&format!("{run}/guest/sent"), packet) {
                assert_eq!(
                    answers(run, "guest", seq(&file)),
                    Vec::<String>::new(),
                    "{file}"
                );
                if packet == "InteractPacket" || packet == "BookEditPacket" {
                    // Routed to the inventory systems (items lane).
                    continue;
                }
                let bytes = read(&file);
                // Recorded in protocol 2193.
                let bytes = bedrock_recordings::upgrade(&bytes).unwrap();
                let mut framed = Vec::with_capacity(bytes.len() + 5);
                valentine::bedrock::codec::VarUInt(bytes.len() as u32)
                    .encode(&mut framed)
                    .unwrap();
                framed.extend_from_slice(&bytes);
                let (_, data) =
                    McpePacketData::decode_inner_bytes(&mut framed.into(), McpePacketArgs).unwrap();
                let (mut world, sender, mut own, mut other) = pair(1);
                GameServer::route_owned_packet(&mut world, sender, 1, McpePacket::from(data));
                assert!(own.try_recv().is_err(), "{file}");
                assert!(other.try_recv().is_err(), "{file}");
                checked += 1;
            }
        }
    }
    // Interact x6, book edits x7 and the rest x5 per run (party changed twice).
    assert!(checked >= 10, "{checked}");
}

/// What ended the sessions of BDS 1.26.51's clients at once ends ours, with the same
/// `Disconnect` and nothing for the others.
#[test]
fn what_no_client_may_send_ends_its_session_like_bds() {
    use jolyne::valentine::{LevelSoundEventPacket, MapCreateLockedCopyPacket};
    let one = |directory: &str, packet: &str| {
        let found = files(directory, packet);
        assert_eq!(found.len(), 1, "{directory}: {packet}");
        found[0].clone()
    };
    let sound: LevelSoundEventPacket =
        decode(&one("open-rows-sound/guest/sent", "LevelSoundEventPacket"));
    let copy: MapCreateLockedCopyPacket = decode(&one(
        "open-rows-map/round0/sent",
        "MapCreateLockedCopyPacket",
    ));
    for (packet, run) in [
        (McpePacket::from(sound), "open-rows-sound/guest"),
        (copy.into(), "open-rows-map/round0"),
    ] {
        let (mut world, sender, mut own, mut other) = pair(1);
        GameServer::route_owned_packet(&mut world, sender, 1, packet);
        let McpePacketData::DisconnectPacket(ours) = own.try_recv().unwrap().data else {
            panic!("{run}: no Disconnect");
        };
        assert_eq!(encode(&ours), payload(&one(run, "DisconnectPacket")));
        assert!(own.try_recv().is_err() && other.try_recv().is_err());
        let kicked = world.get::<crate::command::exec::Kicked>(sender);
        assert!(kicked.is_some(), "{run}");
    }
}

/// What a guest of BDS 1.26.51 sent of its own without an answer has none here.
#[test]
fn a_guests_questions_get_no_answer_like_bds() {
    let sent = "open-rows-no-cheats/guest/sent";
    let mut packets: Vec<McpePacket> = Vec::new();
    for file in files(sent, "SimpleEventPacket") {
        packets.push(decode::<jolyne::valentine::SimpleEventPacket>(&file).into());
    }
    for file in files(sent, "UpdateClientOptionsPacket") {
        packets.push(decode::<jolyne::valentine::UpdateClientOptionsPacket>(&file).into());
    }
    for file in files(sent, "ServerboundPackSettingChangePacket") {
        let packet: jolyne::valentine::ServerboundPackSettingChangePacket = decode(&file);
        packets.push(packet.into());
    }
    for file in files(sent, "SetPlayerInventoryOptionsPacket") {
        let packet: jolyne::valentine::SetPlayerInventoryOptionsPacket = decode(&file);
        packets.push(packet.into());
    }
    for file in files(sent, "PlayerActionPacket") {
        packets.push(decode::<jolyne::valentine::PlayerActionPacket>(&file).into());
    }
    assert_eq!(packets.len(), 13);
    let (mut world, sender, mut own, mut other) = pair(1);
    for packet in packets {
        let id = packet.data.packet_id();
        GameServer::route_owned_packet(&mut world, sender, 1, packet);
        assert!(own.try_recv().is_err(), "{id:?}");
        assert!(other.try_recv().is_err(), "{id:?}");
    }
}

/// The loading screen of a join opens and closes without an answer, and so
/// does whatever a client reports without being asked.
#[test]
fn reports_nobody_asked_for_get_no_answer() {
    use jolyne::valentine::types::EnumsSimpleEventPacketPayloadSubtype as SimpleEvent;
    use jolyne::valentine::types::{
        EnumsModalFormCancelReason, EnumsServerboundLoadingScreenPacketType as Screen,
    };
    use jolyne::valentine::{
        AutomationClientConnectPacket, ClientCameraAimAssistPacket,
        ClientMovementPredictionSyncPacket, ModalFormResponsePacket, ScriptMessagePacket,
        ServerSettingsRequestPacket, ServerboundLoadingScreenPacket,
        ServerboundPackSettingChangePacket, SimpleEventPacket, StructureTemplateDataResponsePacket,
        SubClientLoginPacket, UpdateClientOptionsPacket,
    };
    let loading = |loading_screen_packet_type| ServerboundLoadingScreenPacket {
        loading_screen_packet_type,
        loading_screen_id: None,
    };
    let simple = |type_| SimpleEventPacket { type_ };
    let packets = [
        McpePacket::from(loading(Screen::StartLoadingScreen)),
        loading(Screen::EndLoadingScreen).into(),
        ServerSettingsRequestPacket {}.into(),
        ModalFormResponsePacket {
            form_id: 1,
            json_response: Some("[true]".into()),
            form_cancel_reason: None,
        }
        .into(),
        ModalFormResponsePacket {
            form_id: u32::MAX,
            json_response: None,
            form_cancel_reason: Some(EnumsModalFormCancelReason::UserClosed),
        }
        .into(),
        UpdateClientOptionsPacket {
            graphics_mode_change: None,
            filter_profanity_change: Some(true),
        }
        .into(),
        simple(SimpleEvent::EnableCommands).into(),
        simple(SimpleEvent::UnlockWorldTemplateSettings).into(),
        simple(SimpleEvent::Unknown(u16::MAX)).into(),
        SubClientLoginPacket::default().into(),
        AutomationClientConnectPacket::default().into(),
        StructureTemplateDataResponsePacket::default().into(),
        ScriptMessagePacket {
            message_id: "minecraft:op".into(),
            message_value: vec![b'x'; 4096].into(),
        }
        .into(),
        ClientCameraAimAssistPacket::default().into(),
        ClientMovementPredictionSyncPacket::default().into(),
        ServerboundPackSettingChangePacket::default().into(),
    ];
    let (mut world, sender, mut own, mut other) = pair(1);
    for packet in packets {
        let id = packet.data.packet_id();
        GameServer::route_owned_packet(&mut world, sender, 1, packet);
        assert!(own.try_recv().is_err(), "{id:?}");
        assert!(other.try_recv().is_err(), "{id:?}");
    }
}
