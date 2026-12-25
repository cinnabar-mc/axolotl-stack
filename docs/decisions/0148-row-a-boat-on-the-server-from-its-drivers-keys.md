---
status: proposed
date: 2026-12-25
decision-makers: [Jviguy]
supersedes: 0101
---

# Row a boat on the server from its driver's keys, and take the place its client reports only within a tenth of a block

## Context and Problem Statement

[0101](0101-bound-what-a-steering-client-reports-of-its-boat.md) believed any place a boat could have
reached, because nobody had measured how BDS moves a rowed boat. It is measured now
([technical-bds-1.26.51.md](../research/technical-bds-1.26.51.md), V1): BDS moves the boat itself, one step for
every input, from the movement keys alone, and compares the place the client reports with its own. Which parts of
that do we copy, given that a client may lie?

## Decision Drivers

- Honest players on 1.26.51 must see the boat they see on BDS, without corrections.
- A boat must not be a way around the movement judge.
- Values measured on BDS beat every other source.

## Considered Options

1. **Keep 0101:** a bound on the reported speed, the client's yaw.
2. **BDS's rule, whole:** its step, and a place within 0.1 taken on all three axes.
3. **BDS's step and its rule for the place across, with the height always the server's.**

## Decision Outcome

Chosen option: 3.

- The step is `unastar_rules::boat`: the push and turn of each pair of keys, two drags, a stroke every tenth
  input, the harder turn of a slow boat. The paddle flags and the reported yaw do nothing to the boat.
- A place within 0.1 is taken across, and the boat keeps its speed. Up to 0.6 off, a boat without keys creeps
  towards it by 0.005 an input and is corrected after ten inputs; farther off it is corrected at once; after a
  correction five inputs are not judged. BDS's limit for the slower correction lies between 0.5 and 0.9; 0.6 is ours.
- The height is the server's own. BDS takes a reported height within the same 0.1 and starts the fall anew from
  there, so on BDS a client can climb and hover with its boat. That is a way to fly, and an honest client never
  needs it.
- Every input that comes in time is one step. Until riders use the movement's budget of inputs by the clock, that is
  one a server tick with 20 in hand, so a server below 20 ticks a second corrects an honest rower.
- Kept from 0101: the sweep of the whole box against blocks on the
  way to a reported place, one driver, minecarts moved by the server alone, and a boat that drifts once its driver
  was silent for 10 ticks.

### Consequences

- Good, because an honest boat goes as on BDS, to within 0.01 blocks after 80 inputs on water and land.
- Good, because a client that lies gains at most 0.1 blocks an input, as on BDS, and nothing in height.
- Bad, because that 0.1 adds up on BDS and here: a boat may be walked 2 blocks a second without a key.
- Bad, because on ice above one block an input BDS now and then goes 0.06 to 0.09 less far. No rule was found, so
  a fast driver on ice may be corrected there.
- Bad, because the server makes no waves. Its boat lies 0.42 under the surface, in the middle of what BDS's bobs
  between; a client whose waves go farther than 0.1 from that is corrected.

### Confirmation

`crates/unastar-rules/src/boat.rs` replays every rowed trial of `measured/technical/boats.json`;
`crates/unastar/src/entity/vehicle/steer.rs` replays `boat_reports.json`;
`crates/unastar/src/entity/player_life/tests/boats.rs` has honest and lying clients.

## Pros and Cons of the Options

### Keep 0101

- Bad, because its numbers were wrong: a boat of 1.26.51 gains 0.08 an input and not 0.04, so honest players were
  corrected as they set off.

### BDS's rule, whole

- Good, because nothing differs from BDS, for a cheat either.
- Bad, because a boat flies for whoever reports it 0.1 higher every input.
