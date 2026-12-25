---
status: proposed
date: 2026-12-25
decision-makers: [lane w7-bedrock-overworld]
---

# Let a world say which generator made it, and which version of it

## Context and Problem Statement

The Bedrock-style generator gets a Nether and an End of its own, and seeds its random otherwise than before (from the low half of the
world seed, as BDS does). A world that exists has chunks of the older ones. New chunks from another generator beside them make seams:
cliffs at chunk borders, cut fortresses, portals that lead into other terrain. Nothing in a world said who made it.

## Considered Options

- **The config decides**, as until now. One edited line, or an update, breaks a world.
- **A record in the world**, per dimension: generator, version and seed.
- **Look at the chunks** and find out who made them. Slow, and terrain that was built on says nothing.
- A field in `level.dat`. BDS rewrites that file; whether it keeps a field it does not know is not measured.

## Decision Outcome

Chosen option: a record, `unastar_generators`, beside the level data in the world's database. BDS leaves records it does not know.

- It is written at the first start, before the first chunk, and counts before the config. A start whose config asks for something else
  says so in the log.
- The version goes up when the output changes on purpose. The code keeps what older versions made for as long as it can.
- A world without the record is new (no `level.dat`), BDS's (it has a `BiomeData` record, as every world BDS saved, and unastar writes
  none) or from before the record. New worlds get the newest versions. Worlds of BDS get the Bedrock-style generators with the seed of
  their `level.dat`, a flat one keeps its flat Overworld. Old worlds keep what they had: version 1 of the Bedrock-style Overworld, and
  the Java-style Nether and End.
- A generator this build does not have, or a version it does not know, stops the start.

### Consequences

- Good, because an update or a changed config never makes a seam.
- Good, because a world BDS made goes on as BDS would have made it.
- Bad, because the config's generator and seed count for new worlds only. Who wants others in an old world starts a new one.
- Bad, because old versions have to be kept in the code.
- Bad, because a world BDS saved and an older unastar went on with is taken for BDS's: its Java-style chunks get a seam. An old world of
  ours that BDS opened once is taken for BDS's as well.
- A build without `bedrock-worldgen` makes Java-style terrain in a world of BDS, as before, and writes no record, so that a later build
  with it still gets it right.

### Confirmation

`crates/unastar/src/world/made_by/tests.rs`
(`an_old_a_new_and_a_world_of_bds_get_their_generators_also_after_a_restart`, `a_generator_from_the_future_stops_the_start`).
