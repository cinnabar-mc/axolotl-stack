---
status: proposed
date: 2026-12-24
decision-makers: [inbound memory lane]
supersedes:
---

# Charge inbound packets by the most memory they can decode to, before decoding them

## Context and Problem Statement

Inbound packets were limited by count: 512 queued and 64 routed per tick for each session. What
that allowed in bytes, from the code:

| Stage | One connection could hold |
| --- | --- |
| RakNet, messages out of order | 16 channels × 2,047 messages × 749,568 bytes (512 fragments) = 24.5 GB, before any login |
| RakNet, messages not read | 128 × 749,568 bytes = 96 MB |
| jolyne | one decompressed batch of 16 MiB, and 16 MiB of early packets during the join |
| unastar's queue | 512 decoded packets that each keep a 16 MiB batch alive = 8 GiB |
| the same, decoded | up to 32 bytes per wire byte (`SubChunk` entries: 86), so up to 512 × 16 MiB × 32 = 256 GiB |

How should the server bound this in bytes without disconnecting honest players when it is slow?

## Decision Drivers

- The limit must hold while a packet is decoded, not only while it is queued.
- One client must not take the memory other players' packets need.
- Honest clients send large packets (skins, sub-chunk requests) and bursts after a lag spike.
- Generated packet code has no notion of its size in memory.

## Considered Options

- Charge the most memory a packet of that size can decode to, before decoding it in the network task
- Queue raw packets and decode them when the tick routes them
- Decode, then measure the packet's memory and charge that

## Decision Outcome

Chosen option: "charge the most memory a packet can decode to, before decoding it", because one
charge then covers decoding, the queue and the tick's own queues, and the ceiling is small and
provable: decoding only allocates for collections, reserves exactly the declared count after
checking the packet has the bytes for it, and in protocol 2193 no entry of any packet takes over
32 bytes per wire byte except a `SubChunk` entry. With allocator overhead and the packet's own
bytes that is 48 per byte (96 for `SubChunk`) and 2 KiB per packet.

Queueing raw packets looks simpler but is not enough: the tick decodes 64 packets per session
into its own queues, so it needs the same ceiling there, the packet checks of decision 0064 need
the decoded packet before the queue, and decoding would move onto the tick thread.

The limits, all in `crates/unastar/src/network/inbound.rs`:

| | One session | All sessions |
| --- | --- | --- |
| RakNet: fragments, reordering, unread | 2 MiB | 128 MiB |
| jolyne: message being decoded | 0.7 MiB | |
| jolyne: decompressed batch (its buffer may be twice as large) | 2 MiB; 3 MiB before the login is answered | |
| jolyne: early packets during the join | 1 MiB | |
| Decoded: a session's own reserve | 4 MiB | |
| Decoded: from the shared pool | 96 MiB + 2 KiB | 256 MiB |

- **One joined session: at most about 108 MiB** (2 + 0.7 + 4 + 1 + 4 + 96).
- **Before the login is answered: at most about 22 MiB** (2 + 0.7 + 6 + 1, and about 12 MiB of
  copies while the login is verified).
- **All sessions: at most `max_players` × 20 MiB + 384 MiB**, 784 MiB with the default 20 players,
  because the connection gate admits `max_players` connections, joining ones included. The tick
  thread adds one packet at a time while it converts it (at most 96 MiB).

A session without room stops reading. The reserve is never lent out, so an ordinary player's
packets find room while others hold the whole pool; a full queue of movement inputs fits in it.
The largest charge a session may take is that of a packet as large as a batch, so whatever an
accepted batch holds can be admitted sooner or later, except a server's own `SubChunk` packet.

Nobody is disconnected for a slow server: a full queue also only stops reads now, and a flood is
judged by the clock (512 packets ahead of 64 per 50 ms). RakNet then holds up to 1,024 unread
messages (it was 128), about 50 seconds of an honest client.

### Consequences

- Good, because the memory of the whole path is bounded whatever the packet count, and before login.
- Good, because a stalled tick delays clients instead of disconnecting them.
- Bad, because the charge is a ceiling: a skin change of 1 MiB takes 48 MiB of the pool for a tick
  although it needs about 1 MiB, and three clients at their limit fill the pool for each other.
- Bad, because the ceiling belongs to one protocol version. A new version needs the check in
  [the solution note](../solutions/protocol/decoded-packets-take-up-to-32-bytes-per-wire-byte.md).
- Bad, because every packet is now copied out of its batch.

### Confirmation

`crates/unastar/tests/inbound_packet_cost.rs` measures the packets that grow most with a counting
allocator and fails when one takes more than its charge. `crates/unastar/src/network/inbound/tests.rs`
and `crates/unastar/src/network/tests.rs` check the limits, the backpressure and the release.

## More Information

The numbers are ours, not measured from BDS. NetherNet connections (axelerator) have no such
limit in their transport yet.
