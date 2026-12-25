---
status: proposed
date: 2026-12-25
decision-makers: [w7-bedrock-overworld agent]
---

# Take what BDS does not ship from the Java version of its age

## Context and Problem Statement

BDS 1.26.51 has biomes and features that the pinned Java 1.21.11 ([decision 0003](0003-drive-java-worldgen-from-pinned-data.md))
does not know: `sulfur_caves`, `dappled_forest`, sulfur pools and springs. Its packs hold their blocks, rules and parts, but not
where the biomes lie nor what the built-in features do. Where does the Bedrock-style generator get that from?

## Considered Options

- Guess from names and parts, as the sulfur features did until now.
- Move the pinned Java data to 26.3.
- Read Java 26.3's data generator, and import only what is new to BDS as an addition for the Bedrock-style generator.

## Decision Outcome

Chosen option: the addition. Both editions got these biomes in the same releases, and where both have data they agree: the climate
table fits BDS, and the weights of the springs are the same in the packs and in Java. It stays an inference until measured, so
it is marked `provisional` in the parity rows.

### Consequences

- Good, because the Java-style generator and every biome that matches BDS today stay as they are.
- Good, because the addition is small (93 points) and an import script writes it.
- Bad, because two Java versions are in use; when the pin moves to 26.3 or later the addition goes away.
- Neutral: a BDS measurement overrides Java's numbers wherever they differ.

### Confirmation

`biomes_are_where_bds_has_them` and `the_newest_biomes_generate` in `crates/unastar/tests/bedrock_worldgen.rs`. The import script fails
when a pinned point is gone in the newer list.
