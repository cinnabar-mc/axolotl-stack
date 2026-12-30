## Context

One ECS world owns a dimension. Chunk clones get a distinct identity. A height change can affect maps outside the edited section.

## Goals / Non-Goals

Keep blast selection, hit order, packet contents and the send window intact. Avoid unrelated section work, compression for estimates and repeated scans of distant actors. No storage changes.

## Decisions

- Share a spatial index across simultaneous fuses and recheck live components before damage. Keep hit markers local to a blast. Validate cached sight against chunk revisions, including adjacent columns, so indirect edits and replacements invalidate connected shapes.
- Prove visibility over the lifted sample grid. A traversal can step beyond an endpoint, so require loaded border columns while testing collision only inside the grid and centre span.
- Select the first nearest actor in original tie order. Filter types before loading command data and keep random selection unchanged.
- Carry the last encoded revision into one worker per column. Copy changed sections only. Refresh the maps crossed by changed surfaces even when reusing section bytes. If a worker result is stale, patch only the intervening dirty sections on the tick. Full replacements go back to the worker.
- Charge the uncompressed payload and both maps. Allow for batch framing even when compression saves nothing.
- Generate signed byte lists with inline space for one heightmap row (decision 0164). Larger lists retain the existing length checks and use heap storage. Rust callers constructing rows from vectors need a conversion.
- Keep the last lookup per thread and invalidate it on removal or replacement. This avoids locking concurrent readers.

## Risks / Trade-offs

A stale worker must never overwrite a replacement column. Keep requests pending until current. Test byte equivalence, overlapping edits and pacing under a simulated link.
