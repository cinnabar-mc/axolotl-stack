---
title: A block reaction that wakes its neighbours needs a worklist, because one command can line up 32,768 of them
area: server
tags: [liquids, block updates, recursion, stack overflow, concrete powder, fill]
date: 2026-12-24
origin: PR 140 (concrete powder hardening), review finding
status: current
---

## Context

Concrete powder and lava harden the moment they touch water, and a hardened block wakes its
neighbours. Written as calls (harden, wake the six neighbours, harden the next), this passed every
replay of the BDS liquid sweeps, whose cells hold a handful of blocks.

## What we learned

`/fill` and `/clone` write every cell first and run the block updates afterwards, so a sheet of
powder under water is all still powder when its first block is updated. Each block then hardens
inside the wake of the one before: 4,096 levels for 64 x 64 blocks, 32,761 for the 181 x 181 sheet
one `/fill` can write. That overflows the stack, which aborts the server and cannot be caught.

`block_update` caps a pass at 16,384 positions, but each hardened block started a pass of its own,
so the cap never applied.

A plain queue fixes the depth but changes the order in which blocks change, and with it the packets.
A stack of what is left to do keeps the order of the calls: push the block updates, then the wake,
and take the last entry first. The block updates had to become resumable (`Pass::next_change`), as
every block they change wakes liquids before they go on.

Test such a reaction with a sheet of at least 100 x 100 blocks on a thread with a small stack.

## Where it lives

`crates/unastar/src/server/game/liquids/mod.rs` (`Work`),
`crates/unastar/src/server/game/block_update/mod.rs` (`Pass`), `liquids/tests.rs`
(`one_update_hardens_a_whole_sheet_without_nesting`).
