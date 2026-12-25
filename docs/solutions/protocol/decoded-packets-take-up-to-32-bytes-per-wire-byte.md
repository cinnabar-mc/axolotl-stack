---
title: A decoded packet takes up to 32 bytes per wire byte, and a borrowed one keeps its batch alive
area: protocol
tags: [memory, denial-of-service, borrowed, valentine, jolyne, inbound, decode]
date: 2026-12-24
origin: "decision 0078, change bound-inbound-memory"
status: current
---

## Context

Inbound queues were bounded by packet count. Turning that into bytes needed the size of a decoded
packet, which no generated type reports.

## What we learned

- **The wire size says little about memory.** An empty string is 1 byte on the wire and 32 in
  memory (`BorrowedStr` and `BedrockString` are both a `Bytes`), so a list of them grows 32 times.
  In protocol 2193, 32 is the most any collection entry takes per byte of its minimum wire size,
  borrowed or owned, with one exception: a `SubChunk` entry (856 bytes, 10 on the wire).
- **A borrowed packet with one non-empty string keeps its whole decompressed batch alive**,
  because the string is a slice of it. `RawPacket::into_compact` copies the packet out first.
- **The ceiling can be read off the generated code.** Every collection in
  `bedrock_versions/v1_26_51/src/borrowed.rs` is decoded through
  `prepare_decode_vec(len, remaining, Some(min))` and reserves exactly `len` entries, so the
  ceiling is the largest `size_of::<Entry>() / min` over all of them (175 in 1.26.51, none without
  a minimum). NBT stays raw bytes. Add up to 31 bytes of allocator overhead per allocation, which
  needs at least two wire bytes, and the packet's own bytes.
- **JSON grows more than packets do.** A tree of values (`serde_json::Value`, or anything serde
  buffers for an `untagged` or `flatten` type) takes up to 72 bytes per character for nested arrays.
  `jsonwebtoken::decode` builds one of `iss` and `aud` whatever the validation says, and one of the
  header's `jwk` before it checks the signature. A struct of plain fields does not grow, except in
  its error: serde repeats a string found in the place of a number, at up to 18 times its size (a
  DEL is written as six characters, into a buffer that doubles). Serde also reads a struct written as
  an array, so a check of what a field may hold must not trust the name before it.
- **`IgnoredAny` accepts any depth.** `serde_json` skips values without recursing, so JSON it has
  validated can still overflow the stack of a recursive parser that reads it next.
- **Per-entry overhead is most of a small message.** A one-byte RakNet message waiting in a `BTreeMap`
  takes about 190 bytes: tree nodes are half full, and the byte is an allocation.
- **Counting messages hides bytes one layer down too.** RakNet's reorder buffers were bounded by
  2,047 messages per channel, and a message is up to 732 KiB.
- A closing RakNet session (`Optimized`) still accepts data for up to five seconds while it
  drains. A session dropped for holding too much has to be removed at once.

## How to apply

- After a protocol update, look for collection entries over 32 bytes per minimum wire byte and
  adjust `DECODED_BYTES_PER_BYTE` or add an exception in `crates/unastar/src/network/inbound.rs`.
  `crates/unastar/tests/inbound_packet_cost.rs` measures the shapes known to be the worst; add new
  ones there.
- Parse what an unverified peer sends into plain structs, check depth before recursing, and measure
  the peak with a counting allocator (`crates/jolyne/tests/login_memory.rs`).
- Charge before decoding, not after: by then the memory is already taken.
