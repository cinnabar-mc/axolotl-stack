# Design

## Context

Bedrock generation shares Java noise, biomes, state mappings and decoration code. Flat and void share chunk storage and actor types with both.

## Decisions

Use one local input directory for both terrain builds. Keeping generated tables in source would redistribute the same data. Cargo tracks the directory and writes only to OUT_DIR. The Java and BDS template sources remain separate. Leave the independent mappings and measurements in the crate.

## Risks and rollout

New default worlds use flat terrain. Reject unsupported generator records before saving or generating chunks. Plant growth that places Java features requires the data feature. Operators must supply local inputs when rebuilding a server for an existing terrain world.
