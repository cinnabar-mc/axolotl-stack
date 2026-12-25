# What BDS 1.26.51 must answer

Most blocking first. Each question is a scenario to run, what to read from it, and where the answer goes. The answers
belong in `docs/research/dimensions-bds-1.26.51.md` and in committed captures; the odd ones also in
`docs/quirks/bds.md`. Until a question is answered, its lane uses the published value and lists it under the row's
`provisional`.

**State** of branch `parity/measure-dimensions` at `e52b77d5` (2026-12-24):

- Answered, in its `docs/research/dimensions-bds-1.26.51.md`: which frames light and by what, what ends a portal (the
  first half of Q5), and the fields of the `portals` record (most of Q4). Design.md, 9 uses both.
- Being measured (`tools/bds-sweep/dimensions.py`): `travel` (Q1, parts of Q3 and Q10), `travellers` (Q7, part of Q6),
  `terrain` (Q23).
- Everything else is open.

Setup unless a question says otherwise: seed 12345, survival player `A` and observer `B`, natural spawning, random ticks
and weather off, packets of both clients recorded.

## Blocks lane 2 (nobody can change dimension without these)

**Q1. The exchange.** `A` stands in the Overworld at noon in rain, with a helmet on, Speed II for 10 minutes, 13 health
and a spawn point set. `B1` watches from 5 blocks away, `B2` stands at the target. `execute in nether run tp A 0 100 0`.
`A` answers at once. Then Nether to End, End to Overworld.
- Every packet to `A` in order, until 100 ticks after its loading screen ended: `ChangeDimension` (position: feet or
  eyes, `respawn`, loading screen id and how ids count), whether BDS sends a `PlayerAction` acknowledgement itself,
  `PlayStatus`, `MovePlayer`, `NetworkChunkPublisherUpdate`, the first `LevelChunk` (before or after the answer?).
- What is sent again: attributes, effects, abilities, inventory, actor data, clock, rain, spawn position, game rules.
- What `B1` and `B2` see, and in which tick.
- The runtime and unique id of `A` before and after.
- Goes to `dimension/travel/exchange.rs`.

**Q2. Chunks of the other dimensions.** The `LevelChunk` and `SubChunk` packets of one Nether and one End column with
blocks up to the top, and of an empty End column.
- Number of biome sections in the payload (8 and 16?), the sub-chunk request limit and what it counts from, the y of the
  lowest requested sub-chunk, height maps of the lowest and highest section.
- Goes to `world/ecs/streaming.rs`, `world/chunk.rs`.

**Q3. Clients that answer badly.** *Answered*, and built in `dimension/travel/exchange.rs`; left over: what a vanilla client
itself sends around its loading screens (at the join, a travel and a respawn), and whether BDS drops more than inputs
before the acknowledgement. As Q1, but `A` (a) never answers, (b) answers after 200 ticks, (c) sends the
acknowledgement but no loading screen, (d) the other way round, (e) keeps sending inputs with its old position. And
without any travel: (f) an acknowledgement, (g) a loading screen start.
- Does BDS move `A` by its inputs, let mobs and `/damage` hurt it, show it to `B2`, or disconnect it? When does it give up?
- A `SubChunkRequest` naming the old dimension after the change: the result code.
- Goes to `Arriving` and the limits table of design.md.

## Blocks lanes 3 and 4 (portals and saving)

**Q4. What is saved.** *The `portals` record is answered*: dimension, `Span`, the lowest corner cell on the west or north
side in `TpX`, `TpY`, `TpZ`, and the axis in `Xa` and `Za`; entries of broken portals go. Still open: the exact type and
order of the fields (a committed record as a fixture); whether a portal block set by a command gets an entry; and, after a
player and a cow went through, every field of their records that names a dimension, a portal or a cooldown.

**Q5. Frames, linking, building.**
- *Frames are answered* (sizes, corners, crying obsidian, what lights them, what ends a portal). Left over: a player's flint
  and steel and fire charge with their sounds, and lightning, soul fire and a dispenser's fire charge, which had one try each.
