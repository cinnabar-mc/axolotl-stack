---
status: proposed
date: 2026-12-24
decision-makers: [project owner (delegated)]
---

# Compile every shipped Bedrock feature, not only those the overworld reaches

## Context and Problem Statement

BDS 1.26.51 ships 290 feature definitions. The build compiled the 232 that active overworld rules,
template pools and our built-ins reach. The other 58 belong to the Nether, saplings, bone meal and
`/place feature`. Nobody parsed them strictly, and no test could name a feature, so 125 compiled
features and 114 rules had never run in a test either. Which definitions should the build compile?

## Considered Options

- Compile what the overworld reaches, and add roots as callers appear
- Compile every shipped definition, and emit an index by identifier
- Interpret the unreached definitions at run time

## Decision Outcome

Chosen option: compile every shipped definition. `generated::FEATURES` and `place_feature`, `RULES` and
`run_rule` name them. An unknown key or an unsupported value in any shipped feature now fails the build.
One test runs every feature and every overworld rule on authored terrain with fixed seeds.

### Consequences

- Good, because a new BDS release cannot add a definition we silently misread.
- Good, because `/place feature`, bone meal and a Nether generator find their features compiled.
- Good, because generated chunks cost nothing extra: the index is generic code that only its callers
  instantiate, and `run_pass` calls the rules directly as before.
- Bad, because the generated source grows by the unreached features, and a build with
  `bedrock-worldgen` fails on a definition the overworld would not have needed.

### Confirmation

`crates/unastar_bedrock_codegen/tests/bds_install.rs::the_whole_stack_compiles_to_parseable_rust` and
`crates/unastar/tests/bedrock_features.rs`.
