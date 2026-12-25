# Where ours differs from BDS 1.26.51

What the measuring sessions found that our code or data says otherwise, one line a fact, for the lanes that mend it. A line goes when the row's own test
reads the fixture and passes. "Ours" is the code on `join/wave-3` or the pull request named, read, not run.

| Row | BDS | Ours | Fixture (`crates/unastar-data/data/measured/`) |
|---|---|---|---|
| a walk reported short of its inputs, with a false `pos_delta` (`player_life/authority.rs`, `slowed` and `trusted`) | pulls its own copy to the reported place, 0.005 an input, and ignores the `pos_delta`: its speed stays 0.2159, no correction | takes both at once: the copy's speed becomes the claimed one, up to 4 blocks a tick on each axis, and the next input may then be reported anywhere up to that far ahead and still counts as slower (read in the code, not run) | `technical/claims.json` |
| `ItemStackRequestPacket` (`inventory/engine.rs`) | a take, place or drop of 0 or more than 64 ends the connection (`PacketViolationWarning`, terminating) | the request is refused, the player stays | seen by the random lists (`technical/scenarios/conservation.js`), three times |
| crafting requests (`inventory/engine.rs`, D15) | a craft whose result is taken in part or not at all is `Success`, and the rest is gone | refused, nothing changes. A loss for the player only: whether to copy it is a choice (decision 0111) | `technical/crafts.json` |
| screens that close with something in the grid, in a trade's slots or on the cursor (`inventory/mod.rs`, `return_ui_items`) | it stays in the hidden slots until that screen is opened again; `/clear` empties the cursor, not the grids | goes back to the inventory | `technical/crafts.json`, `trade_left.json` |
| squid and glow squid out of water (`entity/systems/physics.rs`) | gravity and drag twice a tick: `v = ((v - 0.08) x 0.98 - 0.08) x 0.98` | once, like every mob | `mobs/census.json` (`falls`) |
| chicken (`wing_flap_drag`) | the wings brake a tick that began falling; the first tick of a fall goes the whole 0.0784 | from the first tick on (0.047) | `mobs/census.json` (`falls`) |
| cod, salmon, pufferfish, tropical fish, tadpole, dolphin, guardians let go in the air | hop at once: the fish 0.5 up and then 0.1 less each tick without drag, the dolphin and guardians 0.5, the tadpole 0.8; so a fall costs 1 or 2 more | the test takes their AI away: fish then hang in the air (no gravity), the others fall without a hop | `mobs/census.json` (`falls`, `hurt_by_falls`) |
| `minecraft:armor_stand` (movement) | has a movement component of 0.7 | none; it does not walk on either | `mobs/census.json` |
