# Design

## Context

An update is a function of the blocks around the parts of a circuit and of the circuit's own state. When neither changed since an update that did nothing, the next one does nothing.

## Decisions

- Track activity by chunk, not by circuit. A circuit's extent changes with every block and would need splitting; chunks need none, and a part's reach past a border is a constant. Chunks are followed over a border only where both have a part within reach of it, counted as parts come and go.
- Wake circuits from the block-changed event, not only from the changes the circuit is told of. A player's break reached the circuit only because it read everything again. Chunks that load or unload wake those around them.
- What goes on without a change wakes itself: waiting repeaters, pistons that move or are stuck, active sensors, lamps about to go out, held command blocks and container readings that moved on.
- Draw random picks that are passed over too. The numbers left for the next chunk stay the same, so a seeded run gives the same world.
- Keep the full path. Tests decide every update a second time with all circuits awake and compare the outcome, so each replayed recording checks the shortcut. Both share the readings of containers, so tests take those a second time from every part.

## Risks / Trade-offs

A source of change that wakes nothing would leave a circuit as it was. The comparison in tests is the guard; a new kind of power that no block state shows has to wake its chunk. A clock keeps the other circuits of its chunk awake.
