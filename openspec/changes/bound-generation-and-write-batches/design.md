# Design

## Context

Native origins mutate nine source chunks together. Replaying an evicted origin can change actors, heights and neighbour writes even at the same seed.

## Decisions

Keep active cells pinned and spill idle chunks to a session-local LevelDB (0034). The source palettes, actors, biomes, heightmaps and completion bit travel together. The native pipeline returns I/O errors to the server and comparison tools.

Share each structure start until the last live reference is gone. On eviction, save its original biome answers and mutable piece state. Rebuild geometry from the seed and those answers without advancing climate history. Discard temporary records with the dimension.

A bounded channel limits the queue before the worker. Flush by count, encoded bytes or elapsed time from the first save. Drain accepted writes before reporting the same final flush result to every queued closer. Numeric sequence keys keep ACK ranges searchable while serial distance determines recency.

## Risks / Trade-offs

Temporary storage grows with exploration. Failed structure writes keep the affected starts resident for retry. An unreadable checkpoint skips those starts for the current lookup and is retried on the next one. No world migration or wire negotiation is needed.
