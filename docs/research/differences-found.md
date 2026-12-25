# Where ours differs from BDS 1.26.51

What the measuring sessions found that our code or data says otherwise, one line a fact, for the lanes that mend it. A line goes when the row's own test
reads the fixture and passes. "Ours" is the code on `join/wave-3` or the pull request named, read, not run.

| Row | BDS | Ours | Fixture (`crates/unastar-data/data/measured/`) |
|---|---|---|---|
| `mobs.raids` (systems) | the first wave comes 300 ticks after the raid began | mended in #226 by this value; the row waits for the fixture | `technical/raid_normal.json` |
| `mobs.raids` | the victory bar is sent for 600 ticks | mended in #226 by this value; the row waits for the fixture | `technical/raid_normal.json` |
| `minecraft:ravager/break_blocks` | breaks what is less than 0.1 from its box, standing still too | mended in #226 by this value; the row waits for the fixture | `technical/trample.json` |
| `minecraft:ravager/behavior.delayed_attack` | `attack.strong` sounds as the swing begins; the hit, 6 ticks later, has the actor event `StartAttacking` and the sound `attack` | mended in #226 by this value; the row waits for the fixture | `technical/ravager.json` |
| `minecraft:ravager/ravager_blocked` | a block that stuns the ravager pushes the player 0.6, any other 1.2 | mended in #226 by this value; the row waits for the fixture | `technical/ravager.json` |
| `minecraft:boat`, `chest_boat`, `shulker_box`, `banner_pattern` (items, stack size) | 1 | 64 | `stack_sizes.json` |
| `minecraft:unknown` (blocks, network hash) | sent as `0xfffffffe` | 147887818 | seen by the pick session |
| creative block picks (`inventory/pick.rs`) | wall signs, double slabs, crops, lit blocks and the like give their ordinary item; with data, a block with a block actor gives its item with the lore `(+DATA)` | nothing in both cases | `block_picks.json` |
| `minecraft:beacon` (#211, `power/beacon.rs`) | reaches 21 blocks (51 on four layers) from its corner to all four sides; an illegal second power is taken as paid and never given | mended in #226 by this value; the row waits for the fixture | `technical/beacons.json` |
| Frost Walker (#211, `boots.rs`) | freezes a square, 2 blocks and one a level to each side | mended in #226 by this value; the row waits for the fixture | `technical/frost.json` |
| a walk reported short of its inputs, with a false `pos_delta` (`player_life/authority.rs`, `slowed` and `trusted`) | pulls its own copy to the reported place, 0.005 an input, and ignores the `pos_delta`: its speed stays 0.2159, no correction | takes both at once: the copy's speed becomes the claimed one, up to 4 blocks a tick on each axis, and the next input may then be reported anywhere up to that far ahead and still counts as slower (read in the code, not run) | `technical/claims.json` |
