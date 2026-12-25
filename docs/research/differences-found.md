# Where ours differs from BDS 1.26.51

What the measuring sessions found that our code or data says otherwise, one line a fact, for the lanes that mend it. A line goes when the row's own test
reads the fixture and passes. "Ours" is the code on `join/wave-3` or the pull request named, read, not run.

| Row | BDS | Ours | Fixture (`crates/unastar-data/data/measured/`) |
|---|---|---|---|
| a walk reported short of its inputs, with a false `pos_delta` (`player_life/authority.rs`, `slowed` and `trusted`) | pulls its own copy to the reported place, 0.005 an input, and ignores the `pos_delta`: its speed stays 0.2159, no correction | takes both at once: the copy's speed becomes the claimed one, up to 4 blocks a tick on each axis, and the next input may then be reported anywhere up to that far ahead and still counts as slower (read in the code, not run) | `technical/claims.json` |
| `ItemStackRequestPacket` (`inventory/engine.rs`) | a take, place or drop of 0 or more than 64 ends the connection (`PacketViolationWarning`, terminating) | the request is refused, the player stays | seen by the random lists (`technical/scenarios/conservation.js`), three times |
| crafting requests (`inventory/engine.rs`, D15) | a craft whose result is taken in part or not at all is `Success`, and the rest is gone | refused, nothing changes. A loss for the player only: whether to copy it is a choice (decision 0111) | `technical/crafts.json` |
| `SwapActionData` with an empty slot | refused: `Failedtovalidatedstslot`, or `Failedtovalidatesrcslot` if the first is empty | swapped | `technical/crafts.json` |
| screens that close with something in the grid, in a trade's slots or on the cursor (`inventory/mod.rs`, `return_ui_items`) | it stays in the hidden slots until that screen is opened again; `/clear` empties the cursor, not the grids | goes back to the inventory | `technical/crafts.json`, `trade_left.json` |
| frosted ice (#211, `block_update/frosted_ice.rs`) | the first step after 20 to 40 ticks like the others; every wait divided by `randomTickSpeed`, at 0 it never melts | first after 60 to 120 ticks, whatever the speed | `technical/melting_1.json`, `melting_20.json` |
| fall damage of horses, donkeys, mules, llamas, camels, frogs and goats (`mob/native.rs`, `combat/fall.rs`) | from 8 and 24 blocks a horse or llama loses 1 and 9, a camel 1 and 17, a frog 0 and 16, a goat 0 and 11 | 5 and 21 like every other mob (read in the code) | `mobs/census.json` |
| the jump key of camels and horses (#169, `mob/mounts/steer.rs`, `jump_share`) | held `n + 1` inputs: charge `10 n`, from 10 on `80 + 20 / (n - 9)`; share `0.4 + 0.4 × charge / 90`, all of it from 90. Held 2, 14 and 40 inputs: 0.44, 0.78, 0.76. During the rest after a dash it does not charge | `0.4 + 0.5 × charge / 90` with `n + 1` for `n` (0.51 for 2 inputs), full however long it is held; charges during the rest too | `technical/camel.json` |
| a llama's screen (#169, `mob/mounts/screen.rs`, `contents`) | `InventoryContent` has 2 slots without a chest and 2 + 3 × strength with one | all of the llama's slots | `technical/llama_chest.json` (the packets are in the note, "A llama's slots") |
