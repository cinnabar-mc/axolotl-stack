---
status: proposed
date: 2026-12-24
decision-makers: [project owner (delegated)]
---

# Grow saplings with the Java-style generator's tree features

## Context and Problem Statement

Saplings, azaleas, mushrooms and fungi grow into trees, and bone meal on nylium and moss places
plants, in any world. The world generators already have these features twice. Which of the two do
growing plants use, and how does a feature written for chunk generation change a live world?

## Decision Drivers

- Every build must grow trees. CI and default builds have no BDS install.
- No third set of tree shapes beside the generators'.
- Light, neighbours, redstone and clients must see the change like any other.
- A tree must not load chunks, or appear in part.

## Considered Options

1. **The Java-style features** (`unastar_noise::features`), compiled from committed data into
   every build.
2. **The Bedrock-style features** (`world/generator/bedrock/features`), compiled from a local BDS
   install and only with the `bedrock-worldgen` feature.
3. **Hand-written shapes** for growing trees.

## Decision Outcome

Chosen option: 1. The feature runs on an overlay of the live blocks (`server/game/growth/trees.rs`)
that translates Bedrock states to Java ones and keeps what the feature writes. If the feature fits
and every cell it read is loaded, the new blocks go through the normal block writes and block
updates; otherwise nothing changes.

Java Edition has a separate feature for each kind of sapling, which also settles which tree grows
from one sapling and which from four.

### Consequences

- Good, because every build and CI grow the same trees, and one implementation serves both uses.
- Good, because a tree is all or nothing, also beside chunks that are not loaded.
- Bad, because the shapes are Java Edition's. Whether BDS grows the same ones is not measured; the
  sapling rows list it as provisional.
- Bad, because poplar has no Java Edition 1.21.11 tree, so its sapling does not grow yet.
- Neutral: a build with `bedrock-worldgen` could pick option 2 for its trees later, behind the
  same overlay. Its shapes are not measured against BDS either.

### Confirmation

`growth/tests.rs` grows every wood, the giant trees, and a sapling beside an unloaded chunk;
`growth/tests/live.rs` grows one in a running server and checks that the player is shown it.
