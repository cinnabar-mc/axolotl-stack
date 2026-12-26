//! The charge taken for an inbound packet before it is decoded (`packet_cost`) covers the
//! memory it really takes, measured with a counting allocator. The packets are the ones
//! that grow most when decoded: long lists of the smallest entries.
//!
//! One test per binary: the allocator counts the whole process.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use jolyne::raw::RawPacket;
use jolyne::valentine::types::{
    AvailableCommandsPacketPayloadSoftEnumData,
    ItemStackRequestCerealCraftNonImplementedActionData, ItemStackRequestPacketDataRequestData,
    ItemStackRequestPacketDataRequestDataActionsItem, SerializedSkinRef, SkinImage,
    SubChunkPacketPayloadSubChunkPacketData, SubChunkPacketPayloadSubChunkPosOffset,
};
use jolyne::valentine::{
    AvailableCommandsPacket, ClientCacheBlobStatusPacket, EmoteListPacket, ItemStackRequestPacket,
    McpePacket, McpePacketArgs, PlayerSkinPacket, SubChunkPacket, SubChunkRequestPacket,
    SubClientLoginPacket,
};
use unastar::network::inbound::packet_cost;

/// Live heap bytes, with what an allocator adds to each allocation: a 16-byte header and
/// sizes rounded up to 16.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);

fn counted(size: usize) -> usize {
    size.next_multiple_of(16) + 16
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(counted(layout.size()), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(counted(layout.size()), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Memory per byte on the wire of the decoded packet, the larger of the borrowed view and
/// the owned packet. Fails when either takes more than the packet is charged.
fn measure(name: &str, packet: McpePacket) -> usize {
    let sent = RawPacket::from_packet(&packet).unwrap();
    drop(packet);

    let before = LIVE.load(Ordering::Relaxed);
    let held = || LIVE.load(Ordering::Relaxed) - before;
    let received = RawPacket::new(sent.header(), sent.body()).unwrap();
    let (cost, size) = (packet_cost(&received), received.inner_frame().len());
    let view = Box::new(received.decode_borrowed().unwrap());
    let borrowed = held();
    let packet = Box::new(view.into_owned(McpePacketArgs).unwrap());
    let owned = held();
    drop(packet);

    println!("{name}: {size} bytes, {borrowed} borrowed, {owned} owned, charged {cost}");
    assert!(
        borrowed <= cost,
        "{name}: {borrowed} borrowed, charged {cost}"
    );
    assert!(owned <= cost, "{name}: {owned} owned, charged {cost}");
    borrowed.max(owned) / size
}

fn packets_never_take_more_memory_than_they_are_charged() {
    let empty_strings = measure(
        "empty strings",
        AvailableCommandsPacket {
            enum_values: vec![Default::default(); 100_000],
            ..Default::default()
        }
        .into(),
    );
    assert!(
        empty_strings >= 24,
        "the case the charge is for grew only {empty_strings} times"
    );
    measure(
        "lists of one empty string",
        AvailableCommandsPacket {
            soft_enums: vec![
                AvailableCommandsPacketPayloadSoftEnumData {
                    enum_options: vec![Default::default()],
                    ..Default::default()
                };
                50_000
            ],
            ..Default::default()
        }
        .into(),
    );
    let action = ItemStackRequestPacketDataRequestDataActionsItem::CraftNonImplementedActionData(
        ItemStackRequestCerealCraftNonImplementedActionData::default(),
    );
    measure(
        "item stack actions",
        ItemStackRequestPacket {
            requests: vec![ItemStackRequestPacketDataRequestData {
                actions: vec![action.clone(); 50_000],
                ..Default::default()
            }],
        }
        .into(),
    );
    measure(
        "item stack requests",
        ItemStackRequestPacket {
            requests: vec![
                ItemStackRequestPacketDataRequestData {
                    actions: vec![action],
                    strings_to_filter: vec![Default::default()],
                    ..Default::default()
                };
                20_000
            ],
        }
        .into(),
    );
    let sub_chunks = measure(
        "sub-chunk answers",
        SubChunkPacket {
            sub_chunk_data: vec![SubChunkPacketPayloadSubChunkPacketData::default(); 10_000],
            ..Default::default()
        }
        .into(),
    );
    assert!(
        sub_chunks > 48,
        "sub-chunk answers grew only {sub_chunks} times: they need no charge of their own"
    );
    measure(
        "sub-chunk requests",
        SubChunkRequestPacket {
            sub_chunk_position_offset_list: vec![
                SubChunkPacketPayloadSubChunkPosOffset::default();
                100_000
            ],
            ..Default::default()
        }
        .into(),
    );
    measure(
        "blob hashes",
        ClientCacheBlobStatusPacket {
            missing_ids: vec![7; 10_000],
            found_ids: vec![7; 10_000],
        }
        .into(),
    );
    measure(
        "emotes",
        EmoteListPacket {
            emotepieceids: vec![Default::default(); 10_000],
            ..Default::default()
        }
        .into(),
    );
    measure(
        "skin",
        PlayerSkinPacket {
            serialized_skin: SerializedSkinRef {
                image_data: SkinImage {
                    width: 512,
                    height: 512,
                    image_bytes: vec![7; 512 * 512 * 4].into(),
                },
                ..Default::default()
            },
            ..Default::default()
        }
        .into(),
    );
    measure(
        "a guest's login",
        SubClientLoginPacket {
            sub_client_connection_request: vec![b'A'; 3_000_000].into(),
        }
        .into(),
    );
    // The fixed part.
    measure(
        "a tiny packet",
        jolyne::valentine::AnimatePacket::default().into(),
    );
}

#[test]
fn the_charge_covers_the_memory_of_every_kind_of_packet() {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(packets_never_take_more_memory_than_they_are_charged)
        .unwrap()
        .join()
        .unwrap();
}
