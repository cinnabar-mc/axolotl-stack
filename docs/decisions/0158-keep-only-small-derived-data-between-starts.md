---
status: proposed
date: 2026-12-27
decision-makers: [startup performance lane]
---

# Keep only small derived data between starts

## Context and Problem Statement

A start with local BDS packs and a Java JAR read, checked and compiled everything anew: 0.5 s on a fast desktop and about three
times that on a laptop. Which of it should a second start take from disk?

## Considered Options

- **Everything compiled**: registries, pack tables and templates. Needs a file format for some hundred types, and a changed type
  that keeps its shape would be read wrongly.
- **The winning pack documents**, to skip the overridden layers. Every pack file still has to be looked at to notice a change.
- **What is small and slow to derive**: the Overworld resources of the JAR, and the world spawn.

## Decision Outcome

Chosen option: what is small and slow. Reading each pack once, building only the documents that win and working in parallel brought
the packs to some tens of milliseconds. A cache of them would still have to look at every file and decode what wins.

- The JAR's resources are known by its path, size and times and by the server binary. Reading 56 MB, unpacking the game and hashing it is what is saved.
- The spawn is known by the contents of all its inputs and by the server binary, so new code never meets an old result.
- A start writes nothing before it has succeeded, and no state of the cache can stop one. A checksum only tells that a file is whole:
  resources that do not compile are read from the JAR again.

### Consequences

- Good, because there is no format to keep up with the registries.
- Bad, because a start with packs still decodes them each time.

### Confirmation

`crates/unastar/tests/startup_cache.rs` and the tests of `unastar_packs::cache` and `unastar_noise::runtime`.