- Link: walk through a lone portal at (800, 70, 800), then (-801, 70, 799). Where does the player come out, to the block?
- Range: two Nether portals 10, 16, 17, 60, 128 and 129 blocks from the ideal point, and two at equal distance that
  differ in y. Which one is taken? The same from the Nether to the Overworld.
- Building: into solid netherrack, over the lava sea, under the roof at y 120, over a 1-wide ledge, at the edge of an
  unloaded area. Position, axis, the platform it adds, the blocks it clears.
- Where in the portal the player comes out, and with which rotation and velocity, when it entered at the edge of a 4-wide
  portal along x and the target runs along z.

**Q6. Waiting.** Ticks from the first tick inside to `ChangeDimension`: survival, creative, adventure, sneaking, in a
minecart. Leave for one tick at half the wait and come back. After an arrival, stay inside for 30 seconds; step out and
in again after 1, 10, 100 and 300 ticks. Stand in a portal, disconnect, join again.

## Blocks lane 6 (actors)

**Q7. Who travels.** Into a lit portal: item, XP orb, arrow, snowball, primed TNT, falling sand, boat with a player and
a pig, minecart, a ridden saddled pig, a cow on a lead, a sitting and a following wolf, a zombie chasing `A`, an armour
stand, an ender dragon. For each: does it go, after how many ticks, does it come back by itself, and which of unique id,
health, age, effects, name, item count, velocity, target and owner it keeps. Two actors in the same tick: order and place.

**Q7b. Projectiles and their throwers.** Each with the thrower's packets and the saved records.
- Thrown into a lit Nether portal, an End portal and a gateway: ender pearl, snowball, splash potion, wind charge, arrow,
  trident with Loyalty, fishing hook. Does it come out, where, how fast, and does it still know its thrower?
- A pearl lands in the Nether while its thrower stands in the Overworld, and the other way round: is the thrower pulled
  across (which packets, in which order, fall damage, cooldown), does it stay, does the pearl vanish?
- A pearl held up by a bubble column (soul sand, water, a trapdoor above): how it floats and for how long. The trapdoor
  closes (a) with the thrower 20 blocks away, (b) 300 blocks away with a second player at the pearl, (c) after the
  pearl's chunk was unloaded and loaded again, (d) after the thrower left and joined, (e) after a server restart, (f)
  after the thrower died and respawned, (g) with the thrower in the Nether, (h) after the thrower went there and came back.
- The pearl's saved record: its thrower's field, and whether the pearl is saved at all.
- Goes to `entity/projectile/pearl.rs` and `dimension/travel/actor.rs`.

## Rules of the dimensions (lane 11)

**Q8. Water.** In the Nether: bucket on stone, dispenser with a bucket, breaking ice with and without Silk Touch, a
melting ice block next to a torch, a wet sponge placed and thrown down, `/setblock water`, a cauldron, a bucket with a
fish. Blocks, sounds, particles, the bucket afterwards.

**Q9. Beds and anchors.** Click a bed in the Nether and in the End, with `respawnBlocksExplode` on and off: power, fire,
drops, damage, the death message. An anchor in the Nether with 0 to 4 charges, clicked empty-handed, twice, and with
glowstone at 4: message, `SetSpawnPosition` (its dimension field). An anchor in the End.

**Q10. Death and respawn.** Die in the Nether: without a spawn point, with a bed in the Overworld, with an anchor of 1 and
0 charges, with an anchor broken meanwhile. Die in the End. Every packet from the death to the first input after the
respawn, with `doImmediateRespawn` on too. Is it `ChangeDimension` with `respawn`, and when are the chunks sent?

**Q11. Light.** Undead mobs in the open in the End and the Nether by day: do they burn? `is_brightness` and `is_daytime`
filter events of a summoned mob in each dimension, on open ground and in a closed cell. The light level below which a
zombified piglin, an enderman and a wither skeleton appear.

**Q12. Clock and weather elsewhere.** `B` in the Nether while the Overworld's rain starts, ends and thunders and
`/time set` runs: which packets does it get, and when it goes home? `/weather query`, `/time query` from the Nether.

