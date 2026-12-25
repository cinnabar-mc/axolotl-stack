---
status: proposed
date: 2026-12-25
decision-makers: [project owner]
---

# Count a parity row as finished only when it was checked, and let a row prove that it needs no recording

## Context and Problem Statement

Parity comes first ([0110](0110-parity-first-then-speed-then-java-rules.md)) and is finished when it was checked against
the real BDS. The catalog could not say how far that is. 6,392 rows are `done`, which only means that a test of ours
exists. Some of them can never have a recording of BDS, and `provisional` held limits of ours beside vanilla values nobody
has measured. How does a row show that it is finished?

## Considered Options

- Two new fields, `no_recording` with a reason that `parity check` proves, and `limits`
- A new status between `done` and `verified`
- Free text in `notes`, read by reviewers
- Only `verified` counts, for every row

## Decision Outcome

Chosen option: the first. A row is **checked** when it is `verified`, or `done` with a `no_recording` reason and no
`provisional` value. `PARITY.md` shows that number beside done. There are two reasons: `ungiven` (nobody can get or make
the item on BDS) and `java_edition` (Java Edition's generator, with Java's own frames). The
[README](../parity/README.md#when-is-a-row-finished) says what `parity check` wants for each.

A reason is proven, not believed. The backlog had proposed four, and larger groups:

- `pack_data` (compared with the pack) and `our_limit` (the row is a limit of ours) are left out: nothing a tool can look
  up tells a true claim from a false one, and no row needed them.
- That a command refuses an item does not show that nobody has it: 172 of the 415 refused items drop from their block. An
  item of a block counts as ungiven only once BDS was asked what picking that block gives. 13 of 538 rows remain.
- 444 `done` rows of the Java generator name no frames of Java Edition. They stay unchecked until frames are committed.

The same holds for `verified`: a named test's file, or a module it uses, has to name the evidence file in its code.

### Consequences

- Good, because "done" can no longer be read as "checked".
- Good, because `provisional` means one thing: a question for BDS. A limit of ours that BDS may have too stands in
  `limits` with our number and in `provisional` with the question.
- Bad, because the visible number falls: 1,856 of 11,199 rows are checked, where 10,294 are done or verified.
- Bad, because the check sees that a test opens a recording, not what it compares. Reviewers still read the test.
- Bad, because a new way to get an item has to be added to the check by hand if no table shows it, as signing a book is.

### Confirmation

`parity check` in CI, and the tests of `crates/parity/src/recording.rs` and `citation.rs`.

## Pros and Cons of the Options

### A new status

- Good, because one field says everything.
- Bad, because every tool, lane and rule that knows five statuses changes, and the reason still needs a place.

### Only `verified` counts

- Good, because it is simple.
- Bad, because the goal could never be reached: BDS has no answer for a Java biome or an item nobody can hold.
