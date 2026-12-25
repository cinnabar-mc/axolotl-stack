# Proposal: a finish line for the parity catalog

## Why

Parity counts as finished when it was checked against the real BDS. The catalog could not show that: `done` rows look
finished, a row that needs no recording could not say so, and `provisional` mixed open questions with limits of ours.

Prior work: [decision 0110](../../../../docs/decisions/0110-parity-first-then-speed-then-java-rules.md), the change
`parity-row-movement`, and the proposal in `docs/research/verification-backlog.md`.

## What Changes

- Status entries gain `limits` and `no_recording`; `check` proves each reason
  ([decision 0138](../../../../docs/decisions/0138-count-a-row-as-finished-only-when-it-was-checked.md)).
- `verified` evidence has to be read by a test of the row.
- `PARITY.md` counts checked rows beside done ones and lists the limits; `parity diff` reports both fields.
- `tools/parity-backlog/settle.py` moves what is certain; `backlog.py finish` reads the fields.

## Impact

- `crates/parity`, `docs/parity`, `tools/parity-backlog`, the `parity-update` and `review-change` skills.
- No row changes status.
