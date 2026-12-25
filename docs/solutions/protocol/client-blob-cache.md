---
title: The client blob cache as BDS 1.26.51 runs it, and how unastar should copy it
area: protocol
tags: [chunks, blob-cache, level-chunk, sub-chunk, measurement, handover]
date: 2026-11-12
origin: OpenSpec change protocol-packet-limits
status: current
---

## Context

A client that sends `ClientCacheStatus(true)` asks for chunks by blob hash. unastar does what BDS
does for `LevelChunk` and, for sub-chunks, what Mojang's sub-chunk notes say
(`crates/valentine_gen/bedrock-protocol-docs/additional_docs`), which no capture confirms yet.

## What we measured

`protocol_probe.py cache` (round 2) and `cache-miss` (2026-11-12), one session each with
`--blob-cache`; fixtures in `crates/bds-extractor/captures/1.26.51/protocol/cache` and
`cache-miss`. `cache-miss` sends `!blob-status missing=seen`: every blob id its `LevelChunk`s named.

- BDS keeps sub-chunk request mode. Each `LevelChunk` has `cache_enabled`, exactly one
  `cache_metadata` entry and the one-byte payload `00` (no border blocks).
- The blob is the payload the same chunk carries without the cache, minus that final border-block
  byte: 101 of 101 chunks of the same seed and position compared equal (`cache-miss` against the
  uncached `pick-data` run).
- The blob id is XXH64 with seed 0 of the blob bytes (101 of 101). `twox-hash` is already in the
  lockfile.
- A `ClientCacheBlobStatus` listing all 101 ids as missing was answered with one
  `ClientCacheMissResponse` holding all 101 blobs (552 to 10838 bytes each), in the order of the
  request. With unknown ids (round 2) the response is empty.
- Not measured: sub-chunk responses in cache mode (the extractor sends no `SubChunkRequest`), what
  BDS does with `found` ids, and how long it keeps blobs for a client.

## How unastar does it

- `world::ecs::blob_cache::BlobCache` is on the player while the client claims a cache. jolyne
  hands the claim over with the packets it held back during the login, so the first columns may
  still go out whole.
- `EncodedColumn` hashes its biomes (without the border byte) and each sub-chunk once per chunk
  revision, away from the tick.
- An id is only sent when its blob fits what the client may owe an answer for (1 MiB, 4096 blobs and as
  many sub-chunks);
  otherwise that packet carries the terrain. So nothing is thrown away that a client may still ask
  for, and one that never answers costs a bounded amount and falls back to whole chunks.
- The bound also keeps a client that asks for everything at once below the transport's queue limit:
  a blob's bytes leave outside the send window, which charged them when the id was sent.
- Duplicate ids are normal (flat biomes, equal sections). A blob is forgotten when the client has it
  or was sent it; a second request for it gets nothing, as public servers do.
- **A blob is as old as its offer.** A block that changes between the offer and the client's answer
  goes out as an `UpdateBlock` first and the old terrain after it: a ghost block. So the cache keeps
  which sub-chunks a blob stood for, and after sending it the server compares it with the sub-chunk
  as it is now and sends the blocks of both layers and the block actors that differ
  (`Chunk::changes_since`).
- **A full outbound queue refuses packets** (`PlayerSession::send` returns `false`). A blob stays owed
  until its packet was taken and is tried again each tick; forgetting it first left a hole for good.

Still to measure on BDS: a cached `SubChunk` answer. Add `SubChunkRequest` to the extractor's input
stream and rerun `cache-miss`; compare `cache_enabled`, `blob_id`, the payload beside it, and what
an all-air section carries.
