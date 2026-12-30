## Context

Push impulses accumulate in stable X order. Reach checks can draw random
numbers, so target ties must keep snapshot order too.

## Decisions

Index recipients by their minimum corner and grow queries by the largest
cell span on each axis. Each actor enters once. Consecutive actors at the
same X and Z can skip each other. Sort hits back into stable X order before
applying impulses so floating-point sums stay identical.

Order targets by live distance and encounter order in shared storage. An
earlier mob can teleport after the snapshot. Keep the terrain cache inside
one read-only physics pass so edits and unloads take effect next tick.

## Risks

A crowd whose members all push one another still needs every directed push.
Compare against all pairs and exercise mixed sensors and terrain changes.
