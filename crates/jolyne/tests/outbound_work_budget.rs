//! What sealing a batch allocates. Counted on the calling thread.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::VecDeque;
use std::time::Instant;

use jolyne::config::{ConnectionOptions, FlushMode};
use jolyne::proto::batch::BatchCompression;
use jolyne::proto::conn::{Connection, Datagram, Framing, Security, Transmit};
use jolyne::proto::raw::{PacketHeader, RawPacket};

struct Counting;

thread_local! {
    static BYTES: Cell<usize> = const { Cell::new(0) };
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Every request goes to System with the original pointer and layout.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        BYTES.with(|n| n.set(n.get().wrapping_add(layout.size())));
        ALLOCATIONS.with(|n| n.set(n.get().wrapping_add(1)));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Batches on their way to the peer, which the transport still holds.
const IN_FLIGHT: usize = 4;

fn connection(security: Security, algorithm: Option<BatchCompression>) -> Connection {
    let options = ConnectionOptions {
        flush: FlushMode::Manual,
        ..ConnectionOptions::default()
    };
    let framing = match security {
        Security::Game => Framing::RakNet,
        Security::Transport => Framing::Unprefixed,
    };
    let mut connection = Connection::new(framing, security, options);
    if let Some(algorithm) = algorithm {
        connection.enable_compression(algorithm, 7, 1).unwrap();
    }
    if security == Security::Game {
        connection.enable_encryption([7; 32], [9; 12]).unwrap();
    }
    connection
}

/// The moves of a crowd: `count` packets of 40 bytes, different in every tick.
fn moves(tick: usize, count: usize) -> Vec<RawPacket> {
    let mut noise = tick as u32 + 1;
    (0..count)
        .map(|player| {
            let mut body = [0; 40];
            body[0] = player as u8;
            for byte in &mut body[4..16] {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *byte = (noise >> 24) as u8;
            }
            RawPacket::new(PacketHeader::new(19), &body).unwrap()
        })
        .collect()
}

fn seal(connection: &mut Connection, packets: &[RawPacket]) -> Transmit {
    let now = Instant::now();
    for packet in packets {
        connection.queue_raw(packet, now).unwrap();
    }
    connection.flush().unwrap();
    let sealed = connection.poll_transmit().unwrap();
    assert!(!connection.has_transmits());
    sealed
}

/// A batch costs its own bytes once, whatever the transport still holds: the buffers it is
/// framed and compressed in stay with the connection.
#[test]
fn a_sealed_batch_allocates_only_its_payload() {
    for security in [Security::Transport, Security::Game] {
        for algorithm in [
            None,
            Some(BatchCompression::None),
            Some(BatchCompression::Snappy),
            Some(BatchCompression::Deflate),
        ] {
            let mut sender = connection(security, algorithm);
            let mut receiver = connection(security, algorithm);
            let mut held = VecDeque::new();
            for tick in 0..24 {
                let packets = moves(tick, 512);
                BYTES.set(0);
                ALLOCATIONS.set(0);
                let sealed = seal(&mut sender, &packets);
                let (allocations, bytes) = (ALLOCATIONS.get(), BYTES.get());
                let len = sealed.payload.len();
                if tick >= 8 {
                    let case = format!("{security:?} {algorithm:?} tick {tick}");
                    assert!(allocations <= 2, "{case}: {allocations} allocations");
                    assert!(bytes <= len + 128, "{case}: {bytes} bytes for {len}");
                }
                assert!(sealed.payload.is_unique(), "the transport owns it alone");
                receiver
                    .handle_datagram(Datagram::Contiguous(sealed.payload.clone()))
                    .unwrap();
                for packet in &packets {
                    let received = receiver.next_packet().unwrap().unwrap();
                    assert_eq!(received.inner_frame(), packet.inner_frame());
                }
                held.push_back(sealed);
                if held.len() > IN_FLIGHT {
                    held.pop_front();
                }
            }
        }
    }
}
