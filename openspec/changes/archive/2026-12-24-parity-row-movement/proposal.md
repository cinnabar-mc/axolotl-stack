# Proposal: provisional values and row movement in the parity catalog

## Why

Agents land work in parallel through the parity files ([decision 0072](../../../../docs/decisions/0072-land-agent-work-through-review-and-a-ci-gate.md)).
Two things were invisible: a value of ours standing in for an unmeasured vanilla one, which looked the same
as a measured one once the row was `done`, and rows that a merge of two lanes silently lowered or emptied.

Prior work: decisions 0014 and 0016, the `parity-catalog` spec; no `docs/solutions` note covers either.

## What Changes

- Status entries gain an optional `provisional` list. `verified`, `missing` and `not_applicable` rows cannot
  have one, and `PARITY.md` lists the values per domain.
- `parity diff [<rev>]` prints the rows a branch moved since it left `<rev>`, and those that got weaker.

Out of scope: finding the provisional values already in the code; lanes add them as they touch rows.

## Impact

- `crates/parity`, `docs/parity/README.md`, the `parity-update` and `review-change` skills.
- No row changes status. Existing status files stay valid and `PARITY.md` does not change.
