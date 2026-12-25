# Design: block light

## When and where

Decision 0076 has the options and the reason. Light is stored per sub-chunk for the ones somebody
read near; a read settles what lies within 14 blocks and answers from storage.

## Why settling the reach is enough

Every lit cell is backed by a chain of neighbours, each at least one level brighter, ending in an
emitter or in a cell whose write is logged but not followed. The chain of a cell has at most 14
steps, and all writes within that distance were followed, so it ends in an emitter: no cell is too
bright. Every cell on the way from an emitter that can light the position is lit and up to date, so
none is too dark. Changes further away stay logged until somebody reads near them.

A column a flood had to pass by, because its chunk was away or replaced, is marked as not
followable, so it is lit again even if the same chunk comes back.

## Following a change

Unlight, brightest first: put out the changed cells and every dimmer neighbour in turn. The order
matters for cost, not for the result: last in, first out visited 6,384 cells for a removed torch,
brightest first 3,304. Then each put-out cell beside light that stayed takes the best of its own
emission and its neighbours' light, and light spreads again, brightest first.

## Where the vanilla rules are

Propagation is described in `world/light/mod.rs`, the levels of crops and grass are two constants in
`server/game/random_ticks.rs`, those of mobs are in `entity/mob/constants.rs`. The unmeasured ones
are `provisional` in `docs/parity`.
