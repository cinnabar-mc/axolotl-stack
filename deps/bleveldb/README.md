# bleveldb

[bleveldb](https://github.com/Blocktopograph/bleveldb) 1.0.0 as published on crates.io, with its own license,
used through `[patch.crates-io]` like [`bleveldb-sys`](../bleveldb-sys).

It is here for one change: `DB::suspend_compaction` and `DB::resume_compaction`, which let a backup copy the
files of an open database. They call functions that our `bleveldb-sys` adds to LevelDB's C API (what we changed
in LevelDB itself is at the top of [its NEWS](../bleveldb-sys/leveldb/NEWS)). `src/tests/suspend.rs` tests them.

The tests use no dev-dependencies, so that `cargo test -p bleveldb` works from the workspace root.
