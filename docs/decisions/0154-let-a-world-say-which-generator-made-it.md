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
  The Bedrock-style one is at 3 since 2026-12-26: BDS's own biome borders, caves and ravines in the Overworld
  (`docs/research/bedrock-same-seed-overworld.md`). Worlds of version 1 and 2 keep biomes of 4 x 4 x 4 blocks and the first
  carvers, checked by the hashes of `worldgen_output_hash_bedrock_version_2.json`.
- A world without the record is new (neither `level.dat` nor saved chunks), BDS's (it has the record `AutonomousEntities`, as all 68 worlds recorded of BDS
  1.26.51 in the captures of `tools/bds-sweep/dimensions.py`, and unastar writes none) or from before the record. New worlds get the newest versions. Worlds of BDS get the Bedrock-style generators with the seed of
  their `level.dat`. A flat one keeps its flat Overworld. An old world configured for Bedrock keeps version 1 and Java secondary dimensions.
- The flat default cannot replace legacy terrain. Unastar restores Java terrain from the seed in `level.dat`. If the file is missing
  and saved chunks have no recognizable flat floor, startup stops until the original generator and seed are supplied.
- A flat world without the record is known by its chunks, before anything else is asked: the flat generator's first version had its
  bedrock at y 0, the second has it where BDS does. The first of at most 64 saved chunks with bedrock and dirt on it, at one of the two
  heights, tells. So neither a missing `level.dat`, nor a start of BDS, nor another generator in the config moves the ground by 64
  blocks. Looking at the chunks was turned down for terrain; a flat floor is there to be seen. The answer goes into the record.
- A server that runs the Nether or the End alone makes other terrain there than beside an Overworld, so that has fields of its own
  (`NetherAlone`, `TheEndAlone`). A field the record lacks is settled as in a world without the record.
- A generator this build does not have, or a version it does not know, stops the start.

### Consequences

- Good, because a changed config makes no seam, and an update only where a mend is let into old worlds on purpose.
- Bad, because the first version is not kept whole: snow, icebergs, pillars, camps and two biomes of 2026-12-25 come to old
  Bedrock-style worlds too. What is kept is what would move every cave and feature: the seed of the random.
- Good, because a world BDS made goes on as BDS would have made it.
- Bad, because the config's generator and seed count for new worlds only. Who wants others in an old world starts a new one.
- Bad, because old versions have to be kept in the code.
- Bad, because a world BDS saved and an older unastar went on with is taken for BDS's: its Java-style chunks get a seam. An old world of
  ours that BDS opened once is taken for BDS's as well, but for a flat one.
- A non-flat BDS world needs `bedrock-worldgen`. A legacy flat world of ours keeps the Java Nether and End with seed 0
  and needs `java-data`. A failed start leaves the generator record untouched.

### Confirmation

`crates/unastar/src/world/made_by/tests.rs`
(`an_old_a_new_and_a_world_of_bds_get_their_generators_also_after_a_restart`, `a_generator_from_the_future_stops_the_start`,
`an_old_flat_world_is_known_by_its_chunks`, `other_chunks_make_no_old_flat_world`,
`legacy_java_terrain_keeps_the_saved_seed_in_every_dimension`, `incomplete_legacy_terrain_stays_unrecorded`, `terrain_without_level_data_refuses_the_flat_default`).
