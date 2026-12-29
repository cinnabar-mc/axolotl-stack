# Design

## Context

A read, generation and send each have their own budget. Any column can become ready first.

## Decisions

Keep the loader's priority order until the view changes. Index unscheduled columns, storage misses and resident columns separately. A single prefix cursor would strand ready columns behind slow reads. Each dimension reports changes to all views before starting the next round of loads.

## Risks / Trade-offs

The index costs memory per view. Rebuild it on movement and radius changes. Failed columns leave the queue and retries rejoin at the back. Test out-of-order insertions, removals and backpressure against a full scan.
