# Dispatch independent columns and place each vein cell once

## Why

Generation workers that take neighbouring columns wait for each other's decorations. The pool already passed over close requests, but asked for more distance than a decoration needs, so with many workers it found none and fell back to the front of the queue, beside work in progress. Passing over a request also ignored why it was wanted. Within a column, ore veins looked up the same cells once for every sphere that covers them.

## What Changes

- Workers take the first of the next 64 requests of equal need whose decorations no worker makes. A request that is needed more is never passed over for one that is needed less.
- A vein looks at a cell again only while a later sphere could still change it. Blocks, their order, the random and the heights stay the same.

## Capabilities

### Modified Capabilities

- `worldgen-pipeline` says when a worker may pass over a request.

## Impact

Touches the generation pool, ore placement and the block access of the decoration region in unastar. No change to generated chunks, formats or packets.
