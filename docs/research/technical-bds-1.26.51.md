# Technical behaviour of BDS 1.26.51, measured

Answers to [technical-behaviours-to-confirm.md](technical-behaviours-to-confirm.md), black-box, on plain BDS 1.26.51
with `tools/bds-sweep/technical.py`: a script pack builds every contraption from commands and reads its blocks, containers
and entities each tick; most groups need no client. Every group was played twice. Fixtures:
`crates/unastar-data/data/measured/technical/<group>.json`, named in brackets below: per scenario the rows
`[tick, what, value]` of everything that changed; `rows` are the same in both runs, `only` holds what differed.
Ticks are 1/20 s. "Ours" says where unastar differs today, for whoever builds it.

## L1. The order of a tick

Seven instruments (script callback, tick function, command blocks in three chunks, two command block minecarts) noted
the first tick in which each saw a change; a change lies between the last that missed it and the first that saw it.

1. The script callback (where the probe reads).
2. Console commands and what players sent: clicks, breaks, drops [`order_player`].
3. **The chunks, one after the other.** Each chunk does all of its own work before the next one starts
   [`order`, `order_redstone`, `order_ticks`]:
   1. random ticks;
   2. repeating command blocks;
   3. scheduled ticks: sand looking down, water, coral;
   4. block actors: hoppers, furnaces, pistons starting and landing;
   5. what the last circuit update decided: dust, repeaters, comparators, lamps, rails, trapdoors, dispensers, lit TNT.
4. Entities: movement, landing sand, items onto plates, TNT going off.
5. **The circuit update**, every second tick: it reads its inputs here. What it decides is carried out in step 3 of the next
   tick. So an input given before step 5 of an update tick counts, one given after it (by a tick function) waits two ticks
   (`order_redstone`, `input`). Bulbs and pistons follow a tick after lamps.
6. Functions listed in `tick.json`.

That a scheduled tick comes before the block actors and before the circuit's results of the same chunk and tick was tried
with still water due in the very tick a piston leaves the cell beside it, or TNT there is lit: it finds the cell still full and
flows five ticks later (`order_ticks`, wake 8 for TNT, wake 9 for the piston). The order of the last two (4 and 5) follows
only from a piston starting a tick after its power arrives.

**Order of the chunks.** Around a player it is shuffled, and shuffled again **every 20 ticks** and when the set of chunks
changes; in between it stays the same [`chunks_player`: five orders in 80 ticks, each kept for 20]. In ticking areas without
a player the order is fixed: by z, then x, except in one tick of every 20, which has another order [`chunks`].

**Order of the entities.** Newest first, whatever chunk they are in [`entities`]. Making, killing or moving others within the area
keeps it. When one leaves the area by `/tp`, the order changes to one grouped by chunk, oldest first within each, and making a
new entity brings the first order back. Both runs agree tick by tick, but no rule was found that covers all of it.

Ours: entities first, then falling blocks, containers, scheduled ticks, liquids, redstone and random ticks last, each over the
whole world (`server/game/mod.rs`). Three things a machine notices: a chunk's block work must be complete before the next
chunk's; scheduled ticks and liquids come before containers and pistons; random ticks come first. The liquids draw a new
chunk order every tick ([0051](../decisions/0051-tick-liquids-per-chunk-in-a-random-chunk-order.md)); BDS keeps one for 20
ticks, so whether water crosses a border a tick early is the same for a whole second at a time.

## L2. The edge of the simulation distance

**The chunks that tick around a player are a diamond with cut tips**, not a disk and not a square: with simulation distance
`r`, chunk (dx, dz) from the player's own ticks when |dx| + |dz| ≤ r + 1 and neither is above `r`. That is 57 chunks at 4, 109
at 6, 361 at 12 [`shape`, distances 4, 5, 6, 8, 10 and 12, no exception]. Where in its chunk the player stands does not matter.

**Nothing goes on halfway.** In a chunk that ticks everything goes on, out to the last one: random ticks, command blocks, falling
sand, redstone, pistons, hoppers, furnaces, water, items, mobs, TNT [`distance`, all of them the same at every distance].
Commands and scripts cannot reach a chunk that does not tick, even one the player sees ("outside of the world").

What happens to work in progress when the player leaves for 200 ticks and comes back [`away`], against a player that stays:

