## Why

A batch of TNT repeatedly visits distant actors, allocates ray and exposure tables and makes edited columns expensive to stream. The existing server-authority queue budget and the TNT observations in docs/quirks/bds.md still apply.

## What Changes

- Look up blast candidates by column and reuse scratch storage across blasts.
- Rebuild only changed terrain payloads on workers, with current heightmaps and bounded pacing work.
- Cache consecutive block lookups in the same loaded chunk.

## Capabilities

### New Capabilities

### Modified Capabilities

- `server-authority` — bound blast queries and keep edited terrain encoding off the tick thread.

## Impact

Unastar and the generated Valentine signed byte rows. Rows up to 16 bytes stay inline. Longer rows still decode. Decision 0102 scopes state per dimension. The queue limits in docs/solutions/transport/pace-terrain-by-what-the-raknet-session-holds.md stay intact. Gameplay rules, persistent data and wire bytes are unchanged.
