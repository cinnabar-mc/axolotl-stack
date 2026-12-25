# Where ours differs from BDS 1.26.51

What the measuring sessions found that our code or data says otherwise, one line a fact, for the lanes that mend it. A line goes when the row's own test
reads the fixture and passes. "Ours" is the code on `join/wave-3` or the pull request named, read, not run.

| Row | BDS | Ours | Fixture (`crates/unastar-data/data/measured/`) |
|---|---|---|---|
| `mobs.raids` (systems) | the first wave comes 300 ticks after the raid began | 600 (#204) | `technical/raid_normal.json` |
| `mobs.raids` | the raid itself rings the village's bell as it begins and every 60 to 110 ticks while a wave is awaited; every villager runs to its bed and stays there until the raid is won | nobody rings it (#204) | `technical/raid_normal.json` |
| villagers and bells (`minecraft:villager_v2`, `behavior.hide`) | a bell a player rings sends every villager of the village to its bed for about 600 ticks; an illager in sight does not | nobody hides | `technical/raid_bell.json` |
| `mobs.raids`, `minecraft:can_join_raid` | raiders summoned beside a raid can be counted in: the next wave then waits for them, and the bar holds their health; what triggers it is not known | nothing lets others join (#204, read in the code) | `technical/raid_join.json` |
| `mobs.raids` | a raid goes on after a restart, in the same wave with the same raiders | not saved (#204) | `technical/raid_restart.json` |
| `mobs.raids` | `raid.horn` again every 600 ticks while a wave lives, from a raider's place | once a wave (#204) | `technical/raid_restart.json` |
| `mobs.raids` | the victory bar is sent for 600 ticks | 200 (#204) | `technical/raid_normal.json` |
| `minecraft:ravager/break_blocks` | breaks what has its own shape less than 0.1 beside its box, standing still too; stems, saplings and flowers only when it stands in their cells | every listed block whose cell is within 0.2 (#214, `life/trample.rs`); the list itself is right | `technical/trample.json` |
| `minecraft:ravager/behavior.delayed_attack` | `attack.strong` sounds as the swing begins; the hit, 6 ticks later, has the actor event `StartAttacking` and the sound `attack` | no actor event, one sound, with the hit (#214) | `technical/ravager.json` |
| `minecraft:ravager/ravager_blocked` | a block that stuns the ravager pushes the player 0.6, any other 1.2 | always 1.2 (#214) | `technical/ravager.json` |
| minecarts of every kind (#172, `vehicle/damage.rs`) | a blow takes 8 a point of damage; mends 1 a tick only under 20 of 40 | 10 a point, mends up to 40, like boats | `technical/vehicle_sums.json` |
| `minecraft:tnt_minecart/explode` (#172) | a fall sets it off from 4 blocks on, a crash never | from 3 blocks | `technical/tnt_carts.json` |
| boats (#172, decision 0101) | moved by the server from the keys, by the step in `tools/bds-sweep/boat_model.py`; a reported place counts only within 0.1 | the client's report is taken within a speed bound; 0.04 a tick, 0.9 kept; the client's yaw | `technical/boats.json`, `technical/boat_reports.json` |
| `minecraft:boat`, `chest_boat`, `shulker_box`, `banner_pattern` (items, stack size) | 1 | 64 | `stack_sizes.json` |
| `minecraft:unknown` (blocks, network hash) | sent as `0xfffffffe` | 147887818 | seen by the pick session |
| creative block picks (`inventory/pick.rs`) | wall signs, double slabs, crops, lit blocks and the like give their ordinary item; with data, a block with a block actor gives its item with the lore `(+DATA)` | nothing in both cases | `block_picks.json` |
| `minecraft:beacon` (#211, `power/beacon.rs`) | reaches 21 blocks (51 on four layers) from its corner to all four sides; an illegal second power is taken as paid and never given | 20 (50) to the north and west; refused | `technical/beacons.json` |
| Frost Walker (#211, `boots.rs`) | freezes a square, 2 blocks and one a level to each side | a circle of that radius | `technical/frost.json` |
| a walk reported short of its inputs, with a false `pos_delta` (`player_life/authority.rs`, `slowed` and `trusted`) | pulls its own copy to the reported place, 0.005 an input, and ignores the `pos_delta`: its speed stays 0.2159, no correction | takes both at once: the copy's speed becomes the claimed one, up to 4 blocks a tick on each axis, and the next input may then be reported anywhere up to that far ahead and still counts as slower (read in the code, not run) | `technical/claims.json` |
| `minecraft:conduit` (#211, `power/conduit.rs`) | takes one monster by chance and stays with it until it is dead; the next one 80 ticks after the last blow | the nearest one at every look, 40 ticks after | `technical/conduits.json` |
| `ItemStackRequestPacket` (`inventory/engine.rs`) | a take, place or drop of 0 or more than 64 ends the connection (`PacketViolationWarning`, terminating) | the request is refused, the player stays | seen by the random lists (`technical/scenarios/conservation.js`), three times |
| crafting requests (`inventory/engine.rs`, D15) | a craft whose result is taken in part or not at all is `Success`, and the rest is gone | refused, nothing changes. A loss for the player only: whether to copy it is a choice (decision 0111) | `technical/crafts.json` |
| `SwapActionData` with an empty slot | refused: `Failedtovalidatedstslot`, or `Failedtovalidatesrcslot` if the first is empty | swapped | `technical/crafts.json` |
| screens that close with something in the grid, in a trade's slots or on the cursor (`inventory/mod.rs`, `return_ui_items`) | it stays in the hidden slots until that screen is opened again; `/clear` empties the cursor, not the grids | goes back to the inventory | `technical/crafts.json`, `trade_left.json` |
| `world.fire` (`fire/mod.rs`, `TICK_DELAY`) | the first turn in the tick it is lit, then every (30 to 39) / `randomTickSpeed` ticks, rounded up; at speed 0 never | first after 30 to 39 ticks, whatever the speed | `technical/fire_ages_3.json`, `order_fire.json` |
| frosted ice (#211, `block_update/frosted_ice.rs`) | the first step after 20 to 40 ticks like the others; every wait divided by `randomTickSpeed`, at 0 it never melts | first after 60 to 120 ticks, whatever the speed | `technical/melting_1.json`, `melting_20.json` |
| fall damage of horses, donkeys, mules, llamas, camels, frogs and goats (`mob/native.rs`, `combat/fall.rs`) | from 8 and 24 blocks a horse or llama loses 1 and 9, a camel 1 and 17, a frog 0 and 16, a goat 0 and 11 | 5 and 21 like every other mob (read in the code) | `mobs/census.json` |
| villagers' trades (#175, `inventory/engine/trade.rs`) | an offer of a tier the villager has not reached is sold to a client that asks for it | refused. A glitch of BDS: whether to copy it is a choice (decision 0111) | `technical/locked_offers.json` |
| the jump key of camels and horses (#169, `mob/mounts/steer.rs`, `jump_share`) | held `n + 1` inputs: charge `10 n`, from 10 on `80 + 20 / (n - 9)`; share `0.4 + 0.4 × charge / 90`, all of it from 90. Held 2, 14 and 40 inputs: 0.44, 0.78, 0.76. During the rest after a dash it does not charge | `0.4 + 0.5 × charge / 90` with `n + 1` for `n` (0.51 for 2 inputs), full however long it is held; charges during the rest too | `technical/camel.json` |