| Work | Chunk still loaded, not ticking (player 9 chunks away) | Chunk unloaded (60 chunks away) |
|---|---|---|
| The circuit (a pulse in a ring of repeaters, a repeater's delay) | **goes on**: after the return the ring is where it would have been, and lamps due meanwhile are lit at once | stops and goes on where it was, a repeater's rest delay included |
| Pistons, observers, dispensers | stop; go on where they were | the same |
| Scheduled ticks (coral, sand, water) | their time runs on: all overdue ones fire in the first tick back | the same, a tick after loading |
| Hopper cooldown, furnace | stop; go on with what was left; nothing is caught up | the same (saved) |
| Items, minecarts, falling sand, TNT | stop in the air; go on with their speed and fuse | a minecart keeps its speed; falling sand and TNT start again from rest, TNT 0.49 higher; the fuse goes on |

Ours: the square of chunks up to the distance ticks (`update_chunk_ticking`), 81 at distance 4; redstone in chunks that do not tick was not compared.

## L3. Across the border

The border between chunks that tick and chunks that do not behaves the same beside a player and beside a ticking area; the
first chunk outside is always loaded [`border`].

- **Hopper line**: the last hopper that ticks pushes on into the first that does not. All five items gathered there; none was lost;
  the line went on when the far side joined in.
- **Flying machine** (12 ticks a block, below): its front half was pushed out over the border, its rear half stayed. It stands there
  complete, and **does not start again** when the far side ticks: the pulse that would have moved it is gone.
- **Item** thrown over the border: it stops in the first chunk outside with its speed and flies on afterwards.
- **Minecart** at full speed: it stops in the first 0.4 blocks outside and goes on with its speed afterwards.

## L4. Saving and loading

A place with every kind of timed work, eight phases of each, was stopped in the middle with `stop` and started again
[`restart`]; tick 1 is the first with the chunk loaded.

| Work | After the restart |
|---|---|
| Scheduled ticks (coral 45 ticks, water, sand) | go on with exactly the ticks that were left |
| Hopper cooldown, furnace | go on (an ingot after 29 ticks before and 171 after the stop) |
| A repeater whose delay is running | **starts its delay again**: all eight phases lit their lamp in the same tick, 9 after loading |
| A pulse running around a ring of repeaters, a clock of two observers | go on |
| A powered piston that has not moved yet | moves 2 ticks after loading |
| A piston in the middle of a move | is through with it: the block has landed in the first tick |
| An observer about to pulse | pulses at once, for two ticks; one that was pulsing is off |
| A dispenser that was triggered | fires at tick 2 or 6, by whether the circuit had seen its power |
| Falling sand | falls on from where it was, from rest |
| TNT | keeps its fuse; stands 0.49 higher |
| A minecart | keeps its speed |

So an unloaded chunk and a restarted server differ in one thing only: the repeater's running delay.

Ours: block ticks waiting (`ScheduledBlocks`), liquid ticks and circuit state are not saved.

## L5. Ticking areas without players

In the Overworld, the Nether and the End alike, everything of L2's list goes on in every chunk of the area, its corners
included, random ticks as well, and nothing in the chunk next to it [`areas`]. No mob spawned in 890 ticks at midnight on
bare ground with `domobspawning` on, and the six zombies and six cows in the Overworld's area were all still there.

Ours: no chunk ticks without a player (`update_chunk_ticking`); ticking areas are stored but do nothing.

## L6. Random ticks

Per chunk and tick BDS picks **`randomtickspeed` × floor(2.5 × (n + 1))** random blocks, where `n` is the index of the highest
sub-chunk that holds a block (0 is y -64 to -49). The picks spread evenly over the height from the bottom to that sub-chunk
[`random_ticks`, ten heights, 1,000 ticks at speed 40 on bare farmland, which dries by one a pick]:

| Highest sub-chunk | 0 | 1 | 2 | 3 | 4 | 5 | 7 | 10 | 15 | 22 |
|---|---|---|---|---|---|---|---|---|---|---|
| floor(2.5 (n + 1)) | 2 | 5 | 7 | 10 | 12 | 15 | 20 | 27 | 40 | 57 |
| measured | 1.97 | 4.93 | 6.87 | 9.81 | 11.91 | 15.05 | 19.81 | 26.77 | 39.26 | 57.80 |

A block built high above a farm changes the farm's speed: from 1/2048 a block and tick with nothing above y -49, to
between 1/1755 and 1/1638 elsewhere. Fields in sub-chunk 5 grow as fast as fields in sub-chunk 0 of the same chunk.
Every chunk that ticks gets them, at every distance from the player (`distance`).

Ours: two picks a sub-chunk at speed 1 (`random_ticks.rs`, `PICKS_PER_SPEED`), right only for the lowest sub-chunk, the one
the superflat fields were measured in.

## A flying machine that works

`technical/machines.js` (`flyer`), eight blocks in two rows, `a` along the way and `u` up; `S` slime or honey:

```
u=1   .  S  S  Q  O        Q sticky piston facing back, O observer watching ahead (its back powers Q)
u=0   O  P  S  S  .        P piston facing ahead, O observer watching behind (its back powers P)
a    0  1  2  3 ...        row u=1 is S S Q O at a = 0..3, row u=0 is O P S S at a = 0..3
```

A block set behind the lower observer starts it. It moves one block every 12 ticks in all six directions, alike with slime and
honey and from both phases of the clock [`flyers`]: 4 ticks after the input the front half is pushed (2 ticks), its observer
lands powered and fires the sticky piston, whose return 8 ticks after the push pulls the rear half (2 ticks), and so on.

## A block closes on a player (for #131)

Thirty scenarios in the movement harness's format (`tools/movement-diff/corpus-blocks-on-a-player.json`): a door shut on a
standing player, two stones or slabs set on or beside it, two falling sand, each under a roof 2.0 over the floor and in the
open, with the jump key held and with no keys. Traces:
`crates/bds-sweep/testdata/bds-1.26.51-movement-blocks-on-a-player.json` (positions, velocities, harm, poses), a second session
in `...-checks.json`; both played with the harness of `parity/measure-movement`.

**The player never crawls.** Its box stays 1.8 high in all thirty. The harness does record a crawl: the control played in the same
sessions, one stone at eye height over a standing player (`crawl_block_overhead`), crawls from the first input after the block and
stands up when it goes.

| What | BDS |
|---|---|
| a door shut over the player's edge | nothing moves it; it jumps as before (0.2 under the roof, 1.25 in the open), and in the open it can jump out of the south-facing door onto its top (`door_closes_south_west_open_jump` ends 2.0 up) |
| two stones, or a bottom and a top slab, beside it, overlapping by 0.18 | pushed out sideways by 0.1 an input, from the first input after the block, until it is free |
| two stones on it | pushed out diagonally, 0.0707 an input on both axes, until it is free (0.93 on each); one suffocation hit of 2 on the way, except when it jumps in the open |
| two sand falling onto it | the same from the input the second one lands |
| jump held while it is pushed | the jumps go on and the push with them |

So one block at head height makes the player crawl, two that fill its whole height push it out. The sessions differ only in the
input a block arrives at (4 of 31 scenarios, one input).

## How high mobs sit (riders)

A rider's feet stand at the mount's origin plus the seat position of its definition, turned with the mount's body [`riders`:
seventy pairs, put on with the ride component; `wire` holds the seat BDS sends a viewer, actor data key 56].

