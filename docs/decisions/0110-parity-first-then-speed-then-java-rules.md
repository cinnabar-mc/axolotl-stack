---
status: accepted
date: 2026-12-24
decision-makers: [project owner]
---

# Reach BDS parity first, then optimise without changing behaviour, then add Java rules behind flags

## Context and Problem Statement

Work on parity, on speed and on Java Edition's rules pulls in different directions. While the Nether and the End were
designed, the question came up whether contraptions that depend on odd behaviour (pearl stasis chambers, portal farms)
will work, and by which edition's rules. In which order do we want the three?

## Considered Options

- BDS parity first, then speed, then Java rules as options
- Speed as we go, accepting small differences from BDS
- One mixed rule set of our own with the best of both editions

## Decision Outcome

Chosen option: "BDS parity first, then speed, then Java rules as options", in the owner's words "100% BDS at first, then
make optimizations without changing behaviors, and then Java feature flags".

1. **Parity.** What a player, a farm or a redstone machine can notice is BDS 1.26.51's, quirks included
   ([0013](0013-copy-bds-behaviour-exactly.md)), measured and not assumed ([0014](0014-measure-built-in-facts-from-bds.md)).
   That holds for contraptions as well: the list to confirm is
   [technical-behaviours-to-confirm.md](../research/technical-behaviours-to-confirm.md). A value or rule of ours that
   nobody has measured stays in its row's `provisional` until BDS answered it.
2. **Speed.** A feature may be built fast from the start, but an optimisation never changes what the committed recordings
   show. They are the test: they are replayed before and after. Where BDS itself is slow because of a rule, the rule stays.
3. **Java rules.** Later, as flags that are off by default, one per rule. None is built now.

### Consequences

- Good, because "is this right?" always has one answer that can be looked up on a real server.
- Good, because the recordings that prove parity are the safety net for every later optimisation.
- Good, because a rule that differs between editions is found while it is measured, and can become a flag later. Keep such
  a rule in data or one named place (as `DimensionRules` does), not spread over `if`s.
- Bad, because some behaviour players know from Java stays missing until step 3.
- Limits against hostile clients stay ours in every step ([server-authority](../../openspec/specs/server-authority/spec.md)).

### Confirmation

`review-change` asks for the evidence of a behaviour change, and for the replays of an optimisation.
