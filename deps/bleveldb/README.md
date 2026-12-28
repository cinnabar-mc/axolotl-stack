# bleveldb

[bleveldb](https://github.com/Blocktopograph/bleveldb) 1.0.0 as published on crates.io, used through
`[patch.crates-io]` like [`bleveldb-sys`](../bleveldb-sys).

License: upstream's `Cargo.toml` says AGPL-3.0-only and its `LICENSE` is the text of the GPL-3.0; both are kept as
published. Modified for this repository on 2026-12-27.

Local changes:
- `DB::suspend_compaction` and `DB::resume_compaction` for backup file holds (`src/tests/suspend.rs`), calling C API additions in [`bleveldb-sys`](../bleveldb-sys/leveldb/NEWS).
- Safe `Cache` and `FilterPolicy` (`Options::block_cache`, `Options::cache`, `Options::bloom_filter`, `Options::filter_policy`) with `Arc`-managed lifetimes so `DB` keeps both alive until after `leveldb_close`.
- `DBIterator` fixes: guard `next_native`/`prev_native` with `valid()`, position fresh iterators in `next()`/`prev()`, return the current element before stepping in `prev()`, expose `key_bytes()`/`value_bytes()`/`status()`, and remove the broken `error` feature referencing a missing `error.rs`.

The tests use no dev-dependencies, so that `cargo test -p bleveldb` works from the workspace root.