- **Grown humanoid monsters sit 0.5 lower than the seat**: zombie, husk, drowned, skeleton, stray, wither skeleton, piglin,
  pillager, vindicator, evoker (an earlier run: bogged). BDS lowers the seat it sends, too: 0.6 on a zombie or skeleton horse (seat 1.1), 0.04 on a spider
  (0.54), 1.525 on a ravager (2.025), -0.7 in a minecart or boat (-0.2).
- **Everyone else sits on the seat itself**: every baby, villagers, witches, cows, pigs, sheep, chickens,
  wolves, spiders, creepers.
- Mounts that come with a rider do the same: the zombie on its horse 0.6, the skeleton on its spider 0.04, the strider's child 1.7.
- In a minecart the feet come out 0.35 higher than the seat says, in a boat 0.375: an empty one's position is that far over its floor.
- A mount refuses whoever is not in its seat's `family_types`: a wild horse, a chicken, a pig and a plain spider take babies of
  the undead only, a zombie horse the same and the zombie it is made with (family `zombie_rider`; an ordinary grown zombie is
  refused), a skeleton horse zombies and skeletons, a camel nobody but players. So a grown zombie or a skeleton on a horse, chicken
  or plain spider does not exist on BDS.

Ours: riders that are mobs sit on the seat (`entity/riding/seats.rs`), so grown zombies, skeletons and illagers sit 0.5 too high.
