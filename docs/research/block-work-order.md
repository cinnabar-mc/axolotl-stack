# The order of block work per chunk

**BDS, each tick:**
1. Commands and players.
2. The chunks one after the other. Each chunk does all its random ticks, command blocks, scheduled ticks, block actors and pistons, then what the last circuit update decided.
3. Entities.
4. The circuit update, every second tick. It only decides.

**Ours:** entities come first. Then each kind of block work runs over the whole world, random ticks last, and the circuit decides and writes in one step.

**In the code**

| Part | Change | Risk |
|---|---|---|
| New `chunk_work.rs` | One system before the entities that goes through the ticking chunks. Order: shuffled every 20 ticks and when the set of chunks changes; for ticking areas by z, then x. | low |
| `random_ticks.rs` | Called for one chunk at a time, and first instead of last. | low |
| `scheduled.rs`, `falling.rs`, `fire`, sniffer eggs | Their queues are for the whole world and must be split by chunk. | medium; #231 edits `scheduled.rs` |
| `liquids` | Already queued by chunk. It takes the shared order instead of drawing its own every tick, which replaces part of decision 0051. | low |
| `containers.rs`, `utility` | Run by chunk, in a random order within it. Today hoppers run in order of position. | medium |
| `redstone` | `step` is split: decide after the entities, write in the next tick at each chunk's turn. Pistons move to the block actors. | **high** |

**In the recordings**
- **No new recording is needed to start.** `order.json`, `order_redstone.json`, `order_ticks.json`, `chunks.json` and `chunks_player.json` have no test yet and become the proof. `races.json` covers which of two pistons wins.
- **The circuit and piston sweeps are the danger.** They match today because the circuit hides a change from the update of its own tick. If writing moves a tick later, that delay must shrink by the same amount, or every sweep shifts.
- **Liquids:** the cells inside one chunk should not change. The chunk-crossing test needs a new expectation, because an order now holds for 20 ticks.
- **Tests with sand, TNT, hoppers and items** may move by one tick, because blocks then run before entities.

**Not measured:**
- the order of sand, water and other scheduled ticks among themselves
- where fire, campfires and jukeboxes belong
- whether pistons and hoppers share one random order

**How I would build it, on top of #231:**
1. **Trial:** split the circuit in the in-memory bench only and run all circuit and piston sweeps. If they don't stay green, the circuit keeps its place and only the rest moves.
2. **PR A:** the chunk order, random ticks, scheduled ticks and liquids.
3. **PR B:** containers and pistons.
4. **PR C:** the circuit, and block work before entities.

Saving waiting ticks and circuits stays with #231.
