# The Nether and the End on BDS 1.26.51

Measured on 2026-12-24 on plain BDS (seed 12345) with `tools/bds-sweep/dimensions.py`: its subcommands
name the runs below. Everything is black-box: console answers, what clients were sent, and the worlds BDS
saved, read from copies with `tools/bds-sweep/saved_world.py`. Raw runs stay on the lane machine.

## Nether portal frames (`frames`)

One frame per case on the superflat, lit by `/setblock ... fire` unless it says otherwise, and read from
the saved world a few seconds later.

| Case | BDS |
|---|---|
| inner size 2 to 21 wide and 3 to 21 high (2×3, 3×3, 4×5, 2×21, 21×3, 21×21), along x or z | lights |
| 1×3, 2×2, 3×2, 22×3, 2×22, 22×22 | fire only |
| corners missing, or of crying obsidian | lights |
| the whole frame, or one side block, of crying obsidian | fire only |
| a side block missing, a stone in the top row | fire only |
| a torch, stone or water in one inner cell | fire only |
| fire in any inner cell, also in mid-air or in the top row | lights |
| a dispenser with flint and steel facing the bottom inner cell | lights |
| in the Nether | lights |
| in the End | fire only |

The fill has the frame's axis (`portal_axis` `x` for a frame wide along x) and takes the fire's cell too.
A `portal` block set by a command stays, in a complete frame or in none, until a block beside it changes.
A lightning bolt and soul fire in the frame, and a fire charge from a dispenser (it flew through), lit
nothing in the one try each had.

What a change does to a lit 2×3 portal:

| Change | BDS |
|---|---|
| a corner removed | the portal stays |
| a side, top or bottom block removed or replaced by stone or crying obsidian | every portal block goes |
| one portal block replaced by air or water | every other portal block goes |
| water or stone set beside the portal, water flowing against it | it stays |
| one portal block set again with axis `z` or `unknown` | it stays, mixed |

BDS saves each lit portal in the world's `portals` record: dimension, width (`Span`), its lowest corner
cell on the west or north side (`TpX`, `TpY`, `TpZ`) and the axis as `Xa`/`Za`. The records of broken
portals are removed.
