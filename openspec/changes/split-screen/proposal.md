# Proposal: split screen (a second player on one connection)

## Why

A second player of one console joins over the connection of the first with `SubClientLogin`. We ignore that packet, so split
screen does not work. What it needs was listed in
[the note on unsent packets](../../../docs/research/unsent-packets-bds-1.26.51.md#what-split-screen-needs-subclientlogin). It is
not built in the pull request that adds this proposal: it touches the transport, authentication, the join, the send queue and saving at once,
and how BDS answers was never recorded.

Found before writing: `jolyne` reads and writes the two sub-client ids of every packet header already (`proto/raw.rs`,
`proto/conn.rs`), but nothing above it looks at them, and what we send always names sub-client 0. An account has one session
([0113](../../../docs/decisions/0113-lease-an-account-to-one-session.md)). No solution note covers it.

## What Changes

- A login inside a session: the identity in `SubClientLogin` passes every check of the first login, the account's lease included.
  A refusal ends that sub-client only.
- A second login whose key is not proven is refused in online mode unless `split_screen` is on, and never has rights
  ([0159](../../../docs/decisions/0159-keep-unproven-split-screen-players-off-by-default-and-without-rights.md)).
- A connection has up to four players. Each is a player of its own: entity, inventory, save, permissions.
- A packet goes to the player its header names, and what we send names the player it is for.
- Limits count per connection: four sub-clients get no more bandwidth or packets a tick than one.

Out of scope: a shared blob cache between the players of a connection, split screen through `axelerator`, NetherNet.

## Capabilities

### Modified Capabilities

- `session-handshake`: a login inside a session.

## Impact

- `crates/jolyne` (a login on a stream in play, headers that name a sub-client), `crates/unastar` (`network/`, `server/runtime.rs`,
  `server/connect.rs`, the join, the leave path, packet budgets).
- First step: a recording of BDS, with a console or a client of ours that logs in twice (session N1 of the verification backlog).

### Parity rows

- `protocol`: `SubClientLoginPacket`, from `missing` to `done`.
