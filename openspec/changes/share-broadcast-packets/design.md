# Design

## Context

Session tasks encode; the tick only queues. The queue is ordered, so a shared packet has to pass through the same one as a packet for a single player.

## Decisions

**Who encodes a shared packet.** Encoding on the tick thread is simplest but moves work into the tick. Instead the first session task that needs the bytes encodes them, and any other that asks meanwhile waits for it. A packet's bytes do not depend on the session: compression and encryption come after, for each batch.

**What a full queue means.** Dropping the connection would be simplest, but the server already lets a slow client catch up. The hard limit now covers a stall of a second or more in a crowd, and senders that can try again later stop at the old limit, so they do not use the room of those that cannot. A queued shared packet costs a pointer.

**How a lost block is told.** Sending the packet again could show an old state. The session remembers the places, and the tick sends what is there once there is room. The stored actor is not what clients are told of a container or a vault, so the retry asks the kind's own sender for its packet.

## Risks / Trade-offs

A stalled client can hold 16,384 packets instead of 1,024. The places owed to it are at most the blocks that changed in its view: those of chunks it stops seeing are forgotten at once. The transport ends a session that takes nothing.
