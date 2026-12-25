# Gameplay values we guessed, measured on BDS 1.26.51

Measured on 2026-12-24 with `tools/bds-sweep` on the superflat world (slot 2, Endstone 0.11.12, or
plain BDS where it says so). Each question had a control case in the same run. "Ours" is the code this
branch started from; nothing in the server was changed here. The jobs are described in the
[harness README](../../tools/bds-sweep/README.md).

## Infested blocks

Data: `crates/unastar-data/data/measured/infested/infested_release.json`.

| How the block goes | Silverfish on BDS | Trials | Ours |
|---|---|---|---|
| creative break (hand, pickaxe, Silk Touch) | none | 23 | none |
| survival break with a pickaxe (the control) | one | 3 | one |
| TNT or creeper | one per block it breaks | 160 blocks in 20 blasts | none |
| `/setblock ... destroy`, `/fill ... destroy`, also `/setblock stone destroy` | one | 45 | none |
| `/setblock` without `destroy` | none | 9 | none |
| `destroy` commands with `doTileDrops` off / on peaceful | none | 45 / 45 | none |
| blasts with `doTileDrops` off / on peaceful | none | 48 blocks in 6 / 24 in 3 | none |
| creeper with `mobGriefing` off | block stays | 24 blocks in 3 blasts | same |

The silverfish comes in the tick the block goes, with full health: the blast that frees it does not hurt it.
Where it stands follows one rule in all 45 command cases and in the survival breaks of
`infested_break.json`: it starts on the block's lowest corner while the block is still there and is pushed
out of it by its half width, 0.2, along x or z, whichever overlap is smaller in single precision; x when
they are equal. So at x = 29, z = 15 it moves along z and at x = 29, z = 21 along x. Ours always moves it
along x.

## Concrete powder and water

Data: `crates/unastar-data/data/measured/liquids/liquids_powder_*.json`; three runs each, all alike.

| Case | BDS | Ours |
|---|---|---|
| set, `/setblock`, clicked or landing with water (a source or flowing) on a side or above | concrete in that tick; the client is sent concrete only | same |
| water only diagonal, only below, or only in the cell the powder takes | stays powder (over open water it falls in) | same |
| water arrives beside or above powder that is there | concrete one tick after the water shows | in the same tick |
| a waterlogged block beside, above or below, its water shut in | stays powder, also after a block update | hardens |
| the same with room for its water to flow out | concrete 11 ticks later, when that water reaches it | hardens at once |
| falling through water | stops and hardens in the first water cell that has water beside or above it: the surface cell of a pool, the second cell of a shaft one block wide; from 1 to 8 blocks up | falls to the bottom, hardens there |
| falling past water in the next column, from air to air | keeps falling | same |
| lava | nothing | same |

Powder set without a block update beside water hardens two ticks later, with its own check for falling.

## Creeper damage

Data: `crates/unastar-data/data/measured/explosions/creeper_hits.json`, `creeper_player.json`.

The falloff is TNT's: `(i^2 + i) / 2 x 7 x 2 x power + 1` with `i = 1 - distance / (2 x power)`, power 3 or 6
charged, a mob's distance less half its width. But the distance starts **1.62 blocks above the creeper's
feet**; TNT's starts at its middle, 0.49 up (measured again as the control). With that, all 72 blasts on
pigs (1 to 6 blocks and two diagonals, 3 each) come out within 0.0005 and all 40 on the player within
0.005, at easy, normal and hard. Ours starts at the creeper's middle, 0.9 up: 29.9 instead of 25.1 at one
block, 9.8 instead of 8.6 at four. At 6 blocks a normal creeper does not hurt the player, ours neither.
The attacker of the damage is the creeper.

## Block light

BDS sends no light levels; wheat, grass and monsters are the sensors. Data:
`crates/unastar-data/data/measured/light/`.

- **Crops.** Wheat in a sealed, roofed cell grows when its own cell has a block light of 9 and never at 8
  (four plants per level, 75 random ticks each), whether the light comes from the side or from above.
- **What a cell takes.** Light entering a cell loses the cell's dampening, at least 1. Wheat needs 11 behind
  one cell of air, glass, oak leaves, slime, honey or powder snow (each takes 1) and 13 behind a hopper
  (3); water between two panes of glass takes 1; oak leaves standing in water take 1, not 2: the larger
  value counts. All as ours.
- **Ice** melts to water at random ticks once its own cell has a block light of 9 (light block of 12 beside
  it, minus its 3), not at 8.
- **Grass** spreads when the cell over the spreading grass block has 9, whatever the dirt has (dirt at 8:
  yes; grass at 8 and dirt at 9: no). A grass block under air does not die in the dark.
- **The sky counts darkened.** Under the open sky wheat grew at noon in 8 of 8 cells and at midnight in 0
  of 8. Ours counts the undarkened sky, so its crops grow all night.
