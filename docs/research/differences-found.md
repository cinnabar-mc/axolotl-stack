# Where ours differs from BDS 1.26.51

What the measuring sessions found that our code or data says otherwise, one line a fact, for the lanes that mend it. A line goes when the row's own test
reads the fixture and passes. "Ours" is the code on `join/wave-3` or the pull request named, read, not run.

| Row | BDS | Ours | Fixture (`crates/unastar-data/data/measured/`) |
|---|---|---|---|
| an input whose pitch is no number | thrown away, the player stands still for it | the simulation glides as at a pitch of 90 (`movement-diff simulate`; whether the server lets such an input reach it was not looked up) | `tools/movement-diff/corpus-nan.json` |
| `mobs.raids`, the bar (`mob/raid/mod.rs`) | reaches 42 blocks up from the village's middle, not 43 (64 to the sides, as ours) | 44 | `technical/raid_watchers.json` |
| `mobs.villages`, standings (`mob/village/standing.rs`, `KILLED_CHILD`) | killing a child costs 2, as a grown villager | 5 | `technical/village_standings.json` |
| `mobs.villages`, bounds (`mob/village/settlement.rs`, `JOIN`) | a bed up to 64 blocks outside the bounds joins, 96 from the only bed; at 97 it belongs to none, at 98 it begins its own village | 32 at most | `technical/village_bounds.json` |
| a block set into a player (`unastar-rules/src/movement`, `push_out`) | pushes it out at 0.1 an input, away from the mean middle of the blocks it is in, round a closed side; fills the speed up to 0.1 and never lowers it; the keys still move the player, so a sprint gets through | nothing on `join/wave-6`; the unfinished `feat/movement-pushed` takes the nearest block alone, knows no closed side, and sets the speed, also a higher one, before and after the keys | `testdata/bds-1.26.51-movement-closing.json` (`crates/bds-sweep`), the rule in the movement note |
| a player that a piston, its blocks or a shulker box moves (`redstone/live.rs`, `push_actors`; `blocks.shulker_box`) | BDS moves its own copy of the player, on its own tick, as any other actor; slime gives it a speed of 1.0, honey carries it 0.5 | players are left out: their client is trusted to move itself | `testdata/bds-1.26.51-movement-moved.json` (`crates/bds-sweep`) |
| what a player can stand on (`player_life/authority.rs`) | boats and chest boats (0.455), shulkers (with their lid), a happy ghast (4.0); not minecarts | no actor (read; #131 works on it) | the same |
| `minecraft:villager_v2/behavior.make_love` (`mob/village/love.rs`, `COOLDOWN_TICKS`) | two villagers with bread and two free beds have the second child 330 to 400 ticks after the first. 3 loaves a parent and child, as ours | both rest 6,000 ticks after a birth | `technical/village_children.json` |
| a bat and an NPC where a piston's head only brushes them (`redstone/piston_actors.rs`) | squeezed out sideways until they are clear of the head; straight in front of it and by slime they move as the others | moved ahead like every mob | `mobs/pushed.json`, `pistons`, `aside` |
| a shulker in front of a piston | jumps a whole block in the first half of the push; one on top of it ends a block lower, in the piston's place; its edge and slime leave it | stays | the same |
| a cushion in front of a piston | broken by the head's first half | moved (read) | the same |
| an arrow or trident that sticks in a wall opposite a piston | ends an eighth of a block before the wall, clear of it | pressed an eighth into it | the same, `stuck in the wall opposite` |
| squid and glow squid out of water (`entity/systems/physics.rs`) | gravity and drag twice a tick: `v = ((v - 0.08) x 0.98 - 0.08) x 0.98` | once, like every mob | `mobs/census.json` (`falls`) |
| chicken (`wing_flap_drag`) | the wings brake a tick that began falling; the first tick of a fall goes the whole 0.0784 | from the first tick on (0.047) | `mobs/census.json` (`falls`) |
| cod, salmon, pufferfish, tropical fish, tadpole, dolphin, guardians let go in the air | hop at once: the fish 0.5 up and then 0.1 less each tick without drag, the dolphin and guardians 0.5, the tadpole 0.8; so a fall costs 1 or 2 more | the test takes their AI away: fish then hang in the air (no gravity), the others fall without a hop | `mobs/census.json` (`falls`, `hurt_by_falls`) |
| `minecraft:armor_stand` (movement) | has a movement component of 0.7 | none; it does not walk on either | `mobs/census.json` |
