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
   2. command blocks, impulse and repeating ones [`order_commands_power`, below];
   3. scheduled ticks: sand looking down, water, coral, fire;
   4. block actors: hoppers, furnaces, campfires, pistons starting and landing;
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

**Order of the block actors in a chunk**: random, drawn anew at least every 10 ticks (R1). **Pistons and hoppers share this one order**
[`order_rest`, `shared`: a chest over a hopper gets one item about the tick in which a piston carries the chest off; the hopper has it
when its turn came first]. In the one tick in which both are due the hopper came first 80 times of 160 (five sessions, other cells
each time); an item that is there a turn earlier goes to the hopper every time (48 of 48 a session), one a tick later never.

**Scheduled ticks that are due in one tick: the one scheduled earlier goes first**, always [`order_rest`, 16 of 16]. Coral (which waits 45 ticks) dies in the
very tick in which water (which waits 5) comes beside it; a tick earlier the water saves it. Water that wants into the cell of sand that lost its
ground in that tick still finds the sand, and flows five ticks after it has left. For works with a fixed wait this is the same as an order by kind, the
longest wait first; the two cannot be told apart. A block set beside living coral starts its 45 ticks anew.

**Campfires take part in the random order of the block actors** [`order_campfire`: a piston breaks the fire in the very tick its food is done]: the food
came off first 16 times of 30. It comes off 599 ticks after the click that laid it shows in the inventory, always.

**Fire has its turn with the scheduled ticks.** Of eight instruments the command blocks of its own chunk see a new age a tick later, those of the next
chunk, the carts and the tick function in the same tick [`order_fire`, all seven ages in two sessions]. Against a piston it comes first [`order_burn`: wool set
beside a fire in the tick a piston starts to carry it off]: it burned before the piston in 154 cells of 944 (four sessions); if fire always came first,
the rate of the ticks before would give 182 ± 12, by chance 91 ± 9.

- **A fire's first turn is in the tick it is lit**, the next ones every **(30 to 39) / `randomTickSpeed` ticks, rounded up** [`fire_ages_3`: 10, 11, 12 and 13 ticks,
  13, 48, 54 and 57 times]. At speed 10 every 3 or 4 ticks, at 100 every tick, **at speed 0 never**, though `doFireTick` is on (two sessions at 0 and 1).
- In a turn it ages by one with a chance of one in three (the first turn: 105 of 320). On grass and stone it goes out with the step after age 3, on netherrack it
  never ages.

Ours (`fire/mod.rs`): the first turn after 30 to 39 ticks, and the random tick speed is not looked at.

**A record** goes from the jukebox into the hopper below 1,442 ticks after a hopper put it in ("11", 71 seconds), 16 of 16; the comparator beside reads it
until then [`order_rest`, `jukebox`].

**Order of the entities.** Newest first, whatever chunk they are in [`entities`]. Making, killing or moving others within the area
keeps it. When one leaves the area by `/tp`, the order changes to one grouped by chunk, oldest first within each, and making a
new entity brings the first order back. Both runs agree tick by tick, but no rule was found that covers all of it.

Ours: entities first, then falling blocks, containers, scheduled ticks, liquids, redstone and random ticks last, each over the
whole world (`server/game/mod.rs`). Three things a machine notices: a chunk's block work must be complete before the next
chunk's; scheduled ticks and liquids come before containers and pistons; random ticks come first. The liquids draw a new
chunk order every tick ([0051](../decisions/0051-tick-liquids-per-chunk-in-a-random-chunk-order.md)); BDS keeps one for 20
ticks, so whether water crosses a border a tick early is the same for a whole second at a time.

### Command blocks in the turn of their chunk (X1)

[`order_commands_*`, two sessions each]

- **An impulse block runs where a repeating one does**: after the random ticks of its chunk and before everything else there. In the very tick in which wheat grew it saw the new wheat; water that flowed, coral that died, a block a piston carried off
  and an item a hopper took in that tick it did not see.
- **It runs a tick after the circuit gave it power**, so 2 or 3 ticks after the block, lever or repeater that powers it was set, by the phase of the circuit; all three ways alike.
- **A delay counts from that power on, and only without "execute on first tick"**: with delay 4 it runs 4 ticks after the circuit's update, 3 later than without one. With "execute on first tick" on, an impulse block runs as if it had no delay.
- **A repeating block with delay 4 runs every 4th tick.**
- **A chain block runs at once behind the one before it**, whatever chunk it is in: a chain over a chunk border ran whole, eastwards and westwards, in every tick, also in those in which the chunks changed their order. A chain block with
  delay 4 waits 4 ticks and then runs in the turn of its chunk, whatever its "execute on first tick" says.
- **Blocks due in the same tick have no fixed order, but no random one either**: eight repeating blocks ran in another order every tick, and in both worlds in the same one, 163 ticks long and 239 more after a restart. Not by place and not by the order they were set in; but
  **the one set first ran first in every tick**, also after the restart. Alone in a chunk [`order_commands_few`: 2 to 9 blocks, 100 ticks, two sessions] each number of blocks has **one step that leads from the order of a tick to that of the next**,
  always the same: up to four keep the order they were set in, five run `0 4 3 2 1` of the tick before, six `0 5 3 1 2 4`, and so on (the table). Blocks with a delay in the same chunk change it, so all share one queue. Binary and wider
  heaps keyed by the due tick, with every way to break ties and to put a block back, do not give these steps: how the queue is built is open.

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

Ours: ticking areas load and tick without a player as well; no test compares them with this.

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

## A client that lies about its place and its speed (register of glitches, decision 0114)

`technical/scenarios/claims.js`, fixture `technical/claims.json`, played twice. A client walks forward on flat ground for 100
inputs and reports, instead of what its inputs lead to, a place that is short of it, a `pos_delta` of 4 blocks forward, or both. A
second client records what it is told. The rows `wire: ...` count from the first input that moves; both sessions gave the same
places (in one row the first record is a step later).

| The client reports | Where BDS puts it | Corrections | BDS's own speed for it |
|---|---|---|---|
| the truth | where its inputs lead | none | 0.2159 |
| every place 0.01 short | pulled to the reported place: behind the honest walk by 0, 0.005, 0.0127, 0.0142, 0.0108, 0.0081 ..., from about the tenth input by 0.01, and no more to the end | none | 0.2159, at most 0.2163 |
| the true place, 4 blocks as `pos_delta` | as the honest walk | none | 0.2159 |
| **both** | as 0.01 short alone, to the last digit | **none** | **0.2159, at most 0.2163** |
| 0.01 shorter with every input, and the 4 blocks | pulled after the reported place without reaching it | at the 11th input it moves, every 16 inputs from there, every 6 from the 75th | 0.2044 to 0.2156 |
| standing still, and the 4 blocks | where it stands | none | 0 |

- **The reported `pos_delta` does nothing**: BDS works out every input from its own speed, and only the reported place counts, by
  the pull of 0.005 an input that is known from offsets (docs/quirks/bds.md, "player movement pull"). The same with the claim and
  without it.
- **The others are told no speed at all.** They get one `MovePlayer` (mode normal) an input with the place BDS has, not the reported one, and no
  `SetActorMotion`, in every row of the table.
- The lie that grows costs the liar: 0.55 blocks behind the honest walk after 95 inputs.
- A correction carries BDS's place and speed (`pos_delta` [0, -0.0784, 0.1119], the speed after the ground's drag).

Not tried: a knockback, a jump, a glide or an item thrown while a speed is claimed.

## Asking for a craft (D15)

[`crafts`: one player asks for the same craft, two gold ingots into 18 nuggets, in 28 ways; two sessions, alike in every answer]

| What is asked | BDS |
|---|---|
| fill the grid, craft, pay, take: in one request, in two of a packet, in two packets; the own slots called hotbar or both in one | `Success` |
| 9 of the 18 nuggets are taken, or none | **`Success`; the ingots are used up and the rest is gone**: it lies nowhere, and asking for it next is `Failedtovalidatesrcslot` |
| the grid is not paid for, or half | `Expecteditemslotnotfullyconsumed`; the ingots stay in the grid |
| the result is taken twice | `Failedtovalidatesrcslot`, nothing happens |
| by the recipe book (`auto`), paid from the slots called hotbar | `Consumeditemnotallowed`; called hotbar and inventory in one, `Success` |
| a stack is swapped with an empty slot | `Failedtovalidatedstslot`; an empty slot with a stack `Failedtovalidatesrcslot` |

**A closed screen gives nothing back.** What is left in the player's own grid (slots 28 to 31), in a table's (32 to 40), in the slots of a trade or on the cursor
stays in these slots, unseen, until the same screen is opened again; then it can be taken. 64 sticks on a trade screen lasted there over 44 blocks of distance, the
villager's death, the next villager and the player's own death with `keepInventory` on [`trade_left`]. A client clears the grid itself before it closes. `/clear` empties the
cursor and not the grids.

Ours refuses a craft that leaves some of its result (`Error`, nothing changes), swaps with empty slots, and gives back what lies in a screen when it closes.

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

## Mounts that jump, camels and caravans (for #169)

**How long the jump key is held** [`camel`: a ridden camel and a ridden horse, the key held 1, 2, 5, 8, 9, 10, 11, 14, 20 and 40 inputs, two sessions]. With
`n` = the inputs held less one, the charge is `10 n` for `n` below 10 and `80 + 20 / (n - 9)` from 10 on, whole numbers; the jump has the share
`0.4 + 0.4 × charge / 90` of its full strength, and all of it from a charge of 90. So 1 input gives 0.40, 2 give 0.44, 9 give 0.76, **10 and 11 all of it, 14 only 0.78
and 40 only 0.76**: who holds on too long jumps lower. The jump comes in the input after the key was let go, two or three ticks later by the server's clock.

| | Full strength | How it is added |
|---|---|---|
| Camel, dash | 1.8 ahead (20 × its movement of 0.09) and 0.6 up | on top of its speed: from a stand the first step is 1.8 and 0.5216 (0.6 less the 0.0784 it rests with), out of a walk 1.998 |
| Horse, jump | its `horse.jump_strength` up | its speed upwards becomes that: 0.854 for one horse, 0.614 for the other |

