# Where ours differs from BDS 1.26.51

What the measuring sessions found that our code or data says otherwise, one line a fact, for the lanes that mend it. A line goes when the row's own test
reads the fixture and passes. "Ours" is the code on `join/wave-3` or the pull request named, read, not run.

| Row | BDS | Ours | Fixture (`crates/unastar-data/data/measured/`) |
|---|---|---|---|
| `mobs.raids`, `minecraft:can_join_raid` | raiders summoned beside a raid can be counted in: the next wave then waits for them, and the bar holds their health; what triggers it is not known | nothing lets others join (#204, read in the code) | `technical/raid_join.json` |
| `mobs.raids` | a raid goes on after a restart, in the same wave with the same raiders | saved with the world (`raid/record.rs`), not compared with the recording | `technical/raid_restart.json` |
| `mobs.raids` | `raid.horn` again every 600 ticks while a wave lives, from a raider's place | once a wave (#204) | `technical/raid_restart.json` |
| `minecraft:boat`, `chest_boat`, `shulker_box`, `banner_pattern` (items, stack size) | 1 | 64 | `stack_sizes.json` |
| `minecraft:unknown` (blocks, network hash) | sent as `0xfffffffe` | 147887818 | seen by the pick session |
| creative block picks (`inventory/pick.rs`) | wall signs, double slabs, crops, lit blocks and the like give their ordinary item; with data, a block with a block actor gives its item with the lore `(+DATA)` | nothing in both cases | `block_picks.json` |
| a walk reported short of its inputs, with a false `pos_delta` (`player_life/authority.rs`, `slowed` and `trusted`) | pulls its own copy to the reported place, 0.005 an input, and ignores the `pos_delta`: its speed stays 0.2159, no correction | takes both at once: the copy's speed becomes the claimed one, up to 4 blocks a tick on each axis, and the next input may then be reported anywhere up to that far ahead and still counts as slower (read in the code, not run) | `technical/claims.json` |
| `ItemStackRequestPacket` (`inventory/engine.rs`) | a take, place or drop of 0 or more than 64 ends the connection (`PacketViolationWarning`, terminating) | the request is refused, the player stays | seen by the random lists (`technical/scenarios/conservation.js`), three times |
| crafting requests (`inventory/engine.rs`, D15) | a craft whose result is taken in part or not at all is `Success`, and the rest is gone | refused, nothing changes. A loss for the player only: whether to copy it is a choice (decision 0111) | `technical/crafts.json` |
| `SwapActionData` with an empty slot | refused: `Failedtovalidatedstslot`, or `Failedtovalidatesrcslot` if the first is empty | swapped | `technical/crafts.json` |
| screens that close with something in the grid or on the cursor (`inventory/mod.rs`, `return_ui_items`) | it stays in the hidden slots until that screen is opened again; `/clear` empties the cursor, not the grids | goes back to the inventory | `technical/crafts.json` |
| `world.fire` (`fire/mod.rs`, `TICK_DELAY`) | the first turn in the tick it is lit, then every (30 to 39) / `randomTickSpeed` ticks, rounded up; at speed 0 never | first after 30 to 39 ticks, whatever the speed | `technical/fire_ages_3.json`, `order_fire.json` |
| frosted ice (#211, `block_update/frosted_ice.rs`) | the first step after 20 to 40 ticks like the others; every wait divided by `randomTickSpeed`, at 0 it never melts | first after 60 to 120 ticks, whatever the speed | `technical/melting_1.json`, `melting_20.json` |
