## Context

The controlled ICE agent nominates once. It times out that address even while another checked pair delivers application data.

## Goals / Non-Goals

Preserve the DTLS association and shared socket subscriptions across a move. Keep the existing signaling, admission bounds and game protocol.

## Decisions

The session tracks successful checks by endpoint pair and compares authenticated DTLS record numbers across paths. SDP membership alone proves no connectivity. The session sends the agent’s periodic consent checks on the active pair, verifies the exact return path and expires that pair after 30 seconds without a matching authenticated STUN reply.

A newer authenticated record on an alternate pair triggers an immediate STUN check, limited to one per pair per four seconds. Replies can move immediately if consent is current. Otherwise they wait for a fresh success on that pair, and a newer record elsewhere cancels the move.

The connection publishes independent measurements at the end of each operation. Shared sockets own receive storage until a driver needs its own socket. Closing or failing a session wakes signaling cleanup.

## Risks / Trade-offs

One datagram can contain several DTLS records. Authenticate each application record separately so a rejected header cannot advance the path. A shared route can change owners before cleanup, so clear only a matching lease. These changes take effect on new connections without migration.
