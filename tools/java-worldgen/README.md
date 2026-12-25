# Chunks of the official Java server

Makes the tables that `crates/unastar/tests/java_server_parity.rs` compares the Java-style generator with. They hold
blocks and biomes that the unmodified Java Edition 1.21.11 server generated; nothing of its jar is copied.

```sh
export UNASTAR_JAVA_SERVER_JAR=<server>/versions/1.21.11/server-1.21.11.jar   # server.jar lies in <server>
export JFR=<jdk 25>/bin/jfr                                                  # only if it is not on the path
python plan.py                                    # what to look for: every biome and structure with a parity row
for s in 12345 0 -7046029254386353131; do
  python run.py bare_$s $s bare .cache/java/bare.json     # one server at a time: 1.5 GB, port 25590, 127.0.0.1
  python run.py full_$s $s full .cache/java/full.json
  python extract.py bare_$s; python extract.py full_$s
done
cargo run --release -p unastar --features java-worldgen,worldgen-coverage --example java_server_compare -- .cache/java/raw/*.json.gz
python summary.py                                 # what differs, by pair of blocks and by row
python choose.py target/release/examples/java_server_compare   # writes the fixtures
python rows.py > rows.json                        # the catalog entries of the rows they prove
```

`run.py` writes `eula=true` into the world's own folder: run it only if you accept Mojang's terms. Worlds and raw tables stay in
`.cache/java` (`JAVA_WORLDS` names another place).

## Why these chunks are as they were generated

- **No ticks.** The world is frozen before a chunk is force-loaded. A force-loaded chunk and its eight neighbours still finish their
  postponed fluid and shape updates when they start to tick. The 16 chunks around those are complete and never tick, so only they are
  taken; the updates they still have to do are saved with them.
- **The order is known.** A feature sees what features of neighbouring chunks placed before it, and Java leaves that order to its
  scheduler. The server's own flight recording (`--jfrProfile`) has an event for each chunk it decorates. With one worker thread no two
  overlap, `extract.py` checks that, and the comparison decorates in the same order.
- **Bare worlds** have a data pack that empties each biome's `features`, and no structures: their blocks are noise, water levels, ore
  veins, surface rules and carvers alone.

## The tables

`java_1_21_11_server_<question>.json.gz` in `crates/unastar/tests/fixtures`: `biomes`, `surface` (with the carvers), `features`,
`structures` and `starts`. `choose.py` takes the fewest chunks in which each row occurs three times, over several seeds where
they have it. Each chunk names the rows it is evidence for; the generator entries that write into a chunk come from the
`worldgen-coverage` counters, and count as evidence because the whole chunk is equal.
