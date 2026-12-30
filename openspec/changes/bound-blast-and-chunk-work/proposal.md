## Why

A batch of TNT repeatedly visits distant actors, allocates ray and exposure tables and makes edited columns expensive to stream. The existing server-authority queue budget and the TNT observations in docs/quirks/bds.md still apply.

## What Changes

- Limit blast candidates by height and horizontal position. Reuse unchanged cells, skip clear sight lines and avoid building unrelated command targets.
- Reuse unchanged terrain payloads, patch overlapping edits and budget for incompressible sections.
- Cache consecutive block lookups in the same loaded chunk.

## Capabilities

### New Capabilities

### Modified Capabilities

- `server-authority` — bound blast queries and keep full-column encoding off the tick thread.

## Impact

Unastar and the generated Valentine signed byte rows. Rows up to 16 bytes stay inline. Longer rows still decode. Decision 0102 scopes state per dimension. The queue limits in docs/solutions/transport/pace-terrain-by-what-the-raknet-session-holds.md stay intact. Gameplay rules, persistent data and wire bytes are unchanged.