**Q13. Compasses.** Click a lodestone with one and with 16 compasses; use the compass in another dimension; break the
lodestone. Every position-tracking packet and the item's data. A recovery compass after a death elsewhere.

**Q14. Lava and fire in the End.** Lava's delay and spread there (30 or 10 ticks, 2 or 1 per block); fire on bedrock and on
netherrack in the End.

## Commands and players across dimensions (lanes 1, 2, 7)

**Q15. Sleep.** `B` in the Nether, `A` alone in the Overworld in bed at night, `playersSleepingPercentage` 100: does the
night pass, and which numbers does the sleeping-players event carry?

**Q16. Selectors and `/tp`.** Cows in all three dimensions, loaded by ticking areas. From the console and from `A`: `@e`,
`@e[type=cow]`, `@e[type=cow,c=1]`, `@e[r=100]`, and each after `execute in nether run`. `tp A B` and `tp B A` with `B` in the
Nether. `execute in nether run tp A ~ ~ ~` from (800, 70, 800): are the coordinates scaled, and what does
`forceProvidedPositionOnDimensionChange` change?

**Q17. The Nether of a flat world.** A `FLAT` world, seed 12345, `execute in nether run tp A 0 100 0`: ordinary Nether
terrain, the same as in a `DEFAULT` world of that seed?

**Q18. Spawning.** Two players, one in each dimension, monsters in the Overworld at their cap: do monsters still appear in
the Nether? Then per Nether biome for 10 minutes on normal: counts by type, group sizes, distance to the player. The
same inside a fortress, on nether brick and beside it. Zombified piglins from a portal block with random ticks at 3 and
at 1000, per difficulty.

**Q19. A dimension without players.** A ticking area in the Nether with a hopper line, a cow and a repeater clock, everyone
in the Overworld: does it run, and does it after a restart with nobody online?

## The End (lanes 5, 9, 10)

**Q20. In and out.** Eye placement, activation and what the first player sees (`tools/client-diff`'s `blocks-end-portal`
recording has the ring). The platform: blocks, what it clears, whether a second arrival rebuilds it. Leaving through the
exit portal: credits packet the first and the second time, where the player comes out with and without a spawn point.

**Q21. The dragon.** *Answered*, and built in `entity/dragon/`; left over: which part of it an arrow at its head, neck and wing
meets, and where those are; how often it turns on a player and comes down; the respawn when one of its four crystals is destroyed, when one is
taken with `/kill`, and when everybody leaves the End; a crystal placed off the middle of a side; a dragon that is gone for minutes; what it loses to a
crystal inside its box (once, about 20). As asked: from the first arrival: summoning, position, boss bar packets and their distance, crystals and what
heals, damage by arrow, sword and bed, each phase with its actor data, breath and fireball clouds, the death (ticks,
XP orbs and their sizes), exit portal, egg, gateway. The world database after a stop in the middle of the fight and after
the death. Four crystals on the exit portal: the respawn, tick by tick.

**Q22. Gateways and shulkers.** Walk into a gateway, throw a pearl through; where one comes out the first and the second time.
A shulker: peek, bullet path and hit, teleport when hurt at half health, colour, the box it drops.
Also, each as a scene with a control: a shulker on a slab, a fence, glass and mud; its holder broken; a block put in front
of its lid; its health after an arrow and a punch while shut and while open; another shulker's bullet on an open one, 50
times, alone and with five around. An end crystal: placed under a block one and two above, beside another, on crying
obsidian; its block mined; walked into; hit by a snowball, an arrow, TNT, another crystal and `/kill` (which explode, and in
which tick); 20 in a row.

## Terrain (lane 8)

**Q23. Samples.** Saved columns of one seed: 100 Nether columns over all five biomes and 100 End columns (main island,
gap, outer islands), before any random tick. Compared with the Java-style generator at the same seed: heights, biome at
each quart, bedrock floor and roof, lava level. This decides whether the Java-exact Nether noise is the base for lane 8,
as it was for the Overworld (decision 0053). Then positions of fortresses, bastions and end cities within 1,000 blocks.
**Answered for terrain:** it is not, in neither dimension (design.md, section 10). Structures, chorus, small islands and
the caves' random are open.
