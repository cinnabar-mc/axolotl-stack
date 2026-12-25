---
title: A packet with a random length came from the compiler, and a built test binary showed it
area: testing
tags: [miscompile, optimisation, encoded_size, conservation, bisect, disassembly]
date: 2026-12-25
origin: batch 4, fix/wave-4-tests-c
status: current
---

## Context
Four random plays died with `ArrayLengthExceeded { declared: 618, available: 26 }` on a request the test client had encoded
itself. The declared number changed from run to run. No protocol code had changed.

## What we learned
- `decode_inner` reports a wrong frame length with the same error as a wrong array. The number available was the whole packet,
  so `encoded_size` and `encode` disagreed, though their source agrees.
- The nightly of `rust-toolchain.toml` (tests at `opt-level` 1) left the `None` tag of the second slot's `dynamic_id` in a swap
  request unwritten, in one large `match` of the test. `encoded_size` adds four times that tag; `encode` only asks whether it
  is 1. The same source in an older binary was right, because the `match` had fewer arms.
- No build was needed: `write_down_what_the_steps_lead_to` plays a file of steps, so an existing test binary could be bisected
  down to one step, and `llvm-pdbutil dump --publics` with `llvm-objdump` showed the missing store.

## How to apply
A number that changes from run to run where nothing is random is unwritten memory: compare an older binary before you search
the source. Build such a value in a small function with `#[inline(never)]`, and look again after a toolchain update.
