# The shulker and its bullet on BDS 1.26.71

Measured on 2026-12-26 on plain BDS over loopback, black-box: a script pack and a scripted client, `tools/bds-sweep/technical.py`. The scenes and the
scripts that read them are in [shulker-bds-1.26.71/](shulker-bds-1.26.71/) (copied beside the harness's own to be played: `shulkers.js` into
`technical/`, the rest into `technical/scenarios/`; `gametest-*.js` are scenes of `tools/bds-gametest`, for what needs no client). What the tests compare with: `crates/unastar/src/entity/mob/testdata/bds-1.26.71-shulkers.json`.
The recordings themselves are not kept: what is marked † below is a summary written down in the session, with nothing committed to check it by.
How far a shell is open is actor data 64, the side it sits on 65, its cell 67; no script can read them, so the client got a mark every tick.

## The shell

| | BDS 1.26.71 | What was assumed (Java Edition) |
|---|---|---|
| Opens without a target | to 30, one tick in 39.2 ± 0.7 (2,969 openings), for 19, 39 or 59 ticks alike often; in a boat the same | for 20, 40 or 60 |
| Heard | `shulker.open`, `shulker.close` a tick later, at its feet | at once, at its middle |
| Armour | 20 points whenever 64 is 0, from that tick on; none at 30 or 100. 8 damage cost 2.88; a sword's 7 cost 2.38 (†, 20 blows shut and 48 open) | while the lid is down |
| Projectiles † | none hurts a shut one: arrow 0 (open 3), trident 0 (8), llama spit 0 (1), wind charge 0 (1). Arrows and tridents bounce | arrows and tridents only |
| What holds it | a property of the block, not its shape: 495 of 1,227 blocks, each asked under a shulker and over one, in its default state. (Some 40 were asked at its east side as well †; the other sides are taken to be alike.) Not glass, leaves, ice, TNT, glowstone, sea lantern, honey, beacon, slabs either way up; but farmland, path, mud, soul sand, slime, mangrove roots, copper grates, chorus | any whole side |
| What shuts it in | the same blocks before its opening, and a piston, which holds none on its top | anything with collision |
| In its own cell † | glass, slabs, fire, a web: nothing. Water, lava: it teleports. Stone: hurts, and it teleports a tick later | must be air |
| Which side next | down, up, north, south, west, east | the same |
| Teleports | five tries within 8 blocks on each axis: of the hits below 6.3 % made it teleport on open ground (76 of 1,200), 25.5 % between plates †, where nearly every try finds a cell | the same |
| Hurt under half its health | one hit in four, if 14 or less are left (at 14.5: 0 of 200) | the same, under 15 |
| ... and then | **it stays where it is**: `teleport` is heard, it shuts, 65 and 67 show another cell and its own again in the same tick (all 581 times, by script, command and snowball †). On 1.26.51 it was elsewhere afterwards | elsewhere |
| Saved † | neither its side nor how far it is open: a loaded one finds a side again | a tag `AttachFace` |

A bullet that hits an open one lets it "teleport" the same way, and if a cell was found (on open ground 29 of 90 hits) there may be another shulker, in the same
cell, **without a colour**. Of two in one cell each tries to leave every tick, the new one first. The chance is 1 with none or one other near, then a fifth less for
each more: 44 of 46, 44 of 46, 32 of 48, 27 of 46, 18 of 46, 6 of 46, 0 of 46, 0 of 48 with 0 to 7. Others count 4 blocks to the side, not 5, and 8 over it, not 9 (0 of 160 hits with eight at 5 to 8, 35 of 40 at 9).

**Pistons.** New in the 1.26.70 pack is `minecraft:pushable_by_block`, and it does something: a head *and* the blocks it moves take a shulker one cell along, from
all six sides, in the 54 cases of the table. Of the 72 played, 13 are left out because the shulker had left before the push (a piston or a block in its way held it badly), and
five because it was somewhere else by the tick that is read: from the ground up by slime, from the east wall south and north by a head,
from the south wall north and up by a head. On 1.26.51 blocks did not. It looks for a new hold the tick after. If the way is taken (three of each, alike but for one, which stayed where the other two climbed):
a head gets it on top of what is there going east, north and south, leaves it where it is going west and down, and puts it into the block going up, from where it
teleports (†: seen in one of six, the other five were already away). A block comes into its cell and hurts it, and it teleports (`to` is null: no two went the same way; under a ceiling, going east and south, unhurt †, where ours is hurt first); going west and north it gets under what is ahead instead, unless it sat on the ground.

## The bullet

- **Shots**: every `floor(20 + 40 d / 15) + 1` ticks at `d` blocks from its feet to the target's: 32 at 4.2, 42 at 8.2, 58 at 14.2; none at 16 and 17.
- **Start**: one block level toward the target, 0.692 over the shulker's feet, 0.39 if it sits on a wall.
- **Speed**: courses of 0.15 growing by 2.5 % a tick; each tick it turns a fifth of the difference. Exact over 8,000 ticks.
- **Courses**: along one axis for 10, 20, 30, 40 or 50 ticks, or until it is in the target's cell on that axis. A player's cell is that of its **eyes**.
  The first course may be along any axis, also into the open from a wall. Nearer than 2 to the middle of the target's cell it goes straight for a point half the **diagonal** of the target's width and height over that cell's floor
  (†: 15 of 16 kinds of mob within 0.005, and the player. At the creeper it aimed 2.035 up in seven shots, where this says 0.949).
- **Obstacles**: it picks no way whose next cell is not air. On its way it looks for a block that holds a shulker, but always in one place for an axis, as if the axis'
  number were a side's: east and west **below** it, up and down **above** it, north and south to the **north**. So over the ground every way east or west ends after a
  step; northward 27 of 27 turned in the cell before a pillar; southward and westward they flew into one.
- **Target dead or gone**: it falls 0.04 more each tick and keeps its way; the pack says 0.05.
- **Hit** †: 4, Levitation I for 200 ticks, also when it costs nothing (armour stand, shut shulker). It breaks boats and sets off end crystals.
- **Broken** † by a fist (`LevelEvent` 2012, 15, no sound) and by an explosion (nothing shown). Arrows and snowballs pass.
- **Its own shooter** † it never hits: 40 of 40 that came down on theirs went through it to the floor.

## Not measured

How fast the lid moves (it is not sent); how high a bullet aims at a creeper; what one does whose target turns spectator; whether a hit knocks a shulker back (none of 68 sword
blows did †, no other was looked at); how soon a shulker with a target opens again that fled on the spot; a crowd more than 6 below; wither skulls and fireballs at a shell (the harness cannot make them); what holds in other states than a block's default one; how a loaded one looks in its first tick.
