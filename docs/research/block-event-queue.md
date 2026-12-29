# The queue of waiting blocks on BDS 1.26.51

Most blocks that act "in so many ticks" wait in a list of their chunk. Measured from outside on 2026-12-25: a script pack sets blocks and reads them each tick, the world is saved and its records are read. Every group
was played twice, and both runs agree but for what is random. Players had said that BDS does 100 a tick and chunk; the rest was not known.

Fixtures: `crates/unastar-data/data/measured/technical/event_queue*.json`, `crates/unastar/src/server/game/chunk_work/testdata/bds-1.26.51-event-queue-saved.json`.
Scenes: `tools/bds-sweep/technical/scenarios/event_queue*.js`. Living coral dies 45 ticks after it was set, so a field of it set in one tick is due in one tick.

| Question | BDS |
|---|---|
| How many | **100 a tick in each chunk**: of 101 corals one dies a tick later, 1,000 take ten ticks. 250 each in two chunks: 200 a tick |
| Which count together | sand, anvils, dragon eggs, concrete powder, water, lava, coral, wooden buttons, wooden plates, tripwire, targets, lamps going out, observers that end their pulse, droppers, crafters, copper bulbs, scaffolding, sugar cane, cactus, bamboo, chorus, twisting vines, bubble columns, composters, dripleaves |
| Which do not | repeaters, comparators, redstone torches, pistons, daylight detectors, paths under a block, random ticks |
| Fire | a list of its own with **its own 100** (1,000 fires have their first turn over ten ticks, beside a busy field or not) |
| Order | that of a **binary heap by the due tick alone**. Of waits that end in one tick the order follows from their places in the heap: `0 2 6 14 30 62 126 157-249` are the first hundred of 250 |
| What a batch makes wait | goes in after the whole batch. A dead coral waits 45 ticks once more, for nothing, and that moves others |
| One block that asks twice | waits twice, and takes two places. **Lava told of a change every tick flows every tick**, 30 ticks later; told once, every 30 |
| A block that is gone | its wait takes its place and does nothing. The same block set there again answers to the old wait; another kind of coral does not |
| A chunk taken away with a backlog | goes on where it was, 100 a tick, in the same order |
| A stop in the middle | the same. The record 0x33 is the heap's array: 3,000 waits in 346 kB, 20,082 (a floor of sand told 80 times) in 2 MB, each block up to 79 times |

With that rule a few lines of code foretell every scene block by block (`chunk_work/queue/tests.rs`).

**Not measured**
- which of the two lists has its turn first;
- a chunk that is loaded and does not tick (one that is unloaded was; L2 of [the technical page](technical-bds-1.26.51.md) has overdue ticks of both);
- portals, kelp, sculk sensors, stone buttons, frosted ice, leaves; whether BDS has a limit above 20,082;
- how many waits BDS makes for each change of a liquid or a plant. Ours asks where it did before.
