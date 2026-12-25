# bleveldb

[bleveldb](https://github.com/Blocktopograph/bleveldb) 1.0.0 as published on crates.io, used through
`[patch.crates-io]` like [`bleveldb-sys`](../bleveldb-sys).

License: upstream's `Cargo.toml` says AGPL-3.0-only and its `LICENSE` is the text of the GPL-3.0; both are kept as
published. Modified for this repository on 2026-12-24.

It is here for one change: `DB::suspend_compaction` and `DB::resume_compaction`, which let a backup copy the
files of an open database. They call functions that our `bleveldb-sys` adds to LevelDB's C API (what we changed
in LevelDB itself is at the top of [its NEWS](../bleveldb-sys/leveldb/NEWS)). `src/tests/suspend.rs` tests them.

The tests use no dev-dependencies, so that `cargo test -p bleveldb` works from the workspace root.
