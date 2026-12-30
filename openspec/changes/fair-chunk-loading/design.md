# Design

## Context

One dimension owns its views and load budget. The worker queue spans dimensions. Only independent generators can rebuild terrain without replaying earlier requests.

## Decisions

- Merge the ordered view queues by distance, rotating equal priorities across ticks. Starting a new round at player zero favours early players on every short refill.
- Snapshot pending work before consulting views. Workers can keep taking requests during that scan.
- Count distinct origins and final targets with slot masks. A larger FIFO alone keeps the interiors of completed tiles. Limit the remaining frontier by both count and payload bytes.
- Keep background encoding for view loads. Other loads still confine terrain to the dimension and use the existing revision check on first demand.

## Risks and rollout

Cache pressure may repeat pure work. Never replace an active computation. A delayed first view can wait for a background encode. No migration is required.
