---
title: zuri_nbt's network reader returns negative numbers one too high
area: protocol
tags: [nbt, zuri_nbt, zigzag, varint, tests, bds-extractor]
date: 2026-12-25
origin: batch 4, fix/wave-4-tests-c
status: current
---

## Context
A test read the position of a lodestone out of the packet the server sends: -60 came back as -59. It looked like a server
that points compasses one block too high.

## What we learned
- `zuri_nbt` 0.4 writes network integers right (`NetworkLittleEndian`), but its reader turns a negative zigzag value `v` into
  `-(v >> 1)`, which is one too high: every negative `Int` and `Long` is off by one. A write and read with it do not agree.
- What clients get is right. What we read with it is not: tests, and `bds-extractor`'s JSON of network NBT
  (`debug_json::nbt_json`), which still uses it.

## How to apply
Read network NBT with `crate::world::block_entity::NetworkReader` (or `unastar_packs::nbt`), never with
`NetworkLittleEndian`. Before you call a negative number in a decoded dump wrong, look at the bytes.