A full dash carries a standing camel 10.15 blocks in 25 ticks. It walks 0.198 a tick under a rider that holds forward. In the air the flat speed drops to 0.91 a tick, 0.546 in the
first one, with 0.009 of steering.

**The rest** after a dash is 55 ticks (`cooldown_time` 2.75). A key held during it charges only from its end on: a camel asked every 12 ticks for ten inputs dashed at
tick 62, 122 and 182, the second and third time with the charge of 5 or 6 inputs instead of all ten.

**A caravan** [`caravan`: twelve grown llamas, the first on a player's lead, two sessions] is ten llamas long (`entity_count`), the led one included; the other two stayed where they were. The
row stands 2 blocks apart (1.9 to 2.2), and mostly 2.4 to 2.9 while it walks with the player; the led llama stays 7.4 to 7.9 behind. Nobody joins in the order they stood in.

**A llama's slots** [`llama_chest`: tame llamas of strength 1, 3 and 5 with a rider that opens the screen, two sessions]. The container has 16 slots at every strength. Slot 0
(`HorseEquipContainer`) takes a carpet and nothing else, a saddle neither; without a chest nothing goes into the others. With one, slots 1 to 3 × strength (`LevelEntityContainer`) take
anything, and slot 3 × strength + 1 is refused. The rider is sent `UpdateEquip` (type 12, `size` 0) with one entry, slot 0 and the carpet, and an `InventoryContent` of 2 slots without a chest and
of **2 + 3 × strength** with one, the last of which nobody can use. A refused place is answered `Cannotplaceitem`. (The first `UpdateEquip` of a server also has `Aux` 32767 in the
accepted item, the later ones do not.)

Ours (`entity/mob/mounts/steer.rs`): the share is `0.4 + 0.5 × charge / 90`, counts one input more, and stays full however long the key is held; a key held during the rest charges as well.
Caravans and what a llama's slots take agree. Ours sends all of a llama's slots in the `InventoryContent`, BDS 2 or 2 + 3 × strength.

## R1. Two pistons, one gap

Two pistons that push into the same block in the same tick: one moves, the other stays put (its push is blocked) [`races`]. **Which
one is chance**: 46 to 50 in 96 races, alike along x, y and z, whichever was built first and whichever got its power first. Block
actors of one chunk have no fixed order on BDS, and the order is drawn anew all the time: two hoppers under one double chest that
were given one item every 10 ticks won 960 contests like a tossed coin, neighbours independent [`contests`].

Observers, dust and repeaters have one: L1, step 3. What the committed circuit sweeps show stays as it is
(`measured/redstone/`), the five observers that pulsed a tick early included.

## A piston that loses its head, or its base

[`piston_heads`: both kinds with a stone in front, two sessions of 148 cells and two of 8 with a player; the power comes at tick 10, and the move takes the ticks 14 and 15. The sessions differ by a tick in some explosions and in a player's digging, in nothing else.]

1. **The head broken while the piston is extended: the piston breaks too, one tick later, and drops itself.** By `/setblock air`, `/setblock air destroy` and an explosion alike (an explosion sometimes takes both at once). The head never drops anything. **The stone that was pushed stays** where it is. By a player both are gone in the same tick, with one piston in survival and
   nothing in creative.
2. **What is put in the head's place then stays as it is**: a torch, a frame, a stone, a chest with its seven emeralds, water. Power off or on does nothing more, there is no piston left. Nothing is pulled.
3. **The base broken while it is extended**: the head is gone in the next tick, without a drop, and the stone stays. The base drops a piston by `destroy`, an explosion and a player in survival, nothing by `/setblock air` and in creative.
4. **In the moves** (played with both forms of `/setblock` only, not by hand or explosion):

   | Broken | In the first tick of the move | In the second | Up to the first, or after |
   |---|---|---|---|
   | the head, going out | **the piston stays, extended without a head**; the stone arrives | the piston breaks in the next tick; the stone arrives | (before: there is no head yet, only the stone in front) after: as in 1 |
   | the head, going back | the piston stays and works on; **a sticky one's stone, on its way into that place, is gone without a drop** | the same | before, though the power is off: as in 1; after: the piston has drawn it in, and what is broken is the stone, which drops as a stone does |
   | the base, going out or back | the stone on its way is set down at once where it was going; the head goes at once or in the next tick | the same | as in 3 |

5. **A piston extended without a head** (the first case of 4) works on: power off and on again it has its head back, and a sticky one pulls its stone. A block set beside its base or beside the head's place changes nothing. **As soon as anything is set in the head's place itself it breaks, one tick later, and drops**; the torch, frame, stone, chest or water stays. So a piston never draws back over
   something that stands there.

## TNT that is broken as it gets power

[`technical/tnt_race.json`: a block of redstone set, or a lever turned on, beside TNT by a script, and a client in survival or creative that breaks the TNT at nearly the same time; 392 tries in two sessions]

- TNT lights **3 ticks after the power**, always (56 of 56), from either.
- Broken before that there is the item (survival, 42 of 42) or nothing (creative, 45 of 45), and it no longer lights.
- In the tick it lights **one of the two happens, never both and never neither** (survival: 31 items, 95 lit; creative: 29 with nothing left, 94 lit): whoever comes first takes the block, the other finds none.

Not tried: a lever pulled by a player, whose packet comes in between the two.

## R5. Hoppers

All from [`hoppers`], every tick read.

- **Hoppers act on every second tick only**, all on the same phase: an item put in on an even or the odd tick before it moves in
  the same tick. After a move a hopper waits 8 ticks, so 2.5 items a second.
- **One turn does both**: it pushes one item out and pulls one in. In a row each hopper hands on its first item 8 ticks after it got it.
- Two hoppers that face each other throw one item to and fro every 8 ticks.
- It takes the first filled slot of the container above, puts into the first slot that has room, the fitting stacks and the empty
  slots in one pass from slot 0 (a dirt went to the free slot 1, not to the 63 in slot 5), and works through its own slots from the first.
- A side hopper may fill it in the same tick in which it pulls from above: two items in one tick. A dropped stack is taken whole.
- **Two hoppers under one double chest**: which of them gets the single item is chance, again each time.
- A full hopper goes on pulling what still stacks; a full target stops only the pushing.
- **Power**: the lock shows with the circuit (`toggle_bit`), 2 or 3 ticks after the block of redstone. A move due before that goes
  through. The cooldown runs on while it is locked: the first move after the release comes on the next even tick.
- **Into other blocks**: furnaces and brewing stands take an ingredient from above and not from the side; shulker boxes, barrels,
  dispensers, droppers, crafters, jukeboxes, decorated pots and chiseled bookshelves take from both; composters from above only; not
  into ender chests, lecterns or beehives.
- A hopper pulls from a **chest minecart** above it like from a chest.
- A **hopper minecart** pulls one item every 2 ticks (four times a hopper's rate) from the chest above, and a hopper below it
  empties it at the usual 8 ticks.

Ours: hoppers with an 8-tick cooldown and one turn for both are there (`containers/tests.rs`). Not compared yet: the even tick, the
random winner of two hoppers, and a cooldown that runs on under power.

## Villagers (for #175)

**A village needs a player.** A villager with a bed and a fletching table beside it takes the trade 50 to 120 ticks later when the player
stands up to 128 blocks away, and never within 900 ticks when it stands 144 or more away, in chunks that tick all the same
[`village_player`, eleven distances; one of 14 villagers inside that range did not take it]. In a ticking area without a player
villagers walk, find beds and sleep, but take no job.

**How far a villager finds a new place: work, a bed or a bell** [`village_reach`: a villager alone, held still from its first tick, one place each, two sessions, every answer the same; what a village knows already is another matter, below]: for all three, counted in blocks from its own, **from 16 west and north to 15 east and south, and from 4 below to 3 above**. A place at 16 east or south, 17 west or
north, 4 up or 5 down is not taken in 700 ticks. For a bed its head counts. It takes the table 65 to 111 ticks after it came.
A bell is taken at night as in the morning; those 31 to 33 blocks away or 11 to 13 higher or lower were not.

- **No bed, no work**: a villager with a table 3 blocks away and no bed took none in 700 ticks (twice), where one with a bed had it after 111 at the latest.
- One table serves one villager, and one bed one sleeper (two of each, twice); the other walks about all night. One without work takes a bed and sleeps, a nitwit too.
- At night a villager walks and looks from wherever it is: one slept in a bed 17 blocks from where it had started.

**Iron golems that come to a village** [`village_newcomers`: 20 beds and ten villagers, each with a bed; every golem taken away at once; 8,000 ticks, two sessions of four villages]:

- They came to the villages with 8, 9 or 10 of ten at work (9 to 13 each), and **to none with 7 of ten (0 in both sessions)**. There one of the ten was a nitwit each time, so 7 of the nine who can work did: a nitwit counts among those who do not. Three in four of all fits, and so does any limit above 7 and up to 8 of ten.
- Without one, the next came after 601 ticks on average (56 intervals), at no fixed beat; one in 700 a tick fits, and so does one in 500. The first came 1,009 to 1,443 ticks after the villagers in five of the six villages, and after 3,637 in one.
- They stand up to 8 blocks from the middle of the village's bounds on both axes, on the ground.
- **It takes ten villagers and twenty beds**: nine at work with 20 beds got none, ten at work with 19 beds none (two sessions each). **A child counts as one who does not work**: with one child, seven at work and two grown ones without work none came (twice).
- Whether each villager needs a bed is open: in all these villages each of the ten had one, the one that was walled in 58 blocks from the middle, outside the bounds, as well (it had taken it in its first five ticks, and stayed in the village's record), and so had one that was held 19 blocks from the nearest bed from the start: the village gave it one 31 blocks away. There 8 of the ten had worked, and 18 and 7 golems came.

**Cats that come to a village** [the same fixture; 3, 4, 8 and 20 villagers with a bed each, nobody at work]:

- **One every 1,200 ticks, to the tick**, while the village has room for one, in all 14 villages with 4 or more villagers; the first 1,198 to 1,445 ticks after them. **None with three villagers** (0 in both sessions). They need nobody at work, and come in the same square as the golems.
- With four beds it has room for one: once a beat passed without a new cat, 2,400 ticks between two. How many a larger village has at most is not measured yet.
- They do not stay with the player about 100 blocks away: most were gone before the next came, those named by a script too.

**What a village knows it deals out, however far its villagers stand** [`village_pool`: a founder held still beside three beds, three tables and a bell, and a second villager held 20, 30, 36 or 60 blocks to the east with nothing within its own reach; 1,200 ticks, two sessions]: the second one had a bed, the bell and work from the
founder's side in every case (8 of 8 a bed and the bell, 7 of 8 work; the eighth was a nitwit). **A villager belongs to a village up to 64 blocks outside its bounds**, as a new bed does: with the edge 33 blocks from the founder it had all three at 96 blocks and at 98 it was not even in the village's record (two sessions each).

- **Both got their work in the same tick**, in all six cells where both can work, 111 to 177 ticks after they came.
- Not the nearest place: the founder had the table furthest from it three times while the nearest was free or went to the other. Of the three beds the two that were set first were taken every time, now this way round, now that.

- **Known is what a villager once stood near** (within the reach above), not what lies inside the bounds: a free bed 27 blocks from the founder, inside the bounds, and one 45 blocks away, both out of everybody's reach, were taken by nobody, although one of the two villagers had no bed (two sessions each).
- **It stays known** when the villager that saw it is killed or moved away. A new one came 200 ticks later; in the end the founder had one of the two beds 27 blocks from it, which only the other had seen, and the new one the bed beside the founder (4 of 4).
- **A villager belongs to a village without having a bed**: where the village knew one bed for two, both were in its record. The far one had the only bed in three of four, the founder that stands beside it none.

**A villager has all its offers as soon as it has its work**, those of every tier, 7 to 10 of them, and before anybody clicks at it (read from the saved records of a village BDS made, `village_world.py native`: 6 of 6 with work that nobody had clicked).

**One evening, night and morning** [`night`, a villager with 14 of 20 health and a bed 6 blocks away, the clock from 11600 on]:

| When | What a viewer is sent |
|---|---|
| it reaches the bed, about 1,250 ticks later (clock about 12900) | it stands on the bed 0.6 up, at the bed's middle line; box 1.0 wide and 0.3 high (actor data 53, 54), flag 76 (`SLEEPING`) on, nothing else |
| asleep | its place and yaw do not change; its health stays 14 |
| the clock reaches 24000 | health 20 at once; box 0.6 by 1.9, flag 76 off; it stands 0.5 up beside the pillow, and drops to the floor in four ticks |

The bed's `occupied_bit` never changes, and no bed position is sent.

**A click at a villager in bed** [`trade_asleep`: a fletcher clicked 41 times in each of two sessions, from midday through the night into the morning]:
**asleep, it opens no trade screen (6 of 6), and the click wakes it**: one or two ticks later it stands 0.5 up beside the bed, as in the morning.
Awake it opens its screen every time (76 of 76), whatever the clock says: at dusk, at night, standing on the bed (0.56 up), and for a player who was put onto it the
tick before. The distance of the eyes was 1.5 to 4.1 blocks, asleep and awake alike. Woken, it was asleep again 78 to 158 ticks later (five times; the clicks at it went on in between).

**What a village thinks of a player** [`village_standings`: seven players, each with a villager or child of its own in a cell; read from the `PLAYERS` record of the saved village; two sessions, the same]:

- A blow at a grown villager costs 1, at a child 3; a deadly blow costs 2, **at a child too**, and does not count as a blow besides (two blows and a deadly one: -4). It stops at **-30** (14 blows at a child).
- It fades slowly, by 1 in ten minutes (below): the same after 40 and after 280 seconds.
- A golem that was summoned is no member of the village: hitting and killing it costs nothing, and it goes for nobody, not even at -30.

**Its bounds** [`village_bounds`: read from the `INFO` record; two sessions, the same]: 65 blocks from west to east and north to south and 25 high around the head of its first bed. **A bed joins up to 64 blocks outside the bounds**: 65, 80 and 96
blocks from the only bed joined, and the bounds grew by just enough to hold the new bed (32 west of the first one, 96 east), with no margin beyond it. At 98 and 110 the bed began a village of its own, 65 wide around itself. **At 97 it did
neither, both times**: one village, and the second bed and its villager in none. A first village of two beds changes nothing at 64 and 65.

**What the bounds are**: the room of 65 by 25 by 65 around the bed of the **first villager in the village's `POI` record**, widened by every other place in it (beds, tables, bells). It fits 85 of 90 villages BDS saved in all sessions; in three more it is the bed of another villager
of the record, always the village's oldest bed, and in two none. When villagers come, go or claim another bed the first one of the record changes, and the bounds move with it. (Found by the villager session, checked here.)

**A bed two villages could take** [the same fixture; two villages with their first beds at 0 and 110, then more beds 700 ticks apart; two sessions, the same]: they stay two villages, and never become one although their bounds end 10 or 15 blocks from each other. The new bed goes to the village **whose bounds have the nearer middle**, not
to the one whose edge, nearest bed or first bed is nearer: at 50 to the west one; then at 60 to the east one, although the west one's edge and its bed at 50 were 10 blocks away and the east one's 18 and 50. In the other order the same. At 55, as far
from both, the west one, which was there first, took it. The bounds grow to hold the bed each time, without a margin.
Two villages with first beds at 0 and 200 rule out the first bed: the west one, grown by a bed at 90, has its middle at 29 and took a bed at 110 (81 from its middle, 90 from the other's, but 110 and 90 from the first beds). With 110 first the east one took it, its middle moved to 171, and it took the bed at 90 as well
(90 and 81 from the middles, 90 and 110 from the first beds). Two sessions each, the same.
With a bed at 97 that is in no village and then one at 48, the two sessions differ: in one the village took the bed at 48 and left the one at 97 out; in the other it ended with the beds at 48 and 97 and without its first bed, whose villager had walked off. Its bounds were 2 to 97 then: 32 around the bed at 48, now the first, widened by the fletching table at 2 and the bed at 97.

**Children** [`village_children`: two villagers with 12 loaves each in a pen and a village of their own, 5,000 ticks; two sessions]: none with 2 beds, one with 3, two with 4, none without bread. A child costs each parent 3 loaves, and is
born with nothing. The first came 330 to 940 ticks after the bread. **There is no long rest**: the second came 330 and about 400 ticks after the first, hardly longer than one courting takes. In an earlier session whose four pens BDS had made into two
villages a couple with 2 beds of its own had a child too: free beds count for the whole village.

**A village of ours in BDS** [`village_takeover`, made by `tools/bds-sweep/village_world.py`: our server (batch 7) saved a flat world with ten villagers, their beds, job sites and a bell, a golem, a cat, one trade tier and three blows, and 200 blocks east of it a village of one villager and one bed; BDS opened copies of it for 200 and 6,000 ticks]

- **BDS takes our village records only if the actors say where they live.** Each villager, golem and cat BDS saves has `DwellingUniqueID`, the id of its village as text; ours have none. With that one field written into the 13 actors, BDS kept both villages under their ids, every bed, all ten job sites with their professions, the bell, the golem and the cat, and
  the villagers went to work at once. **Without it** the ten villagers were taken in anew by the first village: other beds, no job site (none after 6,000 ticks either; BDS's next start gave them out again, to other villagers than before), and the village of one was deleted, its villager without a home for good. BDS opening its own save keeps all of it.
- Our ids, the villages' as well as the actors', are taken as they are. Trade tier, experience, offers and professions stay. Our own tags (`Unastar...`) are dropped with BDS's first save.
- BDS adds what ours leaves out: `last_worked` of who has worked, `RewardPlayersOnFirstFounding`, `PreferredProfession` and some fifty more.
- BDS moves the bounds as it takes the village over: still 65 by 65 blocks, but 6 blocks further east and 2 to 4 further south than ours had them, and by 3 and 2 more at its next start. The rule is the one above: another villager comes first in the record.
- An actor is stored under another key and ours cannot read about half of the actors BDS saves: see `differences-found.md`.

**How a standing changes by itself** [the same world with eleven invented players in the record, `BDTime` and `GDTime` set before or after now; one look each]

| `S` in the record | -30 | -20 | -15 | -10 | -5 | -1 | 1 | 5 | 10 | 20 | 30 |
|---|---|---|---|---|---|---|---|---|---|---|---|
| both times to come | -30 | -20 | -15 | -10 | -5 | -1 | 1 | 5 | 10 | 20 | 30 |
| `GDTime` past | -30 | -20 | -15 | -10 | -5 | -1 | 0 | 4 | 9 | 10 | 10 |
| `BDTime` past, and a child born | -24 | -14 | -9 | -4 | 1 | 5 | 6 | 10 | 10 | 10 | 10 |

- **It fades by 1 towards 0**: a bad one at `BDTime`, a good one at `GDTime`. `BDTime` is then set 12,000 ticks ahead, `GDTime` 120,000: ten minutes and a hundred.
- **A villager the village takes in for the first time gives every player it knows 5** (`first_founding_reward` of the villager's `minecraft:dweller`): the child born in the third row, and the ten without a home above, which brought our player from -1 to 10.
- **10 is the most**: whatever changes a standing cuts it there. The least is -30.
- Step by step in a village BDS made itself [`village_world.py native --steps`: its saved record after each step]: one villager settles, no entry for the player beside it; eight trades that take the villager to its second tier, 1; nine more villagers, 10 (45 more, cut at 10); a blow, 9; two more, 8 (one of them fell into the hurt time or the copy).
- A claim in `POI` as BDS writes it: bed `Type` 0, `Radius` 0.75, `Weight` 1, `UseAABB` 1; bell `Type` 1, `Name` `villager`, `Radius` 7, `Capacity` 20, `Weight` 1; job site `Type` 2, `Radius` 2, `Capacity` 1, `InitEvent` `minecraft:become_...` (the shepherd's is spelt `become_sheperd`), and a `Weight` of its own: cleric 8, cartographer 6, armorer,
  butcher, fletcher and toolsmith 5, fisherman, mason and shepherd 3, farmer 1. `SoundEvent`: `block.blastfurnace.fire_crackle`, `block.smoker.smoke`, `block.cartography_table.use`, `potion.brewed`, `block.barrel.open`, `block.fletching_table.use`, `block.stonecutter.use`, `block.loom.use`, `block.smithing_table.use`, `block.composter.fill`.
- After 16 minutes with one player between the villages: ten villagers with beds and the bell, eight with a job site (one of the others is a nitwit), one golem, cats that come and go, the standing 7, `HasResupplied` in nobody's record any more.
- The times of a new village are 0 until its first dweller is counted, then 12,000 and 120,000 ticks ahead. `HasResupplied` is 1 in a villager once it has worked, `Riches`, `IsInRaid` and `ReactToBell` were 0 throughout.

**The trade screen** [`trading`: a fletcher and one customer, twice; `screens` holds every `UpdateTrade` whole, `answers` every
answer to a request]:

- `UpdateTrade`: container id counted up, container type 15, size 0, `trader_tier` 0 to 4, both screen flags true, the display name
  the translation key (`entity.villager.fletcher`), and all ten offers of all five tiers, reached or not. It comes when the screen
  opens and never while it is open: a sold trade, a used-up offer and a new tier show the next time.
- An offer holds `buyA`, `buyB`, `sell` (item compounds with `Damage` 32767 for what is bought), `buyCountA` and `buyCountB` (the price
  of the pack), `demand`, `maxUses`, `netId`, both price multipliers, `rewardExp`, `tier`, `traderExp`, `uses`. `TierExpRequirements`
  stands beside them. `buyA.Count` is the price now.
- **BDS sells the offers of tiers the villager has not reached** [`locked_offers`: a fresh fletcher, asked for seven offers of all five tiers and paid in full, sold every
  one, two sessions]. Only the client's screen locks them. The trades count for its experience: the next screen shows tier 2.
- Uses count up at once (1, 6, 16); at 16 of 16 the offer is refused (`Invalidcraftresult`). The tier the screen shows follows the
  trader's experience: 0 up to 5 trades of 2, 1 from 10 points on, 2 from 70.
- **After a restock** uses are 0 and `demand` is the uses less what was left (16 of 16: 16; 2 of 12: 0, never below).
- **Price** = floor(base + base × demand × multiplier): 32 sticks at demand 16 cost 57.
- **Hero of the Village** at level I to V takes off floor(base × (0.3 + 0.0625 × (level - 1))), at least 1, and leaves at least 1: 32 without demand costs
  23, 21, 19, 17, 15; an offer for 2 or 3 emeralds costs 1 or 2 at every level.
- **A cured villager** [`cure`: a fletcher killed by a zombie, risen, given Weakness and a golden apple by the player, two sessions] asks 6 less for the first thing of every
  offer, whatever its price, and at least 1: 32 sticks become 26, 14 string 8, 8 hooks 2, 3 emeralds 1. (6 is the multiplier 0.05 × 125, cut off.) Its trade, tier, offers and uses are those
  it had. The cure took 4,597 and 5,349 ticks from the apple on.
- How a trade is asked for: from the slots, `Place` into `trade2_ingredient1` slot 4, then `CraftRecipe` with the offer's `netId`, `Consume`
  from that slot and `Take` from the created output (slot 50); by a click on the offer, `CraftRecipeAuto`, `Consume` from the inventory and
  `Take`. Both `Success`. Two trades in one request work from the slots and not with `CraftRecipeAuto` (`Consumedtoomuchfromslot`).
- A trade pays 3 to 6 experience as an orb, more when it reaches a tier (19 trades and 2 tiers gave 94 and 104).
- A price paid with nothing taken is a `Success`: the sticks are gone, the use counts, and nobody has the emerald.
- An amount above 64 in any action is a malformed packet, and BDS drops the player.

## Rights (for #180)

Two clients without an XUID on a server with `online-mode=false`, played three times; every try is a command of the player's own that sets a block
[`rights`]. BDS says "Missing id, won't persist permissions on disk" at every `/op` of such a player.

| Way | BDS |
|---|---|
| **An operator sends `RequestPermissions` with level operator for a member** | **works**: the member runs operator commands at once |
| the same with level custom and every ability | works as well: operator commands run |
| the same with level member | takes them away again |
| a member asks for operator for itself | nothing changes |
| an operator types `/op` for another player | refused, as measured before |
| a scheduled function of an operator that is deopped before it is due | **runs**: its `setblock` stands |
| a scheduled function of an operator that has left | **runs** |
| a function scheduled by a player that is no operator | not scheduled |
| whose rights and place it has | nobody's: `execute as @s` and `execute at @s` do nothing in it, also when the player stays |
| `/op` inside a function, scheduled or run by the operator itself | does nothing |
| an operator without XUID leaves, another client joins under its name | no operator |
| the operator itself comes back, same identity | no operator either: the right was only in memory |

Ours (#180) refuses the first two and stops the scheduled ones, on purpose (decision 0111, point 2).

## Vehicles (for #172 and #184)

### V1. Rowing a boat

**BDS moves the boat itself, from the keys its driver holds** (the move of `PlayerAuthInput`): one step for every input that arrives, none in a
tick without one, two in a tick with two. The paddle flags do nothing without a key, the vehicle's yaw the client reports is not read, and
the place it reports is only compared. `tools/bds-sweep/boat_model.py` is the step as code; it follows every trial for 80 inputs to within
0.001 blocks and 0.01 degrees, and both runs agree to the last digit when counted in inputs [`boats`].

One input, with `f` = 0.9 on water, 0.6 on grass, stone and other plain ground, 0.98 on ice and packed ice, 0.989 on blue ice (the block's friction):

1. speed × f, turning speed × f;
2. the keys add a push and a turn (below); turning speed × f; the yaw turns by it;
3. the push goes along the **new** yaw (back: against it); speed × f; the boat moves by its speed.

| Keys held | Push | Turn, degrees |
|---|---|---|
| forward | 0.07975 | 0 |
| back | 0.009625 | 0 |
| left or right alone | 0.039875 | 1.19625 |
| forward with left or right | 0.0625625 | 1.0717 |
| back with left or right | 0.00525 | 0.13125 |

- **Every tenth input is a stroke**, the first one too: 0.00275 more push (left or right alone: 0.001375 more, and 0.04125 more turn).
- **A slow boat turns harder**: with a side key held and less than 0.1 of speed after the first ×f, the push is × f and the turn × 1.6. That is every
  turn from rest, and a boat spinning on ice over and over.
- Right turns to larger yaw, left to smaller. Without keys only the two drags are left.

What comes of it, in blocks an input: 0.379 at best on water (7.6 a second), 0.075 on grass and stone, 1.77 after 60 inputs on ice and
packed ice, 2.37 on blue ice, 0.048 back on water; 5.68 degrees an input with one side key on water, 5.08 with forward. On ice above one block an
input BDS now and then moves the boat 0.06 to 0.09 less than its speed in one input, and goes on at the same speed.

The boat floats with its feet 0.38 to 0.45 under the top of the water block and bobs. It is sent 0.375 above its feet; its driver's feet
are 0.225 under the place that is sent.

**What BDS does with the place the client reports** [`boat_reports`: the client reports the server's last place and so much more, at rest and
while rowing, on water and stone]:

| Off by, on an axis | BDS |
|---|---|
| up to 0.1 | takes the reported place, up, down and aside, at rest and while rowing: a client that adds 0.05 to 0.1 every time walks its boat off; no correction |
| 0.5 | keeps its own; at rest the boat creeps towards the reported place for about ten inputs and rests for seven (a push of 0.003 to 0.0045 an input, through the same two drags); a correction every 16 inputs |
| 0.9, 1, 2 | keeps its own and does not creep; a correction every 6 inputs |

At 0.11 it is between the first two: the creep brings the boat within 0.1 every few inputs, and then the report is taken. Where between 0.5 and 0.9 the
second line ends is not measured. The correction is `CorrectPlayerMovePrediction` for the vehicle, with BDS's place, speed, yaw and turning speed at that
input. A rowing client that reports the place of the last correction is corrected every 6 inputs.

**Ours (#172, decision 0101)** believes a report that a boat could have made, and moves the boat itself only without one. BDS does the first of the
options that decision lists: it simulates the boat from the keys and takes a report only within 0.1. The decision was made without a measurement;
this is one, and the step is short. Until then: ours gives 0.04 an input and keeps 0.9 of the speed (0.98 on ice, 0.6 on stone) once, not twice;
it reads the paddle flags, which BDS does not; its yaw is the client's, BDS's its own; strokes and the harder turn from rest are missing.

### V2. Minecarts on rails

Two runs agree to the last digit [`carts`: place and speed every tick, empty, with a pig and with a zombie]. Speeds in blocks a tick;
each line is one tick, in this order; `v` is the speed along the rail.

| Where | Empty | With a rider (pig or zombie) |
|---|---|---|
| flat rail, detector rail, curve | v × 0.96 | v × 0.997 |
| powered rail | (v + 0.06) × 0.96 | (v + 0.045) × 0.997 |
| from rest on a powered rail with a solid block behind | 0.02 × 0.96 | 0.015 × 0.997 |
| golden rail without power | v × 0.5 × 0.96, and 0 when v was under 0.03 | v × 0.5 × 0.997 |
| slope | v × 0.95 going up, × 1.05 going down, then the factor above, then 0.0078125 towards the foot | the same |
| most a cart moves in a tick | 0.4 | 0.4 |

The 0.4 cuts the move, not the speed: `v` goes on growing on powered rails (0.92 after eight of them, 0.6 with a rider before it was
braked) and is used up later, so a cart runs at 0.4 long after its last powered rail.

- A cart on a flat rail stands 0.15 above the block. On a slope its height is 0.15 plus the way up.
- One powered rail carries an empty cart 7.7 blocks, six carry it 21.9; with a rider the one is still at a third of full speed after 36.
- Six powered rails and a slope of five: an empty cart gets 3.4 up, rolls back and swings; with a rider it goes over at full speed.
- A curve takes the cart from west to south within two ticks, at its speed; its yaw jumps with it (79, 45, 106.2, 90).
- From rest on a slope it starts by itself: 0.0078, 0.0157, 0.0236 a tick, and after ten blocks down it runs at the 0.4.
- **Off the end of the rail** onto the ground it drops the 0.15 at once, keeps its speed for one tick and halves it every tick after.
  Over an edge it keeps its speed along and falls 0.04 a tick faster each tick, with no drag on either; from the landing on the speed
  halves again.
- A push (0.5 or 1.5) adds to the speed like a rail does: the first moves are 0.4, the rest is used up later.
- Against a block it stops with its side 0.01 before it (0.49 from its middle) and does not bounce.

### V3. Punching boats and minecarts

[`vehicle_sums`: blows of known strength at known ticks, from a script; `vehicle_hits`: a survival player hits one by hand every 5, 12, 20, 30 and
45 ticks, and every 12 with a sword or an axe; what a client is sent of it]

Every boat and minecart starts with **40** and breaks at 0 or below.

| | Boats, chest boats | Minecarts of every kind |
|---|---|---|
| a blow takes | 10 × its damage | 8 × its damage |
| it mends | 1 a tick, up to 40, in the tick of the blow already | 1 a tick, only while it has less than 20 |
| blows of 1 every tick, every 2, every 5 | breaks at the 5th, 5th, 7th | at the 6th, 6th, 8th |
| every 8, every 9 | at the 16th, 31st | never |
| every 10 or slower | never | never: it stays between 12 and 20 |
| one blow of 4, of 5 | breaks, breaks | stands, breaks |

- What is left goes to the client as actor data 1, a count from 9 down to 0 after each blow as 11, and 12 changes its sign with every blow.
- So a sword or an axe breaks either with one blow, only a wooden axe needs two for a minecart; by hand a boat has to be hit more than twice a second.
- Broken in survival it leaves itself as one item (`oak_boat`, `minecart`); in creative one blow does it and nothing is left.

Ours (#172, `vehicle/damage.rs`) is right for boats, and treats minecarts like them: they need 8 instead of 10, and mending only under 20.

### V4. Falling in a boat or a minecart

[`vehicle_falls`]

A husk and a survival player dropped from 5, 10 and 20 blocks and a pig from 5 and 10, the floor taken from under them:

| | in a boat | in a minecart | alone |
|---|---|---|---|
| loses health | never | never | 2, 7 and 16 |
| the vehicle | stays whole | stays whole | |
| lands after (5, 10, 20 blocks) | 17, 24 and 36 ticks | 16, 23 and 33 ticks | 12, 17 and 24 ticks |

The rider stays seated. A TNT minecart is the exception, by itself: from 4 blocks on it goes off (V5).

### V5. TNT minecarts

[`tnt_carts`, two runs]

| What | BDS |
|---|---|
| dropped from 1, 2 and 3 blocks | lies there |
| dropped from 4, 5 and 10 | goes off in the tick it lands |
| driven into obsidian after 2, 4 and 8 powered rails (speeds up to 0.92) | nothing: a crash does not light it |
| on a powered activator rail | goes off 81 ticks later |
| fire or lava set in its block | goes off 81 ticks later; fire beside it does nothing |
| hurt by 1 | nothing; hurt by 20 or `/kill`: it drops itself as an item and does not go off |
| beside an explosion 3 blocks away | is thrown and goes off 15 to 17 ticks later |

Ours: a fall of 3 blocks sets it off (#172).

### V6. Where /summon puts a boat

**BDS takes the place asked for as the place a client sees, 0.375 above the feet** [`vehicle_spawns`]: in the air and over water the boat's feet
are 0.375 lower than asked, and nothing moves it aside. On the ground that is inside the block, and the boat is pushed out: up to
the floor and aside until it overlaps two blocks on an axis instead of three [`boat_spots`]: with its middle between 0.3 and 0.7 of a block it
goes to 0.7 on x (to 0.3 beside a wall in the east), and on z to the nearer of 0.3 and 0.7, from the very middle to 0.7. That is the 0.2 aside of a
boat summoned at whole coordinates, whose middle is 0.5. Outside of 0.3 to 0.7, or asked for 0.3 or more above the floor, it is not moved aside. Yaw does not matter, chest boats do
the same, minecarts, pigs and armor stands stand where they were asked to.

`/kill` leaves the item of every minecart (chest minecarts too) and nothing of a boat or an armor stand.

## The structures saved with a chunk (tag 119)

What the record is and how it is laid out: `dimensions-bds-1.26.51.md`. Whether BDS goes by it was asked by changing it while the server was down [`structure_record`; `mobs/structure_record.json`: two creative
players in the Nether of seed 12345, one on a plain floor of nether brick 1,200 blocks from any known fortress, one in a real fortress; every mob taken away as it came. The control, the seed and
the quarters runs back each other up; the records that keep BDS out were played twice].

- **BDS spawns by the record.** The floor without one had 2,200 mobs in 2,400 ticks and not one blaze or wither skeleton; with a fortress's record written onto its chunks 298, and in 6,000 ticks 795.
- **It goes by the pieces.** Where the record had only the box around the structure nothing of a fortress came (0 against 188 in the same run), and what came stood in the middle column of the piece. The floor may be anything: netherrack 99,
  nether brick 89. The nearest was 25 blocks away, herds of 2 or 3.
- **A record that is missing is worked out again from the seed.** Nine deleted records of the real fortress were there again after the next session, with the same bytes. Under another seed (`level.dat`) none of them came
  back, and those that had been left alone stayed.
- **So BDS adds fortresses of its own seed to chunks somebody else made**: 6 of 53 saved chunks, 5 of 14 in another place, had one after a session under a seed that puts a fortress there, and its mobs came.
  Blocks are not touched.
- **What keeps it from doing that**, in chunks where the other seed has a fortress:

| Given to a saved chunk | After one session | After two |
|---|---|---|
| nothing (14 chunks) | 5 and 5 have a fortress | the same |
| a record that names nothing: version 1, four counts of 0 (13; 53 in another run) | none has one, but 11 and 10 of 13 and 46 of 53 records are deleted | 4 and 4 have a fortress |
| a name and no box (14) | none has one, 11 and 12 records are deleted | 3 and 4 have a fortress |
| **a name with one box that is inside out** (11) | all 11 as given, twice | all 11 as given, twice |

  The last one, for any chunk: `0100000001000000 00000000 1200 "minecraft:fortress" 01000000 00000000 010000000100000001000000 000000000000000000000000 00000000 01000000 00000000000000000000000001000000`. BDS has records with such
  boxes of its own.
- **In the Overworld** [`structure_seeds.json`: chunks of one seed where another seed has a structure, played two sessions under that one, all of it twice] BDS added its own **trial chambers** (6 of 25 chunks without a record, 8 of the same 25 when played again: it is not the seed alone; 4 of 25 for a
  fortress in both runs) and none in the 24 with the box inside out. It added nothing for a monument, an outpost, trail ruins, a swamp hut and three abandoned camps, at one place each and 14 to 25 chunks without a record: why not is
  not known (the biome of the chunk as it is saved may count).
- **Which kinds have one** [`structure_records.json`: raw records of each, seed 12345; for every kind without one the blocks that show it stands in the saved chunks]:

| Kind | List | Its boxes |
|---|---|---|
| `minecraft:fortress` | built in code, kind 0 | the whole and every piece, cut to the chunk |
| `minecraft:monument` | code, kind 0 | the whole and one piece of the same size, 58 x 58, y 39 to 61 |
| `minecraft:swamp_hut` | code, kind **-3** | the whole and one piece of the same size (7 x 7 x 9) |
| `minecraft:pillager_outpost` | code, kind **-3** | the whole, y 63 to 319, and the pieces |
| `minecraft:desert_pyramid`, `minecraft:jungle_pyramid`, `minecraft:igloo` | code, kind 0 | the whole and one piece of the same size, but the piece where it was built and the whole still at y 64: a jungle pyramid's at 73 to 82 and 64 to 73 |
| `minecraft:trail_ruins`, `minecraft:trial_chambers`, the abandoned camps | of the packs | the whole and the pieces |
| **none**: village, mansion, mineshaft, stronghold, ancient city, shipwreck, ocean ruins, buried treasure, ruined portal, bastion remnant, end city | | |

  `/locate` knows the hut, both pyramids and the igloo only as `temple`.
- When BDS saves a record it did not change, the boxes and the parts come in the reverse order, every time (23 of 23). Compare what a record says, not its bytes.

## Raids, ravagers and bells (for #204 and #214)

### The ravager's blow, a shield, the stun and the roar

[`ravager`: a scripted player it comes for, with and without a shield held up, and a ravager stunned among other mobs; all a second client is sent]

| Tick | A blow |
|---|---|
| 0 | the swing begins: actor flag 85 for 15 ticks, sound `attack.strong` a tick later |
| 6 | it lands: actor event `StartAttacking`, sound `attack`; 12 damage and an ordinary push (0.4 along, 0.4 up) |
| 31 | the next swing |

**A shield that is up** takes the whole blow:

- the player loses nothing and is **pushed 1.2 along and 0.4 up** (three times an ordinary push along, no more up); it shows flags 74 and 75 for
  that tick, `item.shield.block` sounds, and the shield wears by **13**, the damage and one;
- 32 of 69 blocked blows **stunned** the ravager (the definition gives both answers the same weight); then the push is **0.6** along, not 1.2;
- stunned (flag 83) it stands for **42 ticks**, then roars; after a block that does not stun it swings again after 31.

**The roar** (flag 84, sound `roar`) lasts **20 ticks**; about ten ticks in, `LevelEvent` 2022 plays 1.1 over its feet and everyone in reach is hit at once:
6 damage and a push of 1.2 away from it and 0.4 up, the same at every distance.

- **Reach**: whose box touches its own box grown by 4 blocks on every side, up too. Cows 4.5 and 5 away on one axis are hit, 5.5 not; at (5, 5) yes, 7.07 away;
  at (5.5, 5.5) not; 6 above it yes.
- Illagers are pushed and not hurt; cows, villagers, zombies and players both; an armor stand breaks.
- A raised shield takes it like a blow: no damage, 7 wear, and the whole push of 1.2.
- `mobGriefing false` changes nothing about it.

11 to 30 ticks later the ravager has a target again.

With the back turned the shield does nothing: 12 damage, the ordinary push of 0.4, no wear.

### What a ravager tramples

[`trample`: a ravager that stands still among 40 blocks of a kind, three of them in its reach; at growing distances from leaves, and pushed along]

- It breaks a block of its list (`break_blocks` of the pack) in the first tick in which **its box, grown by 0.1 to the sides, meets the block's own
  shape**: leaves 0.09 away go, at 0.1 they stay. It need not move or have a target.
- **The shape, not the cell**: beside their cells it breaks leaves, wheat, carrots, potatoes, beetroot, azaleas, snow layers, pumpkins, melons, bushes, lily
  pads, big dripleaves and chorus flowers, but no sapling, stem, fern, dead bush, berry bush, turtle egg, bamboo or nether fungus; those go when it stands in
  their cells. Flowers and grass are moved off their middle by their place, so of three in a row one or two go.
- Leaves 0.05 over its head and under its feet stay; those its head is in go.
- They drop what they drop when nobody breaks them by hand (wheat and seeds, saplings and sticks from leaves, one snowball a layer; grass and berries nothing).
- **Old names mean the blocks they once were**: `sapling` neither cherry nor mangrove, `red_flower` neither wither rose nor torchflower nor eyeblossom,
  `double_plant` not the pitcher plant. Nether wart, torchflower and pitcher crops, dry grass, petals, webs and roots are not in the list and stay.
- A cow, a hoglin and an iron golem break nothing.
- **With `mobGriefing false` it breaks nothing** [`trample_off`]. (Mushrooms, vines, canes, cacti, hanging roots and small dripleaves fall in both groups: they
  could not stand where the scene put them.)

### A raid

[`raid_normal`, `raid_easy`, `raid_hard`: a village of three beds, three villagers and a bell on flat ground, a player who gets Bad Omen in it and
kills every wave 200 ticks after it came; no zombie or golem near]

| Tick (normal) | What |
|---|---|
| 0 | Bad Omen in the village |
| 2 | it is gone; **Raid Omen I for 600 ticks**; sounds `apply_effect.bad_omen`, a tick later `apply_effect.raid_omen` |
| 601 | Raid Omen is over, the raid begins: the bar (`BossEvent` Add, red, on the player's own id, text `raid.name`) at 0 |
| 603 | the bell of the village rings, and again every 60 to 110 ticks until the wave is there; no villager is near it |
| 620 to 700 | every villager runs into its house and stays at its bed until the raid is won, over all waves |
| 904 | the bar is full after **300 ticks**; the first wave stands there, `raid.horn` sounds where it is |
| each wave | the bar shows the **health** the raiders have left of what the wave came with (a ravager and a pillager of the third wave: 0.721); with two or fewer left it reads `%raid.name - %raid.progress N` |
| 300 after the last raider of a wave died (looked at once a second) | the next wave: the bar fills again, the bell rings again |
| up to 41 after the last raider of the last wave | victory: `%raid.name - %raid.victory` at 0 for 600 ticks, then no more bar packets (nothing takes it away) |
| the same tick | Hero of the Village I for 48,000 ticks |
| 45 later, for 600 ticks | the villagers come out and let off fireworks, one every 10 to 60 ticks among three |

- A wave appears together, 52 to 72 blocks from the bell, each raider on a block of its own up to nine blocks from the others, on the ground.
- **The waves**, the same in both sessions of each difficulty and as in #204: 4 pillagers; 3 pillagers and 2 vindicators; 3 pillagers and a ravager;
  3 pillagers and 3 witches; 4 vindicators, an evoker, a ravager and a ravager with a pillager on it; 5 pillagers, 2 vindicators and an evoker;
  6 vindicators, 2 evokers, a witch, a ravager with a pillager and one with an evoker on it. **Easy has the first three, normal five, hard all seven**, at the
  same ticks.
- Two sessions agree in every raider and within one tick in every step; where a wave comes and when the bell rings differ.

Ours (#204) waits 600 ticks before the first wave instead of 300, shows the end for 200 instead of 600, and has nobody ring the bell.

### Who joins a raid, a raid without players, and a restart

- **Raiders that were summoned beside a raid can join it, and then the next wave waits for them** [`raid_join`: a vindicator, a pillager, a ravager and a witch
  that cannot move stand 14 blocks from the bell from the first wave on]. Waves 2, 3 and 4 come on time although they stand there, and the bar does not
  count them. During wave 4 they are counted in, with their health on both sides of the bar (174 of 324), and wave 5 waits until they are dead. A zombie, and
  a vindicator 70 blocks from the bell, never count. Both sessions alike.
  **What makes them join is not known.** It is not the time: three that stood there for up to 3,000 ticks never joined while the raiders of the wave were 60
  blocks away. It is not one distance to a raider of the wave either: frozen ones joined when one came from 11 to 7 blocks near, those of wave 4 with
  the nearest at 17 to 22, but not in wave 1 with one at 20. Free ones that attack joined within 30 to 190 ticks. One raider of the wave 12
  blocks from the bell did not bring in three that stood 22 blocks from it (single sessions of `raids.js`, modes `guests` and `near`, not committed).
- **Without a player near the raid stands still** [`raid_away`: 600 blocks off for 1,200 ticks during wave 2, two sessions]: the five raiders are where they were,
  the bar goes on when the player is back, and the next waves come as always. The bar is not taken away meanwhile: it is just not sent.
- **A raid is saved** [`raid_restart`: the server stops during wave 2]. After the start the same raiders are there, the bar is full again within ten ticks,
  waves 3, 4 and 5 follow at their usual times, then the victory and Hero of the Village.
- **The horn sounds again every 600 ticks** while a wave lives, from the place of one of its raiders.
- **A lost raid** (one session): when the last villager is dead the bar reads `%raid.name - %raid.defeat` for 600 ticks and keeps standing at the health the raiders have
  left.

Ours (#204): nobody joins, a raid is not saved, the horn sounds once a wave, and the bar of a lost raid stands at 0 for 200 ticks.

### Who sees the bar, and who is a hero

[`raid_watchers`, `raid_heroes`: five players at a raid of a village whose beds are 11 blocks west of its bell, two sessions each]

- **The bar is sent again every 20 ticks**, whole, as a `BossEvent` that adds it, to every player in reach, and never taken away. **The reach is a box around the village's middle**: 64 blocks to each side (52 east of the bell and 74 west still get it, 56 and 76
  do not; 52 east and 52 south at once do) and 42 upwards, not 43. A player 100 blocks away never got it, though it killed a raider.
- **A hero is who killed a raider**, one is enough and it may be 100 blocks away: Hero of the Village I came to the one with the omen, who killed most, and to the far one. Who only hit raiders, or stood beside, got nothing.

### A bell without a raid

[`raid_bell`: the same village; the player rings the bell, once in peace and once with a pillager that cannot move 24 blocks away; two sessions]

- Rung by a player it sends **every villager home**, also from 32 blocks away, at a run: within 20 ticks the first time, after 60 to 80 the second, in
  both sessions. Each stays at its bed for about 600 ticks from its arrival and then goes on with its day.
- **The pillager alone changes nothing**: no villager hides in the 400 ticks it stood there before the bell rang, and nobody rings it.

Ours: villagers do not hide, whoever rings (known gap, `mob/components/mod.rs`).

## Beacons, conduits, frost and light from the side (for #211)

### Beacons

[`beacons`: a player pays through the screen on 1 to 4 layers of iron, a second one stands at the edge]

- **The powers a payment is taken for**: 1 layer speed, haste; 2 resistance and jump boost as well; 3 strength as well; 4 regeneration as well, also as the
  only power. Any other gets `PrimaryEffectUnavailable`, effect 0 `UnknownPrimaryEffect`, a second power on fewer than four layers
  `SecondaryEffectUnavailable`; the ingot then stays in the payment slot, also when the window closes, and is there at the next beacon.
- On four layers the second power is regeneration I or the first one again (level II). Any other second power is paid for (`Success`) and never given: speed and haste gives speed alone.
- They are given every 80 ticks for **220, 260, 300 and 340 ticks** on 1 to 4 layers, to everyone in reach at once, first at the next beat after the payment.
- **The reach is a square**: 21, 31, 41 and 51 blocks from the beacon's corner of lowest x and z to the player's place, on both axes at once and
  to all four sides (tried on 1 and 4 layers: 20.9 and 50.9 yes, 21.1 and 51.1 no; 31 and 41 follow).
- Stone over the beam ends it at the next beat, and the last power runs out; under glass and under bedrock it goes on. A block missing from the lowest layer
  of a pyramid of one does the same as stone.

Ours (#211) has the powers, the times and the beam; to the north and west the reach ends a block early (20 and 50 from the corner); an illegal second power it refuses, where BDS takes the ingot.

### Conduits

[`conduits`: a tank with 15 to 42 blocks of frame, a player in its water and one dry above it]

- 16 blocks make it work, 15 do not; prismarine, bricks, dark prismarine and sea lanterns count, a prismarine slab does not. One stone in the
  three by three by three of water around it stops it.
- **Conduit Power I for 260 ticks every 40**, the first in the tick after the frame is whole, to who stands in water or in rain; the dry player gets none.
- **Reach**: 32, 48, 64 and 96 blocks with 16, 21, 28 and 42 blocks of frame, 16 for every whole seven: a wet player whose place is 31.5 (47.5, 63.5, 95.5)
  from the conduit's corner gets it, one at 32.5 (48.5, 64.5, 96.5) not. Along one axis, five blocks up.
- **It attacks with all 42 only**, 41 hurt nobody: 4 damage (`magic`) every 40 ticks to **one** mob, the same until it is dead, and 80 ticks after
  the last blow the next one. Two sessions with a guardian and a drowned 3 blocks away and a drowned at 4.2: guardian, far drowned; near drowned, far
  drowned, guardian. So it is not the nearest, it is chance. A cow, a salmon and a zombie on dry ground are left alone.

### Frost Walker

[`frost`: a player walks over a pool]

- **It freezes a square, not a circle**: every water block at the height of its feet within 2 blocks and one a level on both axes, 7 by 7 at level I and 9 by 9 at level II, each time it
  enters a new block, on the ground beside the water too. Boots without it freeze nothing.
- The two sessions agree in every square; the tick a row freezes in moves by one with the client's inputs.

**How the ice melts** [`melting_1`, `melting_20`, `melting_night`: a field of 11 by 11 and 36 single blocks, two sessions each]

- It takes four steps (three cracks, then water). **Every step takes 20 to 40 ticks, the first one too**, at `randomTickSpeed` 1. Single blocks are water after 90 to 148
  ticks, the last block of a field after 185 to 245.
- **The wait is divided by the random tick speed**, as a fire's is: at speed 20 single blocks are gone in 8 ticks and the field in 14 to 19; at speed 0 it never
  melts (one session of 600 ticks).
- **It needs light**: under the sky at noon and under sea lanterns, day or night, it melts; under a stone roof, and under the sky at midnight, nothing changes in
  600 to 3,000 ticks.
- Ice with fewer frosted neighbours goes faster: a block without any cracks at every step, in a field about half of them at the first (the edge, and one in three of
  the others). When a block melts it takes lonely neighbours along, whatever their stage.

Ours (#211): the same rules, but the first step waits 60 to 120 ticks, and the random tick speed is not looked at.

### Light from the side

[`side_light`: a hall of stone, 21 deep, open at one end, at noon; openings 1, 2 and 4 high, 1 and 7 wide, all alike, two sessions]

- The sky light falls by one a block: 14 in the first block under the roof, 0 from the 15th on. A daylight detector gives this very number.
- **Wheat grows in the first six blocks (14 to 9), never deeper.** It stands everywhere.
- A red mushroom pops off in the first two (14 and 13) and stands from 12 on.

Ours (#211) spreads it alike.

## The order of one client's packets

Asked for batch 8 (decision 0045, `openspec/changes/ordered-packet-apply`). Three scripted players in one process (`order_probe`) decide the order and the batches of what they send within one tick; `tools/bds-sweep/pvp_race.py`, cases `switch-hit`,
`switch-other`, `breaks`, `silent` and `step`; read with `packet_order_table.py`. Two sessions, 8 or 10 trials a variant, each variant with one outcome only (stalls of BDS aside); what has one session so far says so. The packets of one trial of each variant and all
outcomes: `crates/unastar/src/server/game/testdata/pvp-race-{switch-attack,switch-attack-cow,switch-use,switch-place,switch-break,switch-stack,command-after-input,break-time,silent,step,step-cow}.jsonl`.

**One queue a player: a switch of the hotbar slot (`MobEquipment`), an attack and what else the player does wait for its next `PlayerAuthInput` and then happen in the order they were sent, before that input.** On lines of their own or in one batch,
whatever stands between them, it is the same.

| Sent in one tick (slot 0 empty, slot 1 a diamond sword, 0 selected) | What comes of it |
|---|---|
| attack naming slot 0, switch | a hit of 1; viewers are told the hit, then the sword |
| switch, attack naming slot 1 | viewers are told the sword, then a hit of 8 |
| switch, attack naming slot 0; or attack naming slot 1, switch | **no hit** |
| switch, attack naming slot 1, switch back | sword, a hit of 8, empty hand |
| any of these, and no input for 5 ticks | the same, all of it with the next input |
| a switch alone, and no input for 5 ticks | **viewers are told of it with the next input** |
| the right slot with another slot's item, or the other way round | no hit |

- So an attack must name the slot **and** the item the player holds when its turn comes. The input may stand anywhere between them: only the order of the switch and the attack counts. A cow is the same as a player.
- **A use in the air and a placement stand in the same queue, but the slot they name decides, not the one held** [`switch-use`, `switch-place`]: the named slot's item is thrown or placed and used up, in every order, also while
  another slot is held. A switch before or after changes only what viewers see in the hand.
  - **A placement that names another block than the one clicked is refused**: a sheep had eaten the grass, the packet still said grass, and nothing was placed 21 of 21 times. Nor was it with a chicken in the cell.
- **A break in the input** [`switch-break`] is done with what is held after everything sent before that input: switch to shears, then the input that starts and ends the break of leaves: broken at once, and the leaves drop; the input first: that
  input still counts as by hand, and the leaves break with the shears one input later. Shears first and the hand after the input: broken with the shears.
  - **Once begun a break goes on with every input of the player, whatever is in it, and with nothing else** [`break-time`, 8 trials a variant: stone with a diamond pickaxe takes 6 inputs, dirt by hand 15]: the start alone and then idle inputs
    is as fast as an action in each. **Ten ticks without an input are ten ticks lost** (16 and 25), and when those inputs come at once afterwards, the break makes up for them in that tick. BDS breaks the block at the end without the client's word for it.
  - It uses the tool held with each input and keeps what was done: after 8 inputs by hand and a switch to the pickaxe stone takes 5 or 6 more.
  - **`StopDestroyBlock` does not end it**, with the default position or the block's own: the block breaks on time. **`AbortDestroyBlock` does**, with either. Without one BDS goes on with whatever block is set there later.
- **A command is not in the queue either** [`command-after-input`: `/setblock` of stone against the input that breaks the leaves there with shears]: whether it is sent before or after that input, on a line of its own or in its batch, the stone is there first and the
  break begins on it, at the speed of stone; no leaves break or drop, 32 of 32.
- **An `ItemStackRequest` is not in the queue: it is carried out when it arrives** [`switch-stack`: a diamond sword is swapped for the wooden one held] and answered a tick later, though no input follows. So it comes before an attack that was sent
  earlier and still waits: that attack hits with the diamond sword (8) if it names it, and not at all if it names the wooden one, in all six orders.
- **Steps in and out of reach** [`step`, `pvp-race-step.jsonl` and `-step-cow.jsonl`, two sessions, 240 of 240 trials: the attacker claims a step of 0.1 over the edge of its reach, which is at 6.70 blocks from feet to feet for a player and at 6.50 for a cow]: an attack is judged from where the attacker is after every
  input sent **before** it. Step in, then attack: a hit; attack, then step in: none; step out, then attack: none; attack, then step out: a hit. In one tick or a tick apart, twelve variants each for a player and a cow, all the same.
- **Attacks without inputs** [`silent`, `pvp-race-silent.jsonl`: two sessions, 8 trials a variant, all the same]: 6 attacks 10, 11 or 20 ticks apart, 12 attacks 5 apart, 60 attacks in 60 ticks and 40 attacks 11 apart, then one input: all come at once, each makes its sound, and **exactly one hits**. Chat in between changes nothing.
- **The hurt time counts from the tick in which an attack is carried out, not from the one in which it arrived**: two attacks that arrive 9 ticks apart and are carried out 14 apart both hit; arriving 12 apart and carried out 6 apart, only the first does.

## What hurts a player in a fire block (for #313)

[`fire_hurts`: the player stands in the fire, the scripted client decides on every input; two sessions, six trials each]

- **No inputs, no hurt**: 100 ticks in the fire without an input cost nothing. The first input afterwards hurts at once (cause 6), the next hurts follow every 10 ticks. So both the fire's touch and the burning are part of the player's input, not of the server's tick.
- With an input every tick, or two every second tick, 1 every 10 ticks, now with cause 6 (`fire`), now with 7 (`fire_tick`), in runs of several of a kind.
- **Soul fire** takes 2 every 10 ticks: at once with cause 6, or 1 with cause 7 and the other 1 with cause 6 by the next input: the burning hits first, and the touch then deals what it exceeds it by.

**With armour on** (for #313 and the combat rows) [`armour_hurts`: an input every tick; the fire for 80 ticks with each kind of protection, hurts of 4 of eight causes, and 17 pairs of hurts four ticks apart, bare and in an iron set; two sessions of two trials each]

- **The hurt time compares what is left after armour, enchantment and Resistance**, not the amounts before them. In an iron set a blow of 4 leaves 1.92: magic of 3 four ticks later still takes 1.08, magic of 1 nothing. The other way round, magic of 2 and then a
  blow of 4: nothing, though 4 is more than 2. What a stronger hurt takes is its own remainder less the earlier one (blows of 4 and then 6: 1.92, then 1.2).
- So the touch of fire no longer holds back the burning. `fire` goes through armour and `fire_tick` does not, and both are 1 before it:

  | On | `fire` | `fire_tick` | What a player in the fire takes |
  |---|---|---|---|
  | nothing | 1 | 1 | 1 every 10 ticks, of either |
  | an iron set | 0.42 | 1 | 1 every 10 ticks: the burning at once, or the touch and right after it the 0.58 it leaves (told 0 to 50 ms later, often with the same input: one tick or two) |
  | an iron chestplate | 0.78 | 1 | the same, 0.78 and 0.22 |
  | the chestplate with Protection IV | 0.6552 | 0.84 | the same, 0.6552 and 0.1848: Protection helps against both |
  | the chestplate with Fire Protection IV | 0.5304 | never | 0.5304 every 10 ticks, `fire` every time (below) |
  | Resistance I, IV | 0.8, 0.2 | 0.8, 0.2 | that every 10 ticks, of either |
  | Resistance V | 0 | 0 | nothing, but the hurt is told every 10 ticks all the same (the red flash) and no health is sent |

  Soul fire touches with 2 (1.6 with the chestplate, 0.88 in the iron set) and burns with 1.
- **Wear: one on each worn piece for every hurt that lands and goes through armour**, those that only take a remainder too; a hurt the hurt time swallows wears nothing. A blow, a projectile, `fire`, `lava` and `contact` wear; `fire_tick`, `magic` and `fall` do not. In the fire an iron
  set wears by as many touches as landed, not by the burning.
- The wearer is told by `PlayerArmorDamage` with each such hurt: every worn piece and what it is worn **in all** by then, not what this hurt added. `HurtArmor` was never sent.
- **How long a player burns on** [`leaves after ...` in the same fixture: the fire is taken away after 5, 10 or 60 ticks; three sessions of two trials each, the sums in two of them, the second touch in one]. An input in the fire **sets** the burning to 160 ticks: it does not add to it, and two inputs a tick change nothing.
  From the last one on the burning hurts whenever what is left is a multiple of 20: 20, 40 ... 140 ticks later. Who is back in the fire for a tick or two 60 ticks after leaving it burns for 160 ticks from then on (last hurt 141 later), so it is set anew, not filled up. In the fire it is set in every tick with an input, so a `fire_tick` is
  due in each of them, and only the hurt time spaces them.
- **Fire Protection takes 15 % off that time a level, and the levels of all pieces add up**: I burns for 136 ticks, II for 112, II and I for 88, IV for 64 and I on all four pieces as well, IV and I for 40, IV and II for 16. That is why the wearer of level IV never gets a `fire_tick` in the fire: 64 is no multiple of 20.
  With IV and I it does (40 is one).
- **Once alight, a player burns by the server's tick; the touch alone needs inputs.** Nobody who sends nothing catches fire. In one trial the last input before the silence fell into the tick of the fire: one touch, and then, in the middle of the fire and without another input, a `fire_tick` every 20 ticks up to the 140th. Without inputs after
  leaving, the same hurts come at the same times.

## What BDS keeps of a player

From two worlds BDS saved with three players in it, once stopped with all of them there, once left by the main one before [`player_records`, written by
`tools/bds-sweep/player_records.py` after the group `player_record`]. For [decision 0038](../decisions/0038-store-players-as-bds-player-records.md):

- **Respawn points.** `SpawnX/Y/Z` and `SpawnDimension` are where the player will stand, `SpawnBlockPositionX/Y/Z` is the block it comes from. A bed: stands at 10 -60 10, block 12 -60 11. A respawn anchor: stands at
  40 81 38, block 38 81 38, dimension 1. `/spawnpoint 20 -60 30`: that place, and all three block fields -2147483648.
- **Health with a boost** (Health Boost III): `Max` 32 with the boost, `DefaultMax` and `Base` 20 without it, `Modifiers` an empty list. A cow with the same effect: `Max` 22, `DefaultMax` and `Base` 10. Absorption is
  `Current` 8 with `DefaultMax` and `Max` 16.
  Speed II works the same way: `minecraft:movement` has `Base` 0.1, `Current` 0.14 and empty `Modifiers`. Armour does leave a modifier: the netherite helmet's `knockback_modifier_0`, amount 0.1, with its two UUID halves.
- **Effects**: an endless one has `Duration` -1, and `DurationEasy`, `DurationNormal`, `DurationHard` -1 as well; in a timed one all four hold the ticks left.
- **`PlayerUIItems`**: slot 0 is the cursor, slot 28 the first place of the 2 by 2 grid. What lies there is saved and stays there, whether the server stops or the player leaves.
- **Items**: a filled map holds `map_uuid` and `map_name_index`.
- **A tamed wolf** names its owner by the player's `UniqueID` in `OwnerNew` (-4294967295 here), which stays the same when the player comes back.
- The record's key ends in an id BDS made up; `player_<self-signed id>` leads to it.

## Scores of a player who comes back, and `reload`

[protocol captures `rows-3`, `rows-3-score`, `rows-3-renamed`]

- **A player with a score who leaves and comes back** gets the objective (`SetDisplayObjective`) and one `SetScore` with every entry of it among the packets of its join; its own is under the same entry number and the same unique id as
  before. The others are told by `PlayerList` alone: no `SetScore`, no `SetScoreboardIdentity` to anybody.
- **The same account under another name keeps its score**: same entry number, same unique id; the watcher's `PlayerList` has the new name with that id, and nothing else is sent about it. `@a[name=<old name>]` finds nobody then.
- **`reload` and `reload all` on the console** send each player the same six packets: `ClientboundDebugRenderer`, `ClientboundDataDrivenUiCloseScreen` and four `UpdateSoftEnum`. Nobody is transferred or has to join again.

## A mob's timer in a saved world or structure

[`timers`: mobs of our own with a `minecraft:timer` of 60 s once, 20 s looping and 15 to 45 s at random, and a copper golem, saved into a structure 300 ticks after they came]

**BDS saves the world tick at which the timer goes off next**, `TimeStamp` (long), not what is left of it. So a timer runs on while its mob is in no world:

| Loaded | The timer of 60 s goes off | Looping |
|---|---|---|
| in the same world, 20 ticks after the save | in the same tick as the original's | in step with the original |
| in the same world, 300 ticks after it was due | in the next tick, once | in the next tick, and every 400 ticks from there: it does not catch up |
| in a younger world, saved at tick 1,524 and loaded at about 84 and 624 | when that world reaches the saved tick, 2,424 | the same |

- A copper golem's `TimeStamp` was 525,496 ticks after it came, 26,275 s, inside the 25,200 to 27,600 of its file. In a younger world it would turn that much later.
- After it went off, a timer that does not loop still has a `TimeStamp`, one round further on, and does not go off again.

## Whose hand a pet obeys, and animals after a restart

- **A pet obeys the player whose `UniqueID` is in its `OwnerNew`, and nobody else** (`actors_world.py owners`: two sessions of four pets with other numbers written into the saved world): with the right id 2 of 2 stood up or sat down at an empty hand, with an id nobody has or with -1 0 of 6. BDS keeps such a
  number as it is when it saves, and the pet stays tame.
- **Animals that spawned by themselves, when a world is opened again** (`animals_kept.py`, 18 of them at 100 to 317 blocks from the world's spawn point): with nobody on the server all 18 were still in the save after 12 seconds. When the first player joined at the spawn point, the seven around it, 100 to 123 blocks away, were never
  seen in the game (two sessions) and were gone from the save (the two sessions where it was compared); why, although they are closer than 128 blocks, is open. The others went as the player came near enough for their chunks to load while it was still more than 128 blocks away from them: two were seen for half a second, 152 and 155 blocks away.

## Who lives in a village BDS generates

[`village_natives`: ten villages each of the seeds 12345 and 777, made by a ticking area of four chunks around each, no player ever near, and read from the save]

- **One iron golem in every village** (20 of 20).
- **As many villagers as beds** where the whole village was made: 13 of 20. In the other seven the village was larger than the ticking area, and there are fewer.
- Of 175 villagers 16 are nitwits (9 %) and 11 children (6 %), no child is both. **None has a profession yet**, though the village's record is there already (`DwellingUniqueID`): without a player nobody takes work.
- **2 to 8 cats** (4.2 on average), of all colours but the swamp hut's black one.
- All villagers of a village wear the clothes of one biome in 17 of 20; in three the village stands on a border and has two kinds.
- The one villager read whole has `Persistent` 1. There is no wandering trader and nobody else but animals, and minecarts of a mineshaft below.

## The trader a world sends

[`trader_visits`: a flat world whose record `schedulerWT` was written before each start; one session a look]

1. **The look.** Once in 24,000 ticks, `nextWTSpawnCheckTick`, with or without a player. The chance to announce a trader is **25 % for each day in `daysSinceLastWTSpawn`, 75 % at most**: announced in 0 of 8 looks at 0, 9 of 38 at 1, 16 of 38 at 2, 31 of 38 at 3, 16 of 20 at 4 and 6 of 10 at 100. Announced: `isSpawningWT` 1 and the days back to 0. Not announced: one day more.
2. **The arrival.** An announced trader comes as soon as a player is there **and a village with villagers and a bell is near**: with the look itself (one arrival, seen 7.7 s after the player came), or, when it was announced before, 4.7 and 5.7 s after the player came, without waiting for the next look, which was a minute away.
   It comes for nobody without such a village: a player on empty ground for 90 seconds, beside a bell, beside a bed, beside a bed with a villager (twice): 0 of 5. While it waits, no look takes place: the record stays as it is.
3. **The place**: 1.1 to 3.9 blocks from the bell, in 8 of 8 arrivals, also when the bell was 36 blocks from the player, and on the ground. There it came in one of three sessions of 30 seconds only, after 21: a villager has to have the bell first, and that one stood 31 blocks from it at the start, twice as far as it looks (`village_reach`).
4. Two trader llamas come with it (four in one arrival). BDS then keeps the trader's id in a fourth field of the record, **`existingWT`** (long). With a trader there, another can be announced and does not come (4 of 4, watched for 2 seconds only).

**How it leaves** [`trader`: its time was up at tick 200, two sessions of five traders]: with the player 30 or 60 blocks away it was gone in the next tick, and **both llamas on its leads with it**, one that carries a chest as well (6 of 6; where one had been let go, the other went). With the player 20 blocks away it stayed and went after 374 and 647 ticks, when its walk took it further off:
the pack lets it go only when no player is within 24 blocks. A llama taken off its lead is tame two ticks later and stays when the trader goes (2 of 2). In the game its time is up after 48,000 or 72,000 ticks (the pack's timer; not played).
