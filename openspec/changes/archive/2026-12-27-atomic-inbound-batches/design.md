# Design

## Context

Admission charges decoded bytes before decode and releases them after the game tick (decision 0078).

## Goals / Non-Goals

Preserve wire order through handoff and disconnect. Keep the current player pass, protocol and byte ceilings.

## Decisions

Publish a count of ready packets when a batch ends. A tick can stop between batches even while a producer is running. Checking the queue for emptiness would expose a prefix. Waiting for the entire batch before releasing any charge can deadlock if the batch needs more than the available pool.

## Risks / Trade-offs

Publish a charged prefix before waiting for bytes so a tick can free them. A session can exceed its soft budget by one batch less one packet. Benchmark the packet stage under load.
