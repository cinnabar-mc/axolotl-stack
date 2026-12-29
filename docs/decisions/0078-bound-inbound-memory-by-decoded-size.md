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

Queueing raw packets looks simpler but is not enough: the tick would decode whole batches
into its own queues, so it needs the same ceiling there, the packet checks of decision 0064 need
the decoded packet before the queue, and decoding would move onto the tick thread.

The limits. Those of the network path are constants in `crates/unastar/src/network/inbound.rs`,
those of the login in `crates/jolyne/src/auth`.

| Stage | One session | All sessions |
| --- | --- | --- |
| RakNet: fragments, reordering, unread, with what keeping them takes | 2 MiB | 128 MiB |
| jolyne: decoding a batch: the message and a decrypted copy (0.7 each), and its buffer growing from 2 to 3.5 MiB | 7 MiB | |
| jolyne: the batch while its packets are read | 3.5 MiB | |
| jolyne: early packets during the join, 1,024 of them | 1.2 MiB | |
| Verifying the login: 3 bytes per character, and 1 MiB for its auth JSON | 11.5 MiB | |
| Decoding a pack answer: 64 KiB × 48 | 3 MiB | |
| The login's client data, kept while the player is connected | 2.7 MiB | |
| The player's own list entry as it joins (`MAX_SKIN_BYTES`) | 2 MiB | |
| Sending that entry to the player itself: its packet, encoded, then compressed, 2 each | 6 MiB | |
| A skin changed in play (decision 0096): its images, and the packet its texts are slices of, 2 each. One is kept in the list entry, the newest waits on the player for its turn (`WaitingSkin`) and goes with it. Their charge is given back after the tick that took them | 2 × 4 MiB | |
| The skin being checked: the thread has one at a time, which may outlive its player | | 4 MiB |
| Writing a skin's geometry again: 65,536 values × 272 bytes = 17 MiB, and its texts | | 50 MiB: 25 for one join at a time, 25 for the checking thread |
| Decoded packets: a session's own reserve | 4 MiB | |
| Decoded packets: from the shared pool | 96 MiB + 2 KiB | 256 MiB |

What one connection holds at once, in MiB:

- **Before the login is answered: 17** (RakNet 2 + batch 3.5 + verifying 11.5; in the encryption
  handshake after it 2 + 7 + 1.2 + 2.7 = 12.9).
- **While it joins: 13.9** (2 + 1.2 + client data 2.7 + list entry 2 + sending it 6), and nothing is
  read meanwhile. Afterwards, waiting for the client, 16.9 (2 + 7 + 1.2 + 2.7 + entry 2 + the sent
  packet 2).
- **Joined: 119.7** (2 + 7 + reserve 4 + pool 96 + client data 2.7 + two skins 8).

**All sessions: `max_players` × 22 MiB + newcomers × 17 MiB + 438 MiB**, so 1,422 MiB with the default 20 players. 22 is the
most a connection holds outside the shared limits (7 + 4 + 2.7 + 8 = 21.7), 438 is 128 + 256 + 50 + 4,
and the connection gate admits `max_players` proven logins. Newcomers are the connections that have not logged in
(`max_players` of them, at least 32): they had players' places until a stranger could hold those by saying nothing
([decision 0157](0157-every-listener-is-a-door-to-one-server.md)). A connection that
ended keeps its place until the tick loop has despawned its player, so the sum also holds while ticks
stall and clients leave and return. The tick thread adds one packet at a time while it converts it (at
most 96 MiB).

Batches may be 3.5 MiB because a login may: a 512x512 skin with a cape, 100 KB of geometry and eight
animation frames is 3.0 MB. Its skin is base64 twice there, so at most 1.97 MiB, and fits in a packet: a
skin a player may join with is one it may change to. A split-screen guest sends the same during its host's play
(`SubClientLogin`), so the limit does not change with the login. Any other packet may be 2 MiB. The
guest's login is one byte string and is charged 4 bytes per byte instead of 48.

Nothing of a login is trusted while it is parsed, so its JSON goes into types that cannot grow:
the JWT header is capped, the signature is checked over the received text, and only then is the
payload parsed, into our own struct. A JWT library's `decode` also reads the claims it knows
(`iss`, `aud`) and an embedded key into free-form values, 72 bytes per byte of JSON.

A session without room stops reading. Its reserve remains available when others hold the whole pool.
A queue of 2,048 movement inputs can also draw from the pool.

The network task publishes a batch after its last packet. The default limit of 1,600 fits in the
queue. With a larger custom limit, a batch that fills every slot on its own publishes that prefix.
Waiting for earlier batches to drain leaves the current batch intact.

A batch can exceed its own byte budget, or several unfinished batches can fill the pool.
The task publishes its prefix before waiting for bytes or if a transport write stalls while
it holds shared bytes. The tick can then release the charges. A scheduler yield alone keeps
the batch intact.

The tick finishes the current batch once a session reaches 256 packets. The independent flood
bucket allows 3,200 packets ahead of 1,280 per second of real time. A slow tick alone costs no
extra allowance. RakNet holds up to 1,024 unread messages.

### Consequences

- Good, because the memory of the whole path is bounded whatever the packet count, and before login.
- Good, because a stalled tick delays clients instead of disconnecting them.
- Bad, because the charge is a ceiling: a skin change of 1 MiB takes 48 MiB of the pool for a tick
  although it needs about 1 MiB, and three clients at their limit fill the pool for each other.
- Bad, because the ceiling belongs to one protocol version. A new version needs the check in
  [the solution note](../solutions/protocol/decoded-packets-take-up-to-32-bytes-per-wire-byte.md).
- Bad, because every packet is now copied out of its batch.

### Not covered

- **NetherNet** in axelerator: the transport's own buffers have no byte limit. The server's do
  (`network::inbound::nethernet_config`): 3.25 MiB a connection, where RakNet has 2. jolyne's limits on a
  login hold there too; after it, jolyne's default of 16 MiB per batch.
- **Packet handlers**: what one allocates while it applies a packet, and what it stores, except skins.
- **Outbound queues**: 1,024 packets per player, by count, and the buffer the last batch was
  compressed from, if it is no larger than 1 MiB. What a client can make others receive is
  capped per packet instead: 64 emotes in a list, 256 bytes of text in an emote, 64 in an arm swing.
  A chat message may be 65,536 characters, as in BDS.
- RakNet's own tables (sequence windows, acknowledgements), under 0.5 MiB a connection.

### Confirmation

`crates/unastar/tests/inbound_packet_cost.rs` measures the packets that grow most with a counting
allocator and fails when one takes more than its charge. `crates/jolyne/tests/login_memory.rs` does the
same for verifying a login, and `crates/tokio-raknet/src/session/held.rs` for what RakNet keeps.
`crates/unastar/src/network/inbound/tests.rs` and `crates/unastar/src/network/tests.rs` check the
limits, the backpressure and the release.

## More Information

The limits are ours, not measured from BDS. The parity rows of the login, the pack answer and the
relayed packets list them as `provisional`.
