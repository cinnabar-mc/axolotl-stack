# Where ours differs from BDS 1.26.51

What the measuring sessions found that our code or data says otherwise, one line a fact, for the lanes that mend it. A line goes when the row's own test
reads the fixture and passes. "Ours" is the code on `join/wave-3` or the pull request named, read, not run.

| Row | BDS | Ours | Fixture (`crates/unastar-data/data/measured/`) |
|---|---|---|---|
| squid and glow squid out of water (`entity/systems/physics.rs`) | gravity and drag twice a tick: `v = ((v - 0.08) x 0.98 - 0.08) x 0.98` | once, like every mob | `mobs/census.json` (`falls`) |
| chicken (`wing_flap_drag`) | the wings brake a tick that began falling; the first tick of a fall goes the whole 0.0784 | from the first tick on (0.047) | `mobs/census.json` (`falls`) |
| cod, salmon, pufferfish, tropical fish, tadpole, dolphin, guardians let go in the air | hop at once: the fish 0.5 up and then 0.1 less each tick without drag, the dolphin and guardians 0.5, the tadpole 0.8; so a fall costs 1 or 2 more | the test takes their AI away: fish then hang in the air (no gravity), the others fall without a hop | `mobs/census.json` (`falls`, `hurt_by_falls`) |
| `minecraft:armor_stand` (movement) | has a movement component of 0.7 | none; it does not walk on either | `mobs/census.json` |
| four ready spruce or jungle saplings, bone meal | the giant tree 25 times in 468 clicks, dark and pale oaks 237 in 464; why so rarely is not known | 0.45 for all | `plants/bone_meal.json` |
| liquids of new terrain (`world.liquids`) | what the generator left running goes on when the chunk first ticks: water every 5 ticks, lava every 30, in 18 of 128 chunks; open sources stay; bubble columns rise from the magma a block a tick | not copied (the row's `gaps`) | `liquids_settling.json` |
