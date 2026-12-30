## Purpose

Define the samples and byte counts used to compare server and codec performance.

## ADDED Requirements

### Requirement: Tick costs

The server SHALL attribute block work, fuses, circuit work and other entity work separately without changing their order. Tick and stage summaries SHALL use nearest ranks over recorded samples.

#### Scenario: A tick at the budget

- **WHEN** two ticks take 50 and 51 ms
- **THEN** p50 is 50 ms, p95 and p99 are 51 ms and exactly one tick exceeds 50 ms

#### Scenario: Interleaved work

- **WHEN** an entity stage resumes after a fuse or circuit runs
- **THEN** its time includes both entity intervals and excludes the intervening work

### Requirement: Typed corpus measurements

Codec and stream benchmarks SHALL measure current-layout packets and count their upgraded sizes.

#### Scenario: A recorded packet changes size

- **WHEN** a protocol 2193 fixture needs an upgrade
- **THEN** timed decode consumes the validated bytes and throughput counts the packet without its length prefix for a single entry or the complete framed batch for a batch
