# The Nether and the End on BDS 1.26.51

Measured on 2026-12-24 on plain BDS (seed 12345) with `tools/bds-sweep/dimensions.py`: its subcommands
name the runs below. Everything is black-box: console answers, what clients were sent, and the worlds BDS
saved, read from copies with `tools/bds-sweep/saved_world.py`. Raw runs stay on the lane machine. Q1, Q2, ... are
the questions of [bds-questions.md](../../openspec/changes/dimensions/bds-questions.md).

## Q5: Nether portal frames (`frames`)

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

## Q4: the `portals` record (`frames`)

The world database keeps every lit portal under the key `portals`: one little-endian NBT compound with an empty
name, in it `data`, in it the list `PortalRecords`. Each entry holds, in this order, `DimId` (int), `Span` (byte, the
width), `TpX`, `TpY`, `TpZ` (int, the lowest portal cell on the west or north side), `Xa` and `Za` (byte, 1 for the
axis). Fixture: `crates/unastar/tests/fixtures/bds_1_26_51_portals.json`. Broken portals leave the list. A `portal` block
set by a command, alone or in a complete frame, gets no entry.

## Q5: which portal a player comes out of (`links`, `builds`, `places`)

**The ideal point.** From the Overworld to the Nether the player's x and z are divided by 8 and rounded down (8.5 to
1, -801 to -101); from the Nether they are multiplied by 8 ((101, 100.5) to (808, 804)). The height stays the
player's, measured at the eyes (feet + 1.62).

**An existing portal** is taken when one of its cells lies within 128 blocks of that point on x and on z, in both
directions: 128 is found, 129 is not, and (127, 127) is found, so the area is a square. The height does not limit it
(60 below was taken). Of several, the nearest in space wins, measured to the nearest cell of the portal's lowest row;
at equal distance the one lit first.

| Portals, as offsets from the ideal point (100, 71.62, 100) | Taken |
|---|---|
| 128 east / 129 east | it / none, a new one is built |
| -129 along x (its second cell is at -128) / -130 | it / a new one |
| 20 east and 20 west, either lit first | west (its nearest cell is 19 away) |
| 20 east and 20 south | the one lit first |
| 20 above and 20 below, either lit first | above (18.4 from the eyes, against 21.6) |
| 20 east, and 8 east 40 above | 20 east |
| 30 east, and 20 east 20 south | the diagonal one (28.3) |

**A new portal** is always 2 x 3 with all 14 obsidian blocks. BDS looks at every column within 16 blocks of the ideal
point, from the roof down, for a spot 4 wide and 3 deep with a solid floor and 4 blocks of air, along x or along z, and takes
the nearest one in space, measured to the middle row of that box; the frame stands on one of its outer rows. Without
such a spot, one 4 wide and 1 deep will do. Height counts like any other distance, so a portal at y -60 leads to y 35 to 97.
Run on 81 places over untouched Nether terrain of seed 12345: 62 of the frames stand on an outer row of such a box, and
the rule above picks the very same frame for 45 of them; the others are mostly a few blocks from it. Not explained yet.
All 81 found a natural spot, so what BDS builds without any (rock, lava sea) was not seen in this run.

