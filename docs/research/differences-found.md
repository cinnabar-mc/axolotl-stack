# Where ours differs from BDS 1.26.51

What the measuring sessions found that our code or data says otherwise, one line a fact, for the lanes that mend it. A line goes when the row's own test
reads the fixture and passes. "Ours" is the code on `join/wave-3` or the pull request named, read, not run.

| Row | BDS | Ours | Fixture (`crates/unastar-data/data/measured/`) |
|---|---|---|---|
| `ItemStackRequestPacket` (`inventory/engine.rs`) | a take, place or drop of 0 or more than 64 ends the connection (`PacketViolationWarning`, terminating) | the request is refused, the player stays | seen by the random lists (`technical/scenarios/conservation.js`), three times |
| `SwapActionData` with an empty slot | refused: `Failedtovalidatedstslot`, or `Failedtovalidatesrcslot` if the first is empty | swapped | `technical/crafts.json` |
| `world.fire` (`fire/mod.rs`, `TICK_DELAY`) | the first turn in the tick it is lit, then every (30 to 39) / `randomTickSpeed` ticks, rounded up; at speed 0 never | first after 30 to 39 ticks, whatever the speed | `technical/fire_ages_3.json`, `order_fire.json` |
| frosted ice (#211, `block_update/frosted_ice.rs`) | the first step after 20 to 40 ticks like the others; every wait divided by `randomTickSpeed`, at 0 it never melts | first after 60 to 120 ticks, whatever the speed | `technical/melting_1.json`, `melting_20.json` |
