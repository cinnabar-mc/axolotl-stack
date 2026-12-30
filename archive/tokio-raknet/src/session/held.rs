//! What received data takes in memory beyond its own bytes. A listener limits what a session
//! may hold (`max_inbound_bytes`), and most of a small message is this.

/// The most an allocator adds to one allocation: a 16-byte header, and rounding up to 16.
pub(crate) const ALLOCATION: usize = 31;

/// The most memory a `BTreeMap` takes per entry. Its nodes have room for 11 entries and use at
/// least 5, except the last node of a map; an inner one also has 12 links.
pub(crate) const fn map_entry<K, V>() -> usize {
    let node = 11 * (size_of::<K>() + size_of::<V>()) + 14 * size_of::<usize>();
    (node + ALLOCATION).div_ceil(5)
}

#[cfg(test)]
mod tests {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    use bytes::Bytes;
    use tokio::sync::mpsc;

    use crate::protocol::encapsulated_packet::{EncapsulatedPacket, SplitInfo};
    use crate::protocol::reliability::Reliability;
    use crate::protocol::types::{EncapsulatedPacketHeader, Sequence24};
    use crate::session::ordering_channels::OrderingChannels;
    use crate::session::split_assembler::SplitAssembler;
    use crate::transport::ReceivedMessage;

    /// Counts each thread's live heap bytes with what an allocator adds to them, so tests
    /// running beside this one do not disturb it.
    struct Counting;

    thread_local! {
        static LIVE: Cell<isize> = const { Cell::new(0) };
    }

    fn count(size: usize, sign: isize) {
        let counted = (size.next_multiple_of(16) + 16) as isize;
        let _ = LIVE.try_with(|live| live.set(live.get() + sign * counted));
    }

    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            count(layout.size(), 1);
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            count(layout.size(), -1);
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: Counting = Counting;

    /// Heap bytes `fill` leaves behind in what it returns.
    fn held<T>(fill: impl FnOnce() -> T) -> (T, usize) {
        let before = LIVE.get();
        let kept = fill();
        (kept, usize::try_from(LIVE.get() - before).unwrap())
    }

    fn message(index: u32, len: usize, split: Option<SplitInfo>) -> EncapsulatedPacket {
        EncapsulatedPacket {
            header: EncapsulatedPacketHeader::new(
                Reliability::ReliableOrdered,
                split.is_some(),
                false,
            ),
            bit_length: (len * 8) as u16,
            reliable_index: Some(Sequence24::new(index)),
            sequence_index: None,
            ordering_index: Some(Sequence24::new(index)),
            ordering_channel: Some(0),
            split,
            payload: Bytes::from(vec![0xfe; len]),
        }
    }

    /// Messages waiting for an earlier one, of one byte and of many, in the orders that fill
    /// the tree's nodes least.
    #[test]
    fn reordered_messages_take_no_more_than_they_count() {
        let ascending: Vec<u32> = (1..2000).collect();
        let descending: Vec<u32> = (1..2000).rev().collect();
        let inwards: Vec<u32> = (1..1000).flat_map(|at| [at, 2000 - at]).collect();
        for order in [ascending, descending, inwards] {
            for len in [1, 17, 1400] {
                let (channels, held) = held(|| {
                    let mut channels = OrderingChannels::new(1);
                    for &index in &order {
                        channels.handle_ordered(message(index, len, None));
                    }
                    channels
                });
                let counted = channels.buffered_bytes();
                assert!(
                    held <= counted,
                    "{len} bytes: {held} held, {counted} counted"
                );
                // Not so much more that honest reordering would reach the limit.
                assert!(
                    counted <= held * 2,
                    "{len} bytes: {held} held, {counted} counted"
                );
            }
        }
    }

    #[test]
    fn fragments_take_no_more_than_they_count() {
        for len in [1, 17, 1400] {
            let (assembler, held) = held(|| {
                let mut assembler = SplitAssembler::new(Duration::from_secs(30), 512, 16);
                for id in 0..16 {
                    for index in 0..511 {
                        let count = 512;
                        let split = Some(SplitInfo { count, id, index });
                        let fragment = message(u32::from(id), len, split);
                        assembler.add(fragment, Instant::now()).unwrap();
                    }
                }
                assembler
            });
            let counted = assembler.buffered_bytes();
            assert!(
                held <= counted,
                "{len} bytes: {held} held, {counted} counted"
            );
        }
    }

    #[test]
    fn unread_messages_take_no_more_than_they_count() {
        for len in [2, 17, 1400] {
            let ((_queue, counted), held) = held(|| {
                let (tx, rx) = mpsc::channel::<Result<ReceivedMessage, crate::RaknetError>>(1024);
                let mut counted = 0;
                for index in 0..1024 {
                    // As a session delivers it: the message without its ID.
                    let whole = message(index, len, None).payload;
                    let received = ReceivedMessage {
                        id: whole[0],
                        payload: whole.slice(1..),
                        reliability: Reliability::ReliableOrdered,
                        channel: 0,
                    };
                    counted += received.held_bytes();
                    tx.try_send(Ok(received)).unwrap();
                }
                ((tx, rx), counted)
            });
            assert!(
                held <= counted,
                "{len} bytes: {held} held, {counted} counted"
            );
        }
    }
}
