## Context

Block work already runs between packet application and physics. Fuses and circuits run in independent chains of exclusive systems.

## Goals / Non-Goals

Keep the same scheduling dependencies and log format. Collect distributions only when summarising a log.

## Decisions

Give block work its own ordered set. Time exclusive systems within their own calls so unrelated work cannot run between markers. Sum repeated stages before ranking. Upgrade checked recordings once before splitting frames for validation and timing.

## Risks / Trade-offs

Old logs can lack stages. Use only the ticks that reported each stage. The work budget checks counts, so machine speed cannot move the threshold.
