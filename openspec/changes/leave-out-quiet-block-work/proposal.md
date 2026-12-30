# Leave out block work that decides nothing

## Why

Every other tick the circuit read every part of every circuit in a dimension, though most had nothing happen to them. A random pick looked up its block in sub-chunks where nothing ticks, liquids searched the same blocks for a drop hundreds of times, and idle hoppers and furnaces copied their slots. With many players' bases loaded this is most of what block work costs. Decision 0151 already promises that a quiet chunk costs a few map lookups; decision 0041 orders the circuit's update.

## What Changes

- An update of the circuit works through the chunks something stirred in, and those their circuits reach.
- Random ticks draw every pick but look one up only in a sub-chunk that has a block they act on.
- A liquid's search for a drop asks for each block once.
- Hoppers and furnaces with nothing to do are told apart without copying slots.
- Plates are looked for only under actors that stand in one. Work by chunk is kept in faster maps.

## Capabilities

### Modified Capabilities

- `server-authority` bounds block work by what changed.

## Impact

Touches `unastar` only. No parity row moves: tick order, random draws, packets and stored data stay as they were. Out of scope: storage, mob AI and physics, broadcasting and world generation.
