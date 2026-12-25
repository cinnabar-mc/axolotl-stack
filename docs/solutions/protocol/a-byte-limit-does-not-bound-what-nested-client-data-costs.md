---
title: A byte limit does not bound what nested client data costs to read
area: protocol
tags: [nbt, json, recursion, stack overflow, memory, items, skins, untrusted input]
date: 2026-12-24
origin: "PR #135 (04bde1fb, 29765e0a, 6bc56071, a0aad009)"
status: current
---

## Context

Clients send data that nests: item NBT in every transaction, the skin's geometry JSON in the login.
Both were already limited in bytes, and both reached readers that call themselves for each level.

## What we learned

- A thread that runs out of stack ends the whole process. It is not a panic, so `catch_unwind`, a
  task boundary or a per-player error path does not contain it. Depth has to be checked **before**
  the first recursive reader, by a walk that uses a `Vec` instead of calls.
- Depth alone is not enough. A list of bytes costs one byte per entry on the wire and more than a
  hundred once read into a tree, so the number of tags needs its own limit.
- Look for the *second* reader. The transaction parser was fine; the reader that overflowed was the
  one that looks for an enchantment much later. Judge the data once, where it enters.
- Comparing is cheaper than reading: data that equals the stored item byte for byte needs neither
  a copy nor a parse. One packet of 36 actions made 36 copies of what the client sent.
- Test with data just below and just above each limit, and with nested *lists* as well as compounds;
  a list level costs only five bytes.

## Where it lives

`crates/unastar/src/item/user_data.rs` (`fits`, `is_stored`),
`crates/unastar/src/server/game/roster/skin.rs` (`MAX_JSON_DEPTH`).
