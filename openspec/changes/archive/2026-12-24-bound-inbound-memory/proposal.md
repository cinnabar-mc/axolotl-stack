# Proposal: bound inbound memory in bytes

## Why

Inbound packets were limited by count. A decompressed batch may be 16 MiB, a decoded packet
keeps its whole batch alive, and lists of small entries take up to 32 times (one packet: 86
times) their wire size once decoded, so 512 queued packets bounded no useful amount of memory.
Below that, RakNet kept up to 128 unread messages and 2,047 out-of-order messages on each of 16
channels, of up to 732 KiB each, without counting bytes. Decision 0078 has the arithmetic.

Prior work: the `server-authority` packet budget, decision 0064 (checks in the network task),
the `raknet` spec's bounded queues, and
`docs/solutions/transport/pace-terrain-by-what-the-raknet-session-holds.md` (counting items is
not enough because the bytes live elsewhere, for the outbound side).

## What Changes

- unastar charges every packet to a byte budget before it decodes it and holds the charge until
  the game tick that applied it is over: a reserve and a capped part of a shared pool per session.
- A session without room, or with a full queue, stops reading instead of being disconnected. A
  flood is judged by the clock, not by how far the tick loop has got.
- jolyne accepts smaller batches until the login is answered (`max_login_decompressed`), at
  most 64 KiB of login auth JSON and of a pack answer, and parses a login in bounded memory.
- tokio-raknet's listener bounds the received bytes a session holds, and all sessions together,
  counting what keeping each message takes.
- unastar does not relay an emote list, emote or arm swing larger than an honest client's.

## Impact

- `crates/unastar` (`network/inbound.rs`, `network/mod.rs`, `server/runtime.rs`),
  `crates/jolyne` (`config.rs`, `proto/conn.rs`, `proto/server.rs`, `proto/compression.rs`, `auth/`),
  `crates/tokio-raknet` (listener, session buffers).
- Parity rows of the login, pack answer, emote and swing packets list the limits as `provisional`:
  they are ours, BDS's are not measured.
- Out of scope: the NetherNet transport's own buffers, what handlers allocate while they apply a
  packet, and outbound queues.
