# Where ours differs from BDS 1.26.51

What the measuring sessions found that our code or data says otherwise, one line a fact, for the lanes that mend it. A line goes when the row's own test
reads the fixture and passes. "Ours" is the code on `join/wave-3` or the pull request named, read, not run.

| Row | BDS | Ours | Fixture (`crates/unastar-data/data/measured/`) |
|---|---|---|---|
| `mobs.raids` (systems) | the first wave comes 300 ticks after the raid began | 600 (#204) | `technical/raid_normal.json` |
| `mobs.raids` | the victory bar is sent for 600 ticks | 200 (#204) | `technical/raid_normal.json` |
| `minecraft:ravager/break_blocks` | breaks what is less than 0.1 from its box, standing still too | 0.2 (#214) | `technical/trample.json` |
| `minecraft:ravager/behavior.delayed_attack` | `attack.strong` sounds as the swing begins; the hit, 6 ticks later, has the actor event `StartAttacking` and the sound `attack` | no actor event, one sound, with the hit (#214) | `technical/ravager.json` |
| `minecraft:ravager/ravager_blocked` | a block that stuns the ravager pushes the player 0.6, any other 1.2 | always 1.2 (#214) | `technical/ravager.json` |
| minecarts of every kind (#172, `vehicle/damage.rs`) | a blow takes 8 a point of damage; mends 1 a tick only under 20 of 40 | 10 a point, mends up to 40, like boats | `technical/vehicle_sums.json` |
| `minecraft:tnt_minecart/explode` (#172) | a fall sets it off from 4 blocks on, a crash never | from 3 blocks | `technical/tnt_carts.json` |
| boats (#172, decision 0101) | moved by the server from the keys, by the step in `tools/bds-sweep/boat_model.py`; a reported place counts only within 0.1 | the client's report is taken within a speed bound; 0.04 a tick, 0.9 kept; the client's yaw | `technical/boats.json`, `technical/boat_reports.json` |
| `minecraft:beacon` (#211, `power/beacon.rs`) | reaches 21 blocks (51 on four layers) from its corner to all four sides; an illegal second power is taken as paid and never given | 20 (50) to the north and west; refused | `technical/beacons.json` |
| Frost Walker (#211, `boots.rs`) | freezes a square, 2 blocks and one a level to each side | a circle of that radius | `technical/frost.json` |
| piston, sticky piston, observer, dispenser, dropper, barrel (`placement.rs`, `look_facing`) | the pitch never counts: the block faces up or down only when its middle is less than 2 blocks from the player along x and along z, and it is above the eyes (piston, dispenser, dropper, barrel 0, observer `up`) or its bottom more than 2 below them (1, `down`); else by the yaw | faces by the pitch alone from 45 degrees on | `block_surroundings.json`, `facing` |
| allow, deny and border block, survival player (`operator_blocks`) | refused | placed | `block_clicks.json` |
| daylight detector | has its signal (15 at noon, 14 under a block) within 4 ticks | keeps 0: nothing measures the daylight | `block_clicks.json` |
| lever, bell, amethyst cluster, glow lichen, sculk vein, resin clump, vine, hanging sign on a wall, wooden door, turtle egg, candle, snow layer, cave vine, pale hanging moss (`support::can_place`) | placing needs more of the clicked face than staying does: refused on lower slabs, stairs, carpets, leaves, farmland, fences and the like, each by its own list | placed wherever it would stay | `block_surroundings.json` (being measured) |
| small dripleaf | only on clay and moss, or in water on dirt and the like | on anything | `block_surroundings.json` (being measured) |
| wall torch on the side of a grass block (`support_holders.json`, `torch/east`) | placed | refused: a slip in our table, also for light blue terracotta, light gray wool and concrete (measured again soon) | `block_surroundings.json` (being measured) |
| cocoa on a stripped jungle log | placed | refused | `block_surroundings.json` (being measured) |
| a click with a block on a cauldron, standing (sneaking is being measured) | nothing, whatever the block | to be compared by the test | `block_surroundings.json` (being measured) |
